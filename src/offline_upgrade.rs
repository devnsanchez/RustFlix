//! Upgrade a confirmed legacy copy. The old pair stays in place. Publishing
//! consists of one directory rename on the same volume. A leftover plaintext
//! pair is visible and can only be retired after a fresh full verification.
use super::*;
use std::os::windows::{
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use std::sync::atomic::{AtomicU8, AtomicU64};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_GENERIC_READ, FILE_SHARE_READ, FileDispositionInfo, SetFileInformationByHandle,
};

pub(super) const PROTECTED: &str = "protected";
const STAGE: &str = "protection.part";
pub(super) const PENDING: &str =
    "Protection inachevée. Ouvrez la fiche du téléchargement pour terminer la vérification.";
const CHANGED: &str = "La copie a changé ou un fichier inattendu est présent. Vérifiez le dossier avant de réessayer.";
const CANCEL: &str = "Protection interrompue. La copie d’origine est conservée.";
const VERIFY: &str = "Échec de la comparaison. L’original a été conservé.";
const SPACE: &str = "Espace libre insuffisant pour conserver l’original pendant la protection.";

// Separate DPAPI purpose. An ordinary downloaded pair copied into a staging
// folder is never eligible for cleanup, even under the same profile and ID.
pub(super) fn binding(dir: &Path, id: &str) -> String {
    if dir.ends_with(STAGE) || dir.ends_with(PROTECTED) {
        format!("upgrade/{id}")
    } else {
        id.to_owned()
    }
}

fn locked(path: &Path, original: bool) -> Result<File, String> {
    let file = OpenOptions::new().read(true)
        .access_mode(FILE_GENERIC_READ | if original { DELETE } else { 0 })
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path).map_err(|_| "Accès exclusif impossible. Arrêtez la lecture et vérifiez les droits sur le dossier.")?;
    let info = file.metadata().map_err(|_| INVALID)?;
    if !info.is_file()
        || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || (original && info.permissions().readonly())
    {
        return Err(CHANGED.into());
    }
    Ok(file)
}

fn retire(file: File) -> Result<(), String> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: this live handle is the very file verified above, opened
    // with DELETE rights. No path is reopened after validation.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    };
    if ok == 0 {
        return Err(PENDING.into());
    }
    Ok(())
}

pub(super) fn exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(INVALID.into()),
    }
}

pub(super) fn only(dir: &Path, names: &[&str]) -> Result<(), String> {
    if !metadata(dir)?.is_dir() {
        return Err(CHANGED.into());
    }
    for entry in fs::read_dir(dir).map_err(|_| CHANGED)? {
        let entry = entry.map_err(|_| CHANGED)?;
        if !names.iter().any(|name| entry.file_name() == *name) {
            return Err(CHANGED.into());
        }
        metadata(&entry.path())?;
    }
    Ok(())
}

pub(super) fn pending(dir: &Path) -> Result<bool, String> {
    if dir.ends_with(PROTECTED) {
        let base = dir.parent().ok_or(INVALID)?;
        Ok(exists(&base.join(DATA))? || exists(&base.join(INDEX))?)
    } else {
        exists(&dir.join(STAGE))
    }
}

fn free_bytes(path: &Path) -> Result<u64, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: NUL-terminated directory path. Only the current user's quota
    // is requested and its output pointer is valid throughout the call.
    if unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(STORAGE.into());
    }
    Ok(free)
}

pub struct Protection {
    item: Value,
    stop: AtomicBool,
    phase: AtomicU8,
    done: AtomicU64,
}

impl Protection {
    pub fn new(item: Value) -> Self {
        Self {
            item,
            stop: AtomicBool::new(false),
            phase: AtomicU8::new(0),
            done: AtomicU64::new(0),
        }
    }

