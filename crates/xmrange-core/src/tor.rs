use crate::sidecar::Sidecar;
use anyhow::Result;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::time::Duration;

pub const SOCKS_PORT: u16 = 3640;
pub const BOOTSTRAP_LIMIT: Duration = Duration::from_secs(180);

const CACHE_LIMIT: u64 = 64 * 1024 * 1024;

fn bound_cache(cache: &Path) {
    if dir_size(cache) > CACHE_LIMIT {
        let _ = fs::remove_dir_all(cache);
    }
}

fn dir_size(p: &Path) -> u64 {
    let entries = fs::read_dir(p).into_iter().flatten().flatten();
    entries
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            _ => e.metadata().map(|m| m.len()).unwrap_or(0),
        })
        .sum()
}

pub fn socks_addr() -> String {
    format!("127.0.0.1:{SOCKS_PORT}")
}

pub struct Tor {
    proc: Sidecar,
}

impl Tor {
    pub fn start(cancel: &dyn Fn() -> bool) -> Result<Tor> {
        let dir = crate::paths::data_dir().join("tor");
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let q = |p: &std::path::Path| crate::sidecar::quoted(&p.display().to_string());
        let config = dir.join("arti.toml");
        let text = format!(
            "[proxy]\nsocks_listen = \"{}\"\ndns_listen = 0\n\n[storage]\ncache_dir = {}\nstate_dir = {}\n\n[logging]\nconsole = \"info\"\n\n[address_filter]\nallow_onion_addrs = true\n",
            socks_addr(),
            q(&dir.join("cache")),
            q(&dir.join("state")),
        );
        let mut f = fs::OpenOptions::new().create(true).write(true).truncate(true).mode(0o600).open(&config)?;
        std::io::Write::write_all(&mut f, text.as_bytes())?;
        let args = vec!["proxy".to_string(), "-c".to_string(), config.display().to_string()];
        bound_cache(&dir.join("cache"));
        let mut proc = Sidecar::spawn("arti", &crate::paths::arti_binary(), &args, &config, &[])?;
        proc.wait_until(BOOTSTRAP_LIMIT, cancel, |p| p.said("Sufficiently bootstrapped"))?;
        Ok(Tor { proc })
    }

    pub fn exited(&mut self) -> Option<String> {
        self.proc.exited()
    }

    pub fn stop(self) {
        self.proc.stop();
    }
}

static SHARED: std::sync::Mutex<(Option<Tor>, usize)> = std::sync::Mutex::new((None, 0));

pub struct Lease(());

impl Lease {
    pub fn exited(&mut self) -> Option<String> {
        SHARED.lock().unwrap_or_else(|e| e.into_inner()).0.as_mut().and_then(Tor::exited)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut s = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        s.1 = s.1.saturating_sub(1);
        if s.1 == 0 {
            if let Some(t) = s.0.take() {
                drop(s);
                t.stop();
            }
        }
    }
}

pub fn acquire(cancel: &dyn Fn() -> bool) -> Result<Lease> {
    static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _starting = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    let dead = {
        let mut s = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        if s.0.as_mut().is_some_and(|t| t.exited().is_none()) {
            s.1 += 1;
            return Ok(Lease(()));
        }
        s.0.take()
    };
    if let Some(dead) = dead {
        dead.stop();
    }
    let tor = Tor::start(cancel)?;
    let mut s = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    s.0 = Some(tor);
    s.1 += 1;
    Ok(Lease(()))
}

pub fn running() -> bool {
    SHARED.lock().unwrap_or_else(|e| e.into_inner()).0.is_some()
}

#[cfg(all(test, feature = "dev-diagnostics"))]
mod tests {
    use super::*;

    #[test]
    fn a_cache_over_the_limit_goes_and_state_stays() {
        let d = crate::paths::scratch_dir("tor-cache").unwrap();
        let (cache, state) = (d.join("cache"), d.join("state"));
        fs::create_dir_all(cache.join("sub")).unwrap();
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("guards"), "g").unwrap();
        let big = fs::File::create(cache.join("sub/blob")).unwrap();
        big.set_len(CACHE_LIMIT).unwrap();
        bound_cache(&cache);
        assert!(cache.join("sub/blob").exists(), "at the limit the cache stays");
        fs::write(cache.join("one-more"), "x").unwrap();
        bound_cache(&cache);
        assert!(!cache.exists(), "over the limit the cache goes");
        assert!(state.join("guards").exists(), "state is never touched");
        bound_cache(&cache);
    }
}
