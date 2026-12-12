use anyhow::{bail, Result};
use std::ffi::CStr;
use std::path::{Path, PathBuf};

pub const MIN_FREE_GB: u64 = 140;
pub const CHAIN_SUBDIR: &str = "monero-chain";

const ALLOWED_FS: [&str; 2] = ["apfs", "hfs"];

fn fs_facts(dir: &Path) -> Result<(String, u64)> {
    let c = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes())?;
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        bail!("could not read the drive: {}", std::io::Error::last_os_error());
    }
    let name = unsafe { CStr::from_ptr(st.f_fstypename.as_ptr()) }.to_string_lossy().into_owned();
    Ok((name, st.f_bavail.saturating_mul(u64::from(st.f_bsize))))
}

pub fn validate_dir(folder: Option<&str>) -> Result<Option<String>> {
    let Some(f) = folder.map(str::trim).filter(|f| !f.is_empty()) else { return Ok(None) };
    let mut dir = Path::new(f);
    if !dir.is_dir() {
        bail!("the chain folder must be an existing folder");
    }
    if dir.file_name().is_some_and(|n| n == "lmdb") && dir.join("data.mdb").is_file() {
        dir = dir.parent().unwrap_or(dir);
    }
    if dir.components().any(|c| c.as_os_str() == "Mobile Documents") {
        bail!("this folder is in icloud drive: pick a folder on a local or external drive");
    }
    let probe = dir.join(".xmrange-write-check");
    std::fs::write(&probe, b"").map_err(|e| anyhow::anyhow!("xmrange cannot write in this folder: {e}"))?;
    let _ = std::fs::remove_file(&probe);
    let (fs, free) = fs_facts(dir)?;
    if !ALLOWED_FS.contains(&fs.as_str()) {
        bail!("this drive is formatted {fs}: the monero chain needs apfs or mac os extended");
    }
    if !holds_chain(dir) && free < MIN_FREE_GB * 1_000_000_000 {
        bail!("this drive has {} gb free: the chain needs about {MIN_FREE_GB} gb", free / 1_000_000_000);
    }
    Ok(Some(dir.to_string_lossy().into_owned()))
}

fn holds_chain(dir: &Path) -> bool {
    dir.join("lmdb").join("data.mdb").is_file()
}

pub fn data_dir_in(picked: &Path) -> PathBuf {
    if holds_chain(picked) {
        picked.to_path_buf()
    } else {
        picked.join(CHAIN_SUBDIR)
    }
}

pub const STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(120);
pub const PEER_FILE: &str = "p2pstate.bin";

