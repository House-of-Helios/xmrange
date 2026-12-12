use super::{Ledger, LedgerError, LedgerKey};
use crate::secrets::{key_file::KeyFile, SecretError};
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub trait KeySource {
    fn load(&self) -> Result<Option<LedgerKey>, SecretError>;
    fn store(&self, key: &LedgerKey) -> Result<(), SecretError>;
}

pub struct AppKeyFile(KeyFile);

impl AppKeyFile {
    pub fn new(path: PathBuf) -> Self {
        Self(KeyFile::new(path))
    }
}

impl KeySource for AppKeyFile {
    fn load(&self) -> Result<Option<LedgerKey>, SecretError> {
        Ok(self.0.load()?.map(LedgerKey::from_bytes))
    }
    fn store(&self, key: &LedgerKey) -> Result<(), SecretError> {
        self.0.store(key.as_bytes())
    }
}

pub struct Opened {
    pub ledger: Option<Ledger>,
    pub note: Option<String>,
}

impl Opened {
    fn without(note: String) -> Self {
        Opened { ledger: None, note: Some(note) }
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn side(path: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{suffix}", path.display()))
}

type Rename = fn(&Path, &Path) -> std::io::Result<()>;

fn os_rename(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::rename(from, to)
}

pub fn quarantine(path: &Path, now_unix: u64) -> std::io::Result<PathBuf> {
    quarantine_with(path, now_unix, os_rename)
}

fn marker(path: &Path) -> PathBuf {
    side(path, ".quarantine")
}

fn sync_dir(path: &Path) -> std::io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::File::open(dir)?.sync_all()
}

fn resume(path: &Path, rename: Rename) -> std::io::Result<()> {
    let m = marker(path);
    let named = match fs::read_to_string(&m) {
        Ok(t) => t.trim().to_string(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let prefix = format!("{}.unreadable-", file_name(path));
    let stamp_ok = named.strip_prefix(&prefix).is_some_and(|rest| {
        let mut parts = rest.split('-');
        let digits = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        digits(parts.next()) && parts.clone().count() <= 1 && parts.next().map_or(true, |n| digits(Some(n)))
    });
    if !stamp_ok || named.contains('/') {
        return Err(std::io::Error::other(format!("{} does not name a move-aside; it was left for a human to look at", file_name(&m))));
    }
    let to = path.with_file_name(&named);
    if !to.exists() {
        if !path.exists() {
            return Err(std::io::Error::other(format!("{} names a move-aside, but neither Ledger file exists", file_name(&m))));
        }
        let back: Vec<&str> = ["-wal", "-shm"].into_iter().filter(|s| side(&to, s).exists()).collect();
        if let Some(s) = back.iter().find(|s| side(path, s).exists()) {
            return Err(std::io::Error::other(format!(
                "an interrupted move-aside left both {} and {}; both were left in place",
                file_name(&side(path, s)),
                file_name(&side(&to, s))
            )));
        }
        for s in back {
            rename(&side(&to, s), &side(path, s))?;
        }
    }
    fs::remove_file(&m)?;
    sync_dir(path)
}

fn quarantine_with(path: &Path, now_unix: u64, rename: Rename) -> std::io::Result<PathBuf> {
    resume(path, rename)?;
    let base = format!("{}.unreadable-{now_unix}", file_name(path));
    let mut to = path.with_file_name(&base);
    let mut n = 1;
    while to.exists() || side(&to, "-wal").exists() || side(&to, "-shm").exists() {
        n += 1;
        to = path.with_file_name(format!("{base}-{n}"));
    }
    {
        use std::io::Write;
        let mut f = fs::File::create(marker(path))?;
        f.write_all(format!("{}\n", file_name(&to)).as_bytes())?;
        f.sync_all()?;
        sync_dir(path)?;
    }
    let mut moved: Vec<&str> = Vec::new();
    let undo = |moved: &[&str]| {
        if moved.iter().all(|s| rename(&side(&to, s), &side(path, s)).is_ok()) {
            let _ = fs::remove_file(marker(path));
        }
    };
    for s in ["-wal", "-shm"] {
        if side(path, s).exists() {
            if let Err(e) = rename(&side(path, s), &side(&to, s)) {
                undo(&moved);
                return Err(e);
            }
            moved.push(s);
        }
    }
    if let Err(e) = rename(path, &to) {
        undo(&moved);
        return Err(e);
    }
    fs::remove_file(marker(path))?;
    sync_dir(path)?;
    if side(path, "-wal").exists() {
        return Err(std::io::Error::other("a -wal file is still beside the old Ledger's name; it was left in place"));
    }
    Ok(to)
}

fn orphan_wal(path: &Path) -> Option<Opened> {
    (!path.exists() && side(path, "-wal").exists()).then(|| {
        Opened::without(format!(
            "a {}-wal file has no Ledger beside it; it was left untouched and this session keeps no history",
            file_name(path)
        ))
    })
}

fn fresh(path: &Path, key: &LedgerKey, note: Option<String>) -> Opened {
    if let Some(refused) = orphan_wal(path) {
        return refused;
    }
    match Ledger::open(path, key) {
        Ok(l) => Opened { ledger: Some(l), note },
        Err(e) => Opened::without(format!("could not start the Ledger ({e}); this session keeps no history")),
    }
}

pub fn open_with(path: &Path, keys: &dyn KeySource, now_unix: u64) -> Opened {
    open_inner(path, keys, now_unix, os_rename)
}

fn open_inner(path: &Path, keys: &dyn KeySource, now_unix: u64, rename: Rename) -> Opened {
    let loaded = match keys.load() {
        Err(e) => return Opened::without(format!("the Ledger key could not be read ({e}); this session keeps no history")),
        Ok(k) => k,
    };
    if let Err(e) = resume(path, rename) {
        return Opened::without(format!("an interrupted move-aside could not be settled ({e}); this session keeps no history"));
    }
    let key = match loaded {
        Some(k) => k,
        None => {
            let mut note = None;
            if path.exists() {
                match quarantine_with(path, now_unix, rename) {
                    Ok(to) => {
                        note = Some(format!(
                            "saved trials could not be read · starting fresh (old file kept as {})",
                            file_name(&to)
                        ))
                    }
                    Err(e) => {
                        return Opened::without(format!(
                            "saved trials could not be read · this session will not save results ({e})"
                        ))
                    }
                }
            }
            if let Some(refused) = orphan_wal(path) {
                return refused;
            }
            let k = LedgerKey::generate();
            if let Err(e) = keys.store(&k) {
                return Opened::without(format!("could not keep a new Ledger key ({e}); this session keeps no history"));
            }
            return fresh(path, &k, note);
        }
    };
    if let Some(refused) = orphan_wal(path) {
        return refused;
    }
    match Ledger::open(path, &key) {
        Ok(l) => Opened { ledger: Some(l), note: None },
        Err(LedgerError::WrongKeyOrNotALedger) | Err(LedgerError::Corrupt(_)) => match quarantine_with(path, now_unix, rename) {
            Ok(to) => fresh(
                path,
                &key,
                Some(format!("the Ledger could not be read with this Mac's key; it was moved aside to {} and a new one started", file_name(&to))),
            ),
            Err(e) => Opened::without(format!("the Ledger could not be read and could not be moved aside ({e}); this session keeps no history")),
        },
        Err(LedgerError::TooNew { found, known }) => Opened::without(format!(
            "the Ledger was written by a newer XMRange (schema {found}; this build knows {known}); it was left untouched and this session keeps no history"
        )),
        Err(e) => Opened::without(format!("could not open the Ledger ({e}); this session keeps no history")),
    }
}

const OPEN_LOCK_WAIT: Duration = Duration::from_secs(10);

fn lock_within(file: File, limit: Duration) -> std::io::Result<Option<File>> {
    let deadline = Instant::now() + limit;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(e)) => return Err(e),
        }
    }
}