    fn bytes(&self) -> u64 {
        self.item["bytes"].as_u64().unwrap_or(0)
    }
    fn needed(&self) -> u64 {
        protection::encoded_len(self.bytes())
            .and_then(|n| n.checked_add(MAX_INDEX + 65536))
            .unwrap_or(u64::MAX)
    }
    pub fn explanation(&self) -> String {
        if self.item["protected"] == true {
            return "RustFlix vérifiera à nouveau la copie chiffrée avant de retirer les fichiers d’origine encore présents sur ce PC.".into();
        }
        format!(
            "Prévoyez au moins {} Mio libres. RustFlix vérifiera l’accès au titre sur Plex, chiffrera la copie sur ce PC puis comparera son contenu avant de retirer l’original en clair. La position de lecture sera conservée. Cette copie nécessite une version compatible de RustFlix et le même compte Windows.",
            self.needed().div_ceil(1024 * 1024)
        )
    }
    pub fn progress(&self) -> (&'static str, f32) {
        let label = match self.phase.load(Ordering::Acquire) {
            0 => "Vérification de l’accès et de l’espace libre",
            1 => "Chiffrement sur ce PC",
            2 => "Comparaison avec l’original",
            _ => "Vérification finale avant retrait de l’original",
        };
        (
            label,
            self.done.load(Ordering::Relaxed) as f32 / self.bytes().max(1) as f32,
        )
    }
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Release);
    }
    fn check(&self) -> Result<(), String> {
        if self.stop.load(Ordering::Acquire) {
            return Err(CANCEL.into());
        }
        Ok(())
    }

    pub fn apply(&self, root: &Path, server: &Server) -> Result<&'static str, String> {
        if !server.can_download() {
            return Err(DENIED.into());
        }
        self.run(root, |id| library::details(server, id), free_bytes)
    }

    fn run(
        &self,
        root: &Path,
        remote: impl FnOnce(&str) -> Result<Value, String>,
        space: impl FnOnce(&Path) -> Result<u64, String>,
    ) -> Result<&'static str, String> {
        self.check()?;
        let id = self.item["id"].as_str().ok_or(INVALID)?;
        let base = dir_for(root, id)?;
        let _lease = Lease::acquire(root, id)?;
        if find(root, id)? != self.item {
            return Err(CHANGED.into());
        }
        let (rec, dir) = stored(root, id)?;
        if rec.key.is_some() && (dir == base || !pending(&dir)?) {
            return Err("Cette copie est déjà protégée.".into());
        }
        if !rec.matches_media(&remote(id)?) {
            return Err("Plex ne confirme pas l’identité de ce titre. Original conservé.".into());
        }
        self.check()?;
        if dir == base {
            only(&base, &[INDEX, DATA, STAGE])?;
            let stage = base.join(STAGE);
            if exists(&stage)? {
                // Only discard an interrupted staging area with a sealed
                // manifest for this exact old copy. Never reuse its key.
                only(&stage, &[INDEX, DATA])?;
                if exists(&stage.join(INDEX))? {
                    let mut old = manifest_at(root, id, &stage)?;
                    if old.key.take().is_none() {
                        return Err(CHANGED.into());
                    }
                    old.offset = rec.offset;
                    if old != rec {
                        return Err(CHANGED.into());
                    }
                    if exists(&stage.join(DATA))? {
                        fs::remove_file(stage.join(DATA)).map_err(|_| STORAGE)?;
                    }
                    fs::remove_file(stage.join(INDEX)).map_err(|_| STORAGE)?;
                }
                fs::remove_dir(&stage).map_err(|_| STORAGE)?;
            }
            if space(&base)? < self.needed() {
                return Err(SPACE.into());
            }
            let stage = self.encrypt(root, &base, rec)?;
            self.verify(root, id, &base, &stage.0)?;
            let _guard = EDIT.lock().map_err(|_| STORAGE)?;
            self.check()?;
            let mut current = find(root, id)?;
            current["pendingProtection"] = self.item["pendingProtection"].clone();
            if self.item != current || exists(&base.join(PROTECTED))? {
                return Err(CHANGED.into());
            }
            fs::rename(&stage.0, base.join(PROTECTED)).map_err(|_| STORAGE)?;
        }
        only(&base, &[DATA, INDEX, PROTECTED])?;
        self.verify(root, id, &base, &base.join(PROTECTED))?;
        Ok("Copie protégée et vérifiée.")
    }

    fn encrypt(&self, root: &Path, base: &Path, mut rec: Record) -> Result<Staging, String> {
        let mut input = reader_at(&rec, base)?;
        let prepared = protection::Writer::prepare(&mut rec.key.insert(MediaKey([0; 32])).0)?;
        // Publish the authenticated staging marker before writing any media.
        let temporary = root.join(format!("{}.part", Uuid::new_v4()));
        fs::create_dir(&temporary).map_err(|_| STORAGE)?;
        let initial = Staging(temporary);
        let path = base.join(STAGE);
        rec.write_scoped(root, &initial.0, &binding(&path, &rec.id))?;
        fs::rename(&initial.0, &path).map_err(|_| STORAGE)?;
        let stage = Staging(path);
        let mut output = prepared.open(File::create_new(stage.0.join(DATA)).map_err(|_| STORAGE)?);
        self.blocks(1, |pos, bytes| {
            input.read_at(pos, bytes).map_err(|_| INVALID)?;
            output.push(bytes)
        })?;
        output.finish()?;
        Ok(stage)
    }

    fn blocks(
        &self,
        phase: u8,
        mut action: impl FnMut(u64, &mut [u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut block = Zeroizing::new(vec![0u8; BLOCK_SIZE]);
        let mut pos = 0;
        self.done.store(0, Ordering::Relaxed);
        self.phase.store(phase, Ordering::Release);
        while pos < self.bytes() {
            self.check()?;
            let n = (self.bytes() - pos).min(BLOCK_SIZE as u64) as usize;
            action(pos, &mut block[..n])?;
            pos += n as u64;
            self.done.store(pos, Ordering::Relaxed);
        }
        self.check()
    }

    fn verify(&self, root: &Path, id: &str, base: &Path, dest: &Path) -> Result<(), String> {
        let published = dest == base.join(PROTECTED);
        only(dest, &[INDEX, DATA])?;
        let _sealed_index = locked(&dest.join(INDEX), false)?;
        let index = locked(&base.join(INDEX), true)?;
        let mut encrypted = manifest_at(root, id, dest)?;
        let original = manifest_at(root, id, base)?;
        if original.key.is_some() || encrypted.key.is_none() || encrypted.bytes != self.bytes() {
            return Err(VERIFY.into());
        }
        let mut reader = reader_at(&encrypted, dest)?;
        encrypted.key = None;
        // A playback since an interrupted cleanup may have updated only
        // the protected position. Never replace that newer position.
        if published {
            encrypted.offset = original.offset;
        }
        if encrypted != original {
            return Err(VERIFY.into());
        }
        let mut raw = if published && !exists(&base.join(DATA))? {
            None // The previous run removed DATA and stopped before INDEX.
        } else {
            let input = locked(&base.join(DATA), true)?;
            if input.metadata().map_err(|_| INVALID)?.len() != original.bytes {
                return Err(VERIFY.into());
            }
            Some(input)
        };
        let mut check = Zeroizing::new(vec![0u8; BLOCK_SIZE]);
        self.blocks(if published { 3 } else { 2 }, |pos, bytes| {
            reader.read_at(pos, bytes).map_err(|_| VERIFY)?;
            if let Some(raw) = &mut raw {
                let other = &mut check[..bytes.len()];
                raw.read_exact(other).map_err(|_| VERIFY)?;
                if bytes != other {
                    return Err(VERIFY.into());
                }
            }
            Ok(())
        })?;
        if published {
            let _guard = EDIT.lock().map_err(|_| STORAGE)?;
            self.check()?;
            if let Some(media) = raw {
                retire(media)?;
            }
            if exists(&base.join(DATA))? {
                return Err(PENDING.into());
            }
            retire(index)?;
            if exists(&base.join(INDEX))? {
                return Err(PENDING.into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "offline_upgrade_tests.rs"]
mod tests;