pub fn args(data: &Path, socks: Option<&str>) -> Vec<String> {
    use crate::node::{OWN_P2P_PORT, OWN_RPC_PORT, OWN_ZMQ_PORT};
    let mut a: Vec<String> = [
        "--non-interactive",
        "--prune-blockchain",
        "--sync-pruned-blocks",
        "--rpc-bind-ip",
        "127.0.0.1",
        "--p2p-bind-ip",
        "127.0.0.1",
        "--hide-my-port",
        "--no-igd",
        "--in-peers",
        "0",
        "--check-updates",
        "disabled",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    a.extend(["--data-dir".into(), data.display().to_string()]);
    a.extend(["--rpc-bind-port".into(), OWN_RPC_PORT.to_string()]);
    a.extend(["--p2p-bind-port".into(), OWN_P2P_PORT.to_string()]);
    a.extend(["--zmq-rpc-bind-port".into(), ZMQ_RPC_PORT.to_string()]);
    a.extend(["--zmq-pub".into(), format!("tcp://127.0.0.1:{OWN_ZMQ_PORT}")]);
    match socks {
        Some(s) => a.extend(["--proxy".into(), s.to_string(), "--out-peers".into(), "12".into()]),
        None => a.extend(["--out-peers".into(), "16".into(), "--enforce-dns-checkpointing".into(), "--enable-dns-blocklist".into()]),
    }
    #[cfg(not(feature = "dev-diagnostics"))]
    a.extend(["--log-file".into(), "/dev/null".into(), "--max-log-file-size".into(), "0".into()]);
    #[cfg(feature = "dev-diagnostics")]
    a.extend(["--log-file".into(), crate::paths::data_dir().join("logs/monerod.log").display().to_string()]);
    a
}

pub const ZMQ_RPC_PORT: u16 = 3635;

pub struct Node {
    proc: Option<crate::sidecar::Sidecar>,
    data: PathBuf,
}

impl Node {
    pub fn start(picked: &Path, socks: Option<&str>) -> Result<Node> {
        if !picked.is_dir() {
            bail!("the chain folder is gone · reconnect its drive or choose another folder");
        }
        let data = data_dir_in(picked);
        std::fs::create_dir_all(&data)?;
        let proc = crate::sidecar::Sidecar::spawn_graced("monerod", &crate::paths::monerod_binary(), &args(&data, socks), &data, &[], STOP_GRACE)?;
        Ok(Node { proc: Some(proc), data })
    }

    pub fn exited(&mut self) -> Option<String> {
        self.proc.as_mut().and_then(|p| p.exited())
    }

    pub fn folder_present(&self) -> bool {
        self.data.is_dir()
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        if let Some(p) = self.proc.take() {
            p.stop();
        }
        let _ = std::fs::remove_file(self.data.join(PEER_FILE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_node_binds_local_only_and_tor_carries_every_peer() {
        let a = args(Path::new("/chain"), None).join(" ");
        for want in ["--rpc-bind-ip 127.0.0.1", "--p2p-bind-ip 127.0.0.1", "--rpc-bind-port 3632", "--p2p-bind-port 3634", "--zmq-rpc-bind-port 3635", "--zmq-pub tcp://127.0.0.1:3633", "--in-peers 0", "--check-updates disabled", "--hide-my-port", "--data-dir /chain", "--prune-blockchain", "--enforce-dns-checkpointing"] {
            assert!(a.contains(want), "missing {want}: {a}");
        }
        assert!(!a.contains("--proxy"));
        let t = args(Path::new("/chain"), Some("127.0.0.1:3640")).join(" ");
        assert!(t.contains("--proxy 127.0.0.1:3640") && !t.contains("dns"), "{t}");
        assert_eq!(crate::node::ports(crate::settings::NodeChoice::Own), (3632, 3633), "p2pool reads the node's own ports");
    }

    #[test]
    fn a_folder_is_checked_before_the_chain_goes_there() {
        assert_eq!(validate_dir(None).unwrap(), None);
        assert_eq!(validate_dir(Some("  ")).unwrap(), None, "empty is off");
        assert!(validate_dir(Some("/definitely/not/here")).unwrap_err().to_string().contains("existing folder"));
        let d = crate::paths::scratch_dir("node-dir").unwrap();
        let (fs, _) = fs_facts(&d).unwrap();
        assert!(ALLOWED_FS.contains(&fs.as_str()), "this Mac's own drive: {fs}");
        match validate_dir(Some(d.to_str().unwrap())) {
            Ok(Some(saved)) => assert_eq!(saved, d.to_str().unwrap()),
            Err(e) => assert!(e.to_string().contains("gb free"), "{e}"),
            Ok(None) => panic!("a real folder is not off"),
        }
        assert!(!d.join(".xmrange-write-check").exists(), "the write check leaves nothing");
    }

    #[test]
    fn an_existing_chain_is_used_where_it_is() {
        let d = crate::paths::scratch_dir("node-existing").unwrap();
        assert_eq!(data_dir_in(&d), d.join(CHAIN_SUBDIR));
        std::fs::create_dir_all(d.join("lmdb")).unwrap();
        std::fs::write(d.join("lmdb/data.mdb"), b"").unwrap();
        assert_eq!(data_dir_in(&d), d);
        assert!(validate_dir(Some(d.to_str().unwrap())).is_ok(), "a chain already there needs no free space");
        let picked_lmdb = d.join("lmdb");
        assert_eq!(validate_dir(Some(picked_lmdb.to_str().unwrap())).unwrap().as_deref(), d.to_str(), "a picked lmdb folder means its parent");
    }
}
