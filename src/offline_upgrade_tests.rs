use super::*;

// Only an isolated synthetic library, never the active Windows media profile.
struct Sample {
    root: PathBuf,
    base: PathBuf,
    bytes: Vec<u8>,
}
impl Drop for Sample {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn remote(id: &str) -> Result<Value, String> {
    Ok(json!({"id":id,"kind":"movie","title":"Exemple","duration":125000,"offset":13400}))
}
impl Sample {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("rustflix-upgrade-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let base = dir_for(&root, "42").unwrap();
        fs::create_dir(&base).unwrap();
        let bytes: Vec<u8> = (0..2 * BLOCK_SIZE + 31).map(|i| (i % 251) as u8).collect();
        let mut rec = Record::new(&remote("42").unwrap()).unwrap();
        rec.added = 74;
        rec.bytes = bytes.len() as u64;
        fs::write(base.join(DATA), &bytes).unwrap();
        rec.write(&base).unwrap();
        Self { root, base, bytes }
    }
    fn task(&self) -> Protection {
        Protection::new(find(&self.root, "42").unwrap())
    }
    fn stage(&self) -> Staging {
        let rec = manifest_at(&self.root, "42", &self.base).unwrap();
        self.task().encrypt(&self.root, &self.base, rec).unwrap()
    }
    fn publish(&self) {
        let stage = self.stage();
        self.task()
            .verify(&self.root, "42", &self.base, &stage.0)
            .unwrap();
        fs::rename(&stage.0, self.base.join(PROTECTED)).unwrap();
    }
    fn intact(&self) {
        assert_eq!(fs::read(self.base.join(DATA)).unwrap(), self.bytes);
        let rec = manifest_at(&self.root, "42", &self.base).unwrap();
        assert!(rec.key.is_none());
        assert_eq!((rec.offset, rec.added), (13400, 74));
    }
}

#[test]
fn legacy_upgrade_preserves_every_byte_metadata_and_scoped_operations() {
    let sample = Sample::new();
    let root = &sample.root;
    let task = sample.task();
    let stale = CopyPlan::inspect(root.clone()).unwrap();
    assert!(task.explanation().contains("Mio"));
    task.run(root, remote, free_bytes).unwrap();
    assert_eq!(task.progress().1, 1.);
    assert!(!sample.base.join(DATA).exists());
    assert!(!sample.base.join(INDEX).exists());
    let item = find(root, "42").unwrap();
    assert_eq!(item["protected"], true);
    assert_eq!(item["pendingProtection"], false);
    assert_eq!(item["added"], 74);
    assert_eq!(item["offset"], 13400);
    assert!(
        stale.erase().is_err(),
        "pre-upgrade consent cannot erase the new pair"
    );
    let sealed = sample.base.join(PROTECTED);
    assert_ne!(fs::read(sealed.join(DATA)).unwrap(), sample.bytes);
    assert!(
        fs::read(sealed.join(INDEX))
            .unwrap()
            .starts_with(protection::MAGIC)
    );
    let mut buffer = vec![0; sample.bytes.len()];
    open_file(root, "42")
        .unwrap()
        .read_at(0, &mut buffer)
        .unwrap();
    assert_eq!(buffer, sample.bytes);
    assert!(sample.task().run(root, remote, free_bytes).is_err());
    set_offset(root, "42", 44000).unwrap();
    assert_eq!(find(root, "42").unwrap()["offset"], 44000);
    assert_eq!(page(root, 0).unwrap()["total"], 1);
    let plan = CopyPlan::inspect(root.clone()).unwrap();
    assert_eq!((plan.count(), plan.legacy, plan.skipped), (1, 0, 0));
    plan.erase().unwrap();
    assert!(!sample.base.exists());
}

#[test]
fn legacy_upgrade_refuses_busy_denied_stale_or_low_space() {
    let sample = Sample::new();
    let root = &sample.root;
    let task = sample.task();
    let mut server = Server::local("http://127.0.0.1:1", "fixture");
    server.restrict_downloads(false);
    assert_eq!(task.apply(root, &server).unwrap_err(), DENIED);
    let lease = Lease::acquire(root, "42").unwrap();
    assert_eq!(task.run(root, remote, free_bytes).unwrap_err(), BUSY);
    drop(lease);
    assert_eq!(task.run(root, remote, |_| Ok(0)).unwrap_err(), SPACE);
    assert!(task.run(root, |_| remote("43"), free_bytes).is_err());
    assert!(task.run(root, |_| Err(DENIED.into()), free_bytes).is_err());
    let mut stale = sample.task();
    stale.item["added"] = json!(75);
    assert_eq!(stale.run(root, remote, free_bytes).unwrap_err(), CHANGED);
    fs::write(sample.base.join("unknown"), "untouched").unwrap();
    assert_eq!(task.run(root, remote, free_bytes).unwrap_err(), CHANGED);
    assert_eq!(fs::read(sample.base.join("unknown")).unwrap(), b"untouched");
    sample.intact();
}

#[test]
fn legacy_upgrade_cancellation_and_damaged_stage_keep_the_original() {
    let sample = Sample::new();
    let root = &sample.root;
    let task = sample.task();
    let error = task
        .run(root, remote, |_| {
            task.cancel();
            Ok(u64::MAX)
        })
        .unwrap_err();
    assert_eq!(error, CANCEL);
    assert!(!sample.base.join(STAGE).exists());
    sample.intact();
    let stage = sample.stage();
    let path = stage.0.join(DATA);
    let mut damaged = fs::read(&path).unwrap();
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(path, damaged).unwrap();
    assert_eq!(
        sample
            .task()
            .verify(root, "42", &sample.base, &stage.0)
            .unwrap_err(),
        VERIFY
    );
    assert!(!sample.base.join(PROTECTED).exists());
    sample.intact();
}

#[test]
fn legacy_upgrade_restarts_only_its_own_authenticated_partial_stage() {
    let sample = Sample::new();
    let root = &sample.root;
    let staged = sample.base.join(STAGE);
    fs::create_dir(&staged).unwrap();
    fs::write(staged.join(INDEX), b"unrelated").unwrap();
    assert!(sample.task().run(root, remote, free_bytes).is_err());
    assert_eq!(fs::read(staged.join(INDEX)).unwrap(), b"unrelated");
    sample.intact();
    fs::remove_file(staged.join(INDEX)).unwrap();
    fs::remove_dir(&staged).unwrap();
    let handle = sample.stage();
    let interrupted = root.join("interrupted");
    fs::rename(&handle.0, &interrupted).unwrap();
    drop(handle);
    fs::rename(&interrupted, &staged).unwrap();
    File::options()
        .write(true)
        .open(staged.join(DATA))
        .unwrap()
        .set_len(64)
        .unwrap();
    assert_eq!(sample.task().item["pendingProtection"], true);
    sample.task().run(root, remote, free_bytes).unwrap();
    assert_eq!(sample.task().item["protected"], true);
    assert!(!staged.exists());
}

#[test]
fn legacy_upgrade_never_reclaims_a_regular_download_as_its_own_stage() {
    let sample = Sample::new();
    let staged = sample.base.join(STAGE);
    fs::create_dir(&staged).unwrap();
    let mut rec = manifest_at(&sample.root, "42", &sample.base).unwrap();
    let output = File::create_new(staged.join(DATA)).unwrap();
    let mut writer =
        protection::Writer::new(output, &mut rec.key.insert(MediaKey([0; 32])).0).unwrap();
    writer.push(&sample.bytes).unwrap();
    writer.finish().unwrap();
    rec.write_scoped(&sample.root, &staged, &rec.id).unwrap();
    let original = fs::read(staged.join(DATA)).unwrap();
    assert!(sample.task().run(&sample.root, remote, free_bytes).is_err());
    assert_eq!(fs::read(staged.join(DATA)).unwrap(), original);
    sample.intact();
}

#[test]
fn legacy_upgrade_recovers_both_cleanup_boundaries_without_reverting_progress() {
    for data_removed in [false, true] {
        let sample = Sample::new();
        let root = &sample.root;
        sample.publish();
        if data_removed {
            fs::remove_file(sample.base.join(DATA)).unwrap();
        }
        let current = sample.task();
        assert_eq!(current.item["pendingProtection"], true);
        assert!(remove(root, "42").is_err());
        let plan = CopyPlan::inspect(root.clone()).unwrap();
        assert_eq!((plan.count(), plan.skipped), (0, 1));
        set_offset(root, "42", 54000).unwrap();
        sample
            .task()
            .run(root, remote, |_| {
                panic!("cleanup must not need a third copy")
            })
            .unwrap();
        assert!(!sample.base.join(INDEX).exists());
        assert!(!sample.base.join(DATA).exists());
        assert_eq!(sample.task().item["pendingProtection"], false);
        assert_eq!(sample.task().item["offset"], 54000);
    }
}

#[test]
fn legacy_upgrade_will_not_retire_original_after_final_corruption_or_access_conflict() {
    let sample = Sample::new();
    sample.publish();
    let guard = reader_at(
        &manifest_at(&sample.root, "42", &sample.base).unwrap(),
        &sample.base,
    )
    .unwrap();
    assert!(sample.task().run(&sample.root, remote, free_bytes).is_err());
    drop(guard);
    sample.intact();
    let data = sample.base.join(PROTECTED).join(DATA);
    let mut changed = fs::read(&data).unwrap();
    changed[BLOCK_SIZE + 50] ^= 1;
    fs::write(data, changed).unwrap();
    assert_eq!(
        sample
            .task()
            .run(&sample.root, remote, free_bytes)
            .unwrap_err(),
        VERIFY
    );
    sample.intact();
}