pub fn open_default() -> Opened {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let dir = crate::paths::data_dir();
    if let Err(e) = fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir) {
        return Opened::without(format!("could not create the data folder ({e}); this session keeps no history"));
    }
    let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(dir.join("ledger.lock"));
    let _lock = match lock.and_then(|f| lock_within(f, OPEN_LOCK_WAIT)) {
        Ok(Some(f)) => f,
        Ok(None) => return Opened::without("another XMRange process is opening the Ledger; this session keeps no history".into()),
        Err(e) => return Opened::without(format!("could not lock the Ledger for opening ({e}); this session keeps no history")),
    };
    let now = crate::telemetry::now_secs() as u64;
    open_with(&crate::paths::ledger_path(), &AppKeyFile::new(crate::paths::key_path()), now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::{put_canary, read_canary, test_dir};
    use std::fs;
    use std::sync::Mutex;

    #[derive(Default)]
    struct MemKey {
        hex: Mutex<Option<String>>,
        fail: Mutex<Option<SecretError>>,
    }
    impl MemKey {
        fn new() -> Self {
            Self::default()
        }
        fn set_failure(&self, e: Option<SecretError>) {
            *self.fail.lock().unwrap() = e;
        }
        fn get_hex(&self) -> Option<String> {
            self.hex.lock().unwrap().clone()
        }
        fn seed_hex(&self, h: String) {
            *self.hex.lock().unwrap() = Some(h);
        }
    }
    impl KeySource for MemKey {
        fn load(&self) -> Result<Option<LedgerKey>, SecretError> {
            if let Some(e) = self.fail.lock().unwrap().clone() {
                return Err(e);
            }
            self.hex.lock().unwrap().as_deref().map(LedgerKey::from_hex).transpose()
        }
        fn store(&self, key: &LedgerKey) -> Result<(), SecretError> {
            if let Some(e) = self.fail.lock().unwrap().clone() {
                return Err(e);
            }
            let mut slot = self.hex.lock().unwrap();
            if slot.is_some() {
                return Err(SecretError::Io("a Ledger key is already kept".into()));
            }
            *slot = Some(key.to_hex());
            Ok(())
        }
    }

    #[test]
    fn the_open_lock_waits_a_bounded_time() {
        let dir = test_dir("open-lock");
        let open = || fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("ledger.lock")).unwrap();
        let first = lock_within(open(), Duration::ZERO).unwrap().expect("a free lock is taken at once");
        let t0 = Instant::now();
        assert!(lock_within(open(), Duration::from_millis(200)).unwrap().is_none(), "held elsewhere: given up");
        let waited = t0.elapsed();
        assert!(waited >= Duration::from_millis(200) && waited < Duration::from_secs(3), "{waited:?}");
        drop(first);
        assert!(lock_within(open(), Duration::ZERO).unwrap().is_some(), "free again once released");
        let _ = fs::remove_dir_all(&dir);
    }

    fn listing(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn first_launch_makes_a_key_then_a_ledger() {
        let p = test_dir("first").join("l.sqlite");
        let mem = MemKey::new();
        let o = open_with(&p, &mem, 1);
        assert!(o.ledger.is_some() && o.note.is_none());
        let key = mem.get_hex().expect("a key is kept");
        assert_eq!(key.len(), 64);
        drop(o);
        assert!(open_with(&p, &mem, 2).ledger.is_some());
        assert_eq!(mem.get_hex(), Some(key), "the same key, reused");
    }

    #[test]
    fn lost_key_quarantines_and_starts_fresh() {
        let dir = test_dir("lost");
        let p = dir.join("l.sqlite");
        let mem = MemKey::new();
        put_canary(&open_with(&p, &mem, 1).ledger.unwrap(), "old");
        let old_bytes = fs::read(&p).unwrap();
        let emptied = MemKey::new();
        let o = open_with(&p, &emptied, 1_800_000_000);
        assert!(o.note.as_deref().unwrap().contains("starting fresh"), "{:?}", o.note);
        assert_eq!(fs::read(dir.join("l.sqlite.unreadable-1800000000")).unwrap(), old_bytes, "moved, never deleted or rewritten");
        assert_eq!(read_canary(&o.ledger.unwrap()), None, "a fresh Ledger");
    }

    #[test]
    fn a_foreign_ledger_is_moved_aside_and_the_kept_key_stays() {
        let dir = test_dir("foreign");
        let p = dir.join("l.sqlite");
        drop(Ledger::open(&p, &LedgerKey::generate()).unwrap());
        let mem = MemKey::new();
        let kept = LedgerKey::generate();
        mem.seed_hex(kept.to_hex());
        let o = open_with(&p, &mem, 7);
        assert!(o.ledger.is_some() && o.note.as_deref().unwrap().contains("moved aside"));
        assert!(dir.join("l.sqlite.unreadable-7").exists());
        assert_eq!(mem.get_hex(), Some(kept.to_hex()));
    }

    #[test]
    fn an_unreadable_key_never_rekeys() {
        let failures = [SecretError::Io("disk full".into()), SecretError::Corrupt("not valid hex".into())];
        for (i, failure) in failures.into_iter().enumerate() {
            let dir = test_dir(&format!("denied-{i}"));
            let p = dir.join("l.sqlite");
            let mem = MemKey::new();
            drop(open_with(&p, &mem, 1));
            let key_before = mem.get_hex();
            let files_before = listing(&dir);
            let bytes_before = fs::read(&p).unwrap();
            mem.set_failure(Some(failure.clone()));
            let o = open_with(&p, &mem, 2);
            assert!(o.ledger.is_none(), "{failure:?}");
            assert!(o.note.as_deref().unwrap().contains("no history"), "{failure:?}: {:?}", o.note);
            mem.set_failure(None);
            assert_eq!(mem.get_hex(), key_before, "{failure:?} never makes a new key");
            assert_eq!(listing(&dir), files_before, "{failure:?}: nothing moved aside");
            assert_eq!(fs::read(&p).unwrap(), bytes_before, "{failure:?}");
        }
    }

    #[test]
    fn a_newer_ledger_is_left_alone() {
        let dir = test_dir("newer");
        let p = dir.join("l.sqlite");
        let mem = MemKey::new();
        open_with(&p, &mem, 1).ledger.unwrap().conn.pragma_update(None, "user_version", 99).unwrap();
        let before = fs::read(&p).unwrap();
        let o = open_with(&p, &mem, 2);
        assert!(o.ledger.is_none() && o.note.as_deref().unwrap().contains("newer"));
        assert_eq!(fs::read(&p).unwrap(), before);
        assert_eq!(listing(&dir).iter().filter(|n| n.contains("unreadable")).count(), 0);
    }

    struct CannotKeep;
    impl KeySource for CannotKeep {
        fn load(&self) -> Result<Option<LedgerKey>, SecretError> {
            Ok(None)
        }
        fn store(&self, _: &LedgerKey) -> Result<(), SecretError> {
            Err(SecretError::Io("could not keep a new Ledger key".into()))
        }
    }

    #[test]
    fn a_key_that_cannot_be_kept_starts_no_ledger() {
        let p = test_dir("cannotkeep").join("l.sqlite");
        let o = open_with(&p, &CannotKeep, 1);
        assert!(o.ledger.is_none());
        assert!(!p.exists(), "no Ledger is ever written without a kept key");
    }

    #[test]
    fn a_second_move_aside_never_overwrites_the_first() {
        let dir = test_dir("twice");
        let p = dir.join("l.sqlite");
        fs::write(&p, b"first").unwrap();
        assert_eq!(quarantine(&p, 5).unwrap(), dir.join("l.sqlite.unreadable-5"));
        fs::write(&p, b"second").unwrap();
        assert_eq!(quarantine(&p, 5).unwrap(), dir.join("l.sqlite.unreadable-5-2"));
        assert_eq!(fs::read(dir.join("l.sqlite.unreadable-5")).unwrap(), b"first");
        assert_eq!(fs::read(dir.join("l.sqlite.unreadable-5-2")).unwrap(), b"second");
    }

    #[test]
    fn a_kept_key_is_never_overwritten_through_a_store() {
        let mem = MemKey::new();
        let kept = LedgerKey::generate();
        mem.store(&kept).unwrap();
        assert!(mem.store(&LedgerKey::generate()).is_err());
        assert_eq!(mem.get_hex(), Some(kept.to_hex()));
    }

    fn crashed(tag: &str) -> (PathBuf, PathBuf, LedgerKey) {
        let src = test_dir(&format!("{tag}-src")).join("l.sqlite");
        let key = LedgerKey::generate();
        let l = Ledger::open(&src, &key).unwrap();
        put_canary(&l, "tail");
        let dir = test_dir(tag);
        let p = dir.join("l.sqlite");
        fs::copy(&src, &p).unwrap();
        fs::copy(side(&src, "-wal"), side(&p, "-wal")).unwrap();
        let main_only = test_dir(&format!("{tag}-mainonly")).join("l.sqlite");
        fs::copy(&src, &main_only).unwrap();
        drop(l);
        let without_wal = Ledger::open(&main_only, &key).ok().and_then(|l| read_canary(&l));
        assert_eq!(without_wal, None, "the newest commit lives only in the -wal");
        (dir, p, key)
    }

    fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
        listing(dir).into_iter().map(|n| (n.clone(), fs::read(dir.join(&n)).unwrap())).collect()
    }

    fn refuse_wal(from: &Path, to: &Path) -> std::io::Result<()> {
        if from.to_string_lossy().ends_with("-wal") && !to.to_string_lossy().ends_with("l.sqlite-wal") {
            return Err(std::io::Error::other("test: the -wal move is refused"));
        }
        fs::rename(from, to)
    }

    fn refuse_main(from: &Path, to: &Path) -> std::io::Result<()> {
        if from.to_string_lossy().ends_with(".sqlite") {
            return Err(std::io::Error::other("test: the main move is refused"));
        }
        fs::rename(from, to)
    }

    #[test]
    fn quarantine_keeps_the_wal_with_the_ledger() {
        let (dir, p, key) = crashed("q-wal");
        let to = quarantine(&p, 11).unwrap();
        assert_eq!(to, dir.join("l.sqlite.unreadable-11"));
        assert!(!p.exists() && !side(&p, "-wal").exists());
        assert_eq!(read_canary(&Ledger::open(&to, &key).unwrap()).as_deref(), Some("tail"), "the newest commit survives the move");
    }

    #[test]
    fn a_failed_wal_move_moves_nothing_and_makes_nothing() {
        let (dir, p, key) = crashed("q-walfail");
        let before = snapshot(&dir);
        let emptied = MemKey::new();
        let o = open_inner(&p, &emptied, 12, refuse_wal);
        assert!(o.ledger.is_none() && o.note.as_deref().unwrap().contains("will not save results"), "{:?}", o.note);
        assert_eq!(snapshot(&dir), before, "every file where it was, byte for byte; no new Ledger");
        assert_eq!(emptied.get_hex(), None, "no new key");
        assert_eq!(read_canary(&Ledger::open(&p, &key).unwrap()).as_deref(), Some("tail"), "no data lost");
    }

    #[test]
    fn a_failed_main_move_puts_the_wal_back() {
        let (dir, p, key) = crashed("q-mainfail");
        let before = snapshot(&dir);
        assert!(quarantine_with(&p, 13, refuse_main).is_err());
        assert_eq!(snapshot(&dir), before, "the -wal is back beside its Ledger");
        assert_eq!(read_canary(&Ledger::open(&p, &key).unwrap()).as_deref(), Some("tail"));
    }

    #[test]
    fn an_orphan_wal_is_never_discarded() {
        let (dir, p, key) = crashed("orphan");
        fs::remove_file(&p).unwrap();
        let before = snapshot(&dir);
        let emptied = MemKey::new();
        let o = open_with(&p, &emptied, 14);
        assert!(o.ledger.is_none() && o.note.as_deref().unwrap().contains("no Ledger beside it"), "{:?}", o.note);
        assert_eq!(emptied.get_hex(), None, "no new key");
        let kept = MemKey::new();
        kept.seed_hex(key.to_hex());
        assert!(open_with(&p, &kept, 15).ledger.is_none(), "not with a kept key either");
        assert_eq!(snapshot(&dir), before, "no Ledger made, the -wal untouched");
    }

    fn killed_before_main(from: &Path, to: &Path) -> std::io::Result<()> {
        if from.to_string_lossy().ends_with(".sqlite") {
            panic!("test: the process is killed before the main move");
        }
        fs::rename(from, to)
    }

    fn killed_after_main(from: &Path, to: &Path) -> std::io::Result<()> {
        fs::rename(from, to)?;
        if from.to_string_lossy().ends_with(".sqlite") {
            panic!("test: the process is killed after the main move");
        }
        Ok(())
    }

    fn killed(p: &Path, now: u64, rename: Rename) {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| quarantine_with(p, now, rename)));
        assert!(r.is_err(), "the seam stands in for a kill");
    }

    #[test]
    fn a_move_aside_killed_midway_is_resumed_whole() {
        let (dir, p, key) = crashed("q-killed");
        killed(&p, 20, killed_before_main);
        assert!(p.exists() && !side(&p, "-wal").exists(), "the crash left the main file behind");
        assert!(side(&dir.join("l.sqlite.unreadable-20"), "-wal").exists() && marker(&p).exists());
        let emptied = MemKey::new();
        let o = open_with(&p, &emptied, 21);
        assert!(o.ledger.is_some() && o.note.as_deref().unwrap().contains("l.sqlite.unreadable-21"), "{:?}", o.note);
        let aside = dir.join("l.sqlite.unreadable-21");
        assert_eq!(read_canary(&Ledger::open(&aside, &key).unwrap()).as_deref(), Some("tail"), "the newest commit is in the aside copy");
        assert!(listing(&dir).iter().all(|n| !n.contains("unreadable-20") && !n.ends_with(".quarantine")), "{:?}", listing(&dir));
    }

    #[test]
    fn a_move_aside_killed_after_the_main_move_is_kept() {
        let (dir, p, key) = crashed("q-killed-late");
        killed(&p, 22, killed_after_main);
        assert!(!p.exists() && marker(&p).exists());
        let o = open_with(&p, &MemKey::new(), 23);
        assert!(o.ledger.is_some() && o.note.is_none(), "{:?}", o.note);
        assert_eq!(read_canary(&Ledger::open(&dir.join("l.sqlite.unreadable-22"), &key).unwrap()).as_deref(), Some("tail"));
        assert!(!marker(&p).exists());
    }

    #[test]
    fn a_conflicting_interrupted_move_aside_fails_closed() {
        let (dir, p, _) = crashed("q-conflict");
        killed(&p, 24, killed_before_main);
        fs::write(side(&p, "-wal"), b"another wal").unwrap();
        let before = snapshot(&dir);
        let emptied = MemKey::new();
        let o = open_with(&p, &emptied, 25);
        let note = o.note.as_deref().unwrap();
        assert!(o.ledger.is_none() && note.contains("interrupted move-aside"), "{note}");
        assert!(note.contains("l.sqlite-wal") && note.contains("l.sqlite.unreadable-24-wal"), "the note names both files: {note}");
        assert!(quarantine(&p, 26).is_err());
        assert_eq!(snapshot(&dir), before, "nothing moved");
        assert_eq!(emptied.get_hex(), None, "no new key");
    }

    fn marked(tag: &str, text: &str) -> (PathBuf, PathBuf, MemKey) {
        let dir = test_dir(tag);
        let p = dir.join("l.sqlite");
        let mem = MemKey::new();
        put_canary(&open_with(&p, &mem, 1).ledger.unwrap(), "kept");
        fs::write(marker(&p), text).unwrap();
        (dir, p, mem)
    }

    #[test]
    fn a_garbled_marker_fails_closed() {
        for (i, text) in ["", "garbage\n", "l.sqlite.unreadable-\n", "l.sqlite.unreadable-12x\n", "l.sqlite.unreadable-1-2-3\n", "../l.sqlite.unreadable-5\n"].into_iter().enumerate() {
            let (dir, p, mem) = marked(&format!("m-garbled-{i}"), text);
            let before = snapshot(&dir);
            let o = open_with(&p, &mem, 30);
            assert!(o.ledger.is_none() && o.note.as_deref().unwrap().contains("does not name a move-aside"), "{text:?}: {:?}", o.note);
            assert!(quarantine(&p, 31).is_err(), "{text:?}: a quarantine fails closed too");
            assert_eq!(snapshot(&dir), before, "{text:?}: nothing moved, the marker kept");
        }
    }

    #[test]
    fn a_truncated_marker_moves_nothing_and_the_ledger_opens() {
        let (dir, p, mem) = marked("m-truncated", "l.sqlite.unreadable-2");
        let o = open_with(&p, &mem, 32);
        assert!(o.note.is_none(), "{:?}", o.note);
        assert_eq!(read_canary(&o.ledger.unwrap()).as_deref(), Some("kept"));
        assert!(!marker(&p).exists());
        assert!(listing(&dir).iter().all(|n| !n.contains("unreadable")), "{:?}", listing(&dir));
    }

    #[test]
    fn a_marker_with_neither_ledger_fails_closed() {
        let dir = test_dir("m-neither");
        let p = dir.join("l.sqlite");
        fs::write(marker(&p), "l.sqlite.unreadable-5\n").unwrap();
        let emptied = MemKey::new();
        let o = open_with(&p, &emptied, 33);
        assert!(o.ledger.is_none() && o.note.as_deref().unwrap().contains("neither Ledger file exists"), "{:?}", o.note);
        assert_eq!(emptied.get_hex(), None, "no new key");
        assert_eq!(listing(&dir), ["l.sqlite.quarantine"], "nothing made; the marker kept");
    }

    mod app_key_file {
        use super::*;

        #[test]
        fn round_trips_through_the_key_source_trait() {
            let dir = test_dir("appkeyfile");
            let f = AppKeyFile::new(dir.join("app.key"));
            assert!(f.load().unwrap().is_none());
            let k = LedgerKey::generate();
            f.store(&k).unwrap();
            assert!(f.store(&LedgerKey::generate()).is_err(), "an existing key is never overwritten");
            assert_eq!(f.load().unwrap().unwrap().to_hex(), k.to_hex());
        }

        #[test]
        fn a_malformed_key_file_is_kept_and_no_ledger_opens() {
            let dir = test_dir("appkeyfile-bad");
            let key = dir.join("app.key");
            fs::write(&key, "not a key").unwrap();
            let o = open_with(&dir.join("l.sqlite"), &AppKeyFile::new(key.clone()), 1);
            assert!(o.ledger.is_none() && o.note.as_deref().unwrap().contains("key could not be read"));
            assert_eq!(fs::read_to_string(&key).unwrap(), "not a key", "left for a human to look at");
            assert!(!dir.join("l.sqlite").exists());
        }
    }
}
