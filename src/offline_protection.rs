//! Each new copy gets an independent random key. The manifest (including
//! that key) is sealed with user-scoped Windows DPAPI. No plaintext fallback.
use super::{BLOCK_SIZE, INVALID, STORAGE};
use ring::{
    aead::{self, Aad, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use std::{
    fs::File,
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};
use zeroize::{Zeroize, Zeroizing};

pub(super) const MAGIC: &[u8] = b"RustFlix/2\0";
const PROTECTION: &str = "Protection Windows indisponible. Téléchargement interrompu sans enregistrer le contenu en clair.";
const TAG: usize = 16;

pub(super) fn manifest(
    protect: bool,
    root: &Path,
    id: &str,
    bytes: &[u8],
) -> Result<Zeroizing<Vec<u8>>, String> {
    let scope = root.file_name().and_then(|n| n.to_str()).ok_or(INVALID)?;
    let entropy = format!("RustFlix/offline/2/{scope}/{id}");
    let blob = |v: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: v.len() as u32,
        pbData: v.as_ptr().cast_mut(),
    };
    let input = blob(bytes);
    let bind = blob(entropy.as_bytes());
    let mut output = CRYPT_INTEGER_BLOB::default();
    use std::ptr::null;
    // SAFETY: both input buffers are alive and read-only during this call.
    // The returned buffer belongs to Windows and is freed using LocalFree.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &input,
                null(),
                &bind,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                &bind,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 || output.pbData.is_null() {
            return Err(if protect { PROTECTION } else { INVALID }.into());
        }
        let buf = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let mut result = Zeroizing::new(Vec::new());
        if protect {
            result.extend_from_slice(MAGIC);
        }
        result.extend_from_slice(buf);
        buf.zeroize();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}

fn cipher(secret: &[u8; 32]) -> Result<LessSafeKey, String> {
    UnboundKey::new(&aead::AES_256_GCM, secret)
        .map(LessSafeKey::new)
        .map_err(|_| PROTECTION.into())
}
// Each block is written once. A retry generates a fresh key. Two network
// readers can only feed disjoint, sequential intervals under the same key.
fn nonce(index: u64) -> Nonce {
    Nonce::assume_unique_for_key((index as u128).to_be_bytes()[4..].try_into().unwrap())
}
pub(super) fn encoded_len(bytes: u64) -> Option<u64> {
    let blocks = bytes.div_ceil(BLOCK_SIZE as u64);
    if blocks > u32::MAX as u64 {
        return None;
    }
    bytes.checked_add(blocks * TAG as u64)
}

pub(super) struct Writer {
    file: BufWriter<File>,
    cipher: LessSafeKey,
    position: u64,
    first: Interval,
    tail: Option<Interval>,
}

struct Interval {
    block: u64,
    limit: u64,
    pending: Zeroizing<Vec<u8>>,
}
impl Interval {
    fn new(block: u64, limit: u64) -> Self {
        Self {
            block,
            limit,
            pending: Zeroizing::new(Vec::with_capacity(BLOCK_SIZE + TAG)),
        }
    }
}
pub(super) struct Prepared(LessSafeKey);
impl Prepared {
    // Consuming the prepared key prevents a second writer using its nonces.
    pub fn open(self, file: File) -> Writer {
        Writer {
            file: BufWriter::with_capacity(4 * (BLOCK_SIZE + TAG), file),
            cipher: self.0,
            position: 0,
            first: Interval::new(0, u32::MAX as u64),
            tail: None,
        }
    }
}
impl Writer {
    pub fn prepare(secret: &mut [u8; 32]) -> Result<Prepared, String> {
        SystemRandom::new().fill(secret).map_err(|_| PROTECTION)?;
        cipher(secret).map(Prepared)
    }
    pub fn new(file: File, secret: &mut [u8; 32]) -> Result<Self, String> {
        Ok(Self::prepare(secret)?.open(file))
    }
    pub fn split_at(&mut self, offset: u64) -> Result<(), String> {
        let boundary = offset / BLOCK_SIZE as u64;
        if self.first.block != 0
            || !self.first.pending.is_empty()
            || self.tail.is_some()
            || !offset.is_multiple_of(BLOCK_SIZE as u64)
            || boundary == 0
            || boundary >= self.first.limit
        {
            return Err(STORAGE.into());
        }
        self.tail = Some(Interval::new(boundary, self.first.limit));
        self.first.limit = boundary;
        Ok(())
    }
    fn interval(&mut self, tail: bool) -> Result<&mut Interval, String> {
        if tail {
            self.tail.as_mut().ok_or_else(|| STORAGE.into())
        } else {
            Ok(&mut self.first)
        }
    }
    fn flush_block(&mut self, tail: bool) -> Result<(), String> {
        let part = if tail {
            self.tail.as_mut().ok_or(STORAGE)?
        } else {
            &mut self.first
        };
        if part.block >= part.limit {
            return Err(STORAGE.into());
        }
        if self.position != part.block {
            self.file
                .seek(SeekFrom::Start(part.block * (BLOCK_SIZE + TAG) as u64))
                .map_err(|_| STORAGE)?;
        }
        self.cipher
            .seal_in_place_append_tag(nonce(part.block), Aad::empty(), &mut *part.pending)
            .map_err(|_| PROTECTION)?;
        part.block += 1;
        self.file.write_all(&part.pending).map_err(|_| STORAGE)?;
        self.position = part.block;
        part.pending.clear();
        Ok(())
    }
    pub fn push(&mut self, data: &[u8]) -> Result<(), String> {
        self.push_part(false, data)
    }
    pub fn push_part(&mut self, tail: bool, mut data: &[u8]) -> Result<(), String> {
        while !data.is_empty() {
            let part = self.interval(tail)?;
            let n = data.len().min(BLOCK_SIZE - part.pending.len());
            part.pending.extend_from_slice(&data[..n]);
            data = &data[n..];
            if part.pending.len() == BLOCK_SIZE {
                self.flush_block(tail)?;
            }
        }
        Ok(())
    }
    pub fn finish(mut self) -> Result<(), String> {
        if self.tail.is_some()
            && (self.first.block != self.first.limit || !self.first.pending.is_empty())
        {
            return Err(STORAGE.into());
        }
        if !self.first.pending.is_empty() {
            self.flush_block(false)?;
        }
        if self
            .tail
            .as_ref()
            .is_some_and(|part| !part.pending.is_empty())
        {
            self.flush_block(true)?;
        }
        self.file.flush().map_err(|_| STORAGE)?;
        self.file.get_ref().sync_all().map_err(|_| STORAGE.into())
    }
}

pub(super) struct Reader {
    file: File,
    cipher: Option<LessSafeKey>,
    pub len: u64,
    cached: Option<u64>,
    buffer: Zeroizing<Vec<u8>>,
}
impl Reader {
    pub fn new(file: File, len: u64, secret: Option<&[u8; 32]>) -> Result<Self, String> {
        Ok(Self {
            file,
            len,
            cipher: secret.map(cipher).transpose()?,
            cached: None,
            buffer: Zeroizing::new(Vec::new()),
        })
    }
    pub fn read_at(&mut self, mut pos: u64, mut out: &mut [u8]) -> io::Result<()> {
        if pos > self.len || out.len() as u64 > self.len - pos {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let Some(cipher) = self.cipher.as_ref() else {
            self.file.seek(SeekFrom::Start(pos))?;
            return self.file.read_exact(out);
        };
        while !out.is_empty() {
            let index = pos / BLOCK_SIZE as u64;
            let begin = index * BLOCK_SIZE as u64;
            let size = (self.len - begin).min(BLOCK_SIZE as u64) as usize;
            if self.cached != Some(index) {
                self.cached = None;
                self.buffer.resize(size + TAG, 0);
                self.file
                    .seek(SeekFrom::Start(begin + index * TAG as u64))?;
                self.file.read_exact(&mut self.buffer)?;
                cipher
                    .open_in_place(nonce(index), Aad::empty(), &mut self.buffer)
                    .map_err(|_| io::ErrorKind::InvalidData)?;
                self.cached = Some(index);
            }
            let start = (pos - begin) as usize;
            let n = out.len().min(size - start);
            out[..n].copy_from_slice(&self.buffer[start..start + n]);
            pos += n as u64;
            out = &mut out[n..];
        }
        Ok(())
    }
}
