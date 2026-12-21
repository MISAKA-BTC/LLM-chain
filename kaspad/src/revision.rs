// The node may have its own revision while the shared libraries are reused.
// Preserve the existing short-hash wire encoding and never mutate the cached
// SystemInfo shared with other users of kaspa-utils.
use kaspa_utils::{hex::FromHex, sysinfo::SystemInfo};

pub fn hash_str() -> Option<&'static str> {
    #[cfg(node_revision)]
    return Some(env!("MISAKA_NODE_FULL"));
    #[cfg(not(node_revision))]
    kaspa_utils::git::hash_str()
}

fn short_hash() -> Option<&'static str> {
    #[cfg(node_revision)]
    return Some(env!("MISAKA_NODE_SHORT"));
    #[cfg(not(node_revision))]
    kaspa_utils::git::short_hash_str()
}

pub(crate) fn long_version() -> &'static str {
    #[cfg(node_revision)]
    return concat!(env!("CARGO_PKG_VERSION"), " ", env!("MISAKA_NODE_FULL"));
    #[cfg(not(node_revision))]
    env!("CARGO_PKG_VERSION")
}

pub(crate) fn with_short_hash(version: &str) -> String {
    match short_hash() {
        Some(hash) => format!("{version}-{hash}"),
        None => version.to_owned(),
    }
}

pub(crate) fn system_info() -> SystemInfo {
    let mut info = SystemInfo::default();
    if let (Some(full), Some(short)) = (hash_str(), short_hash()) {
        info.git_hash = Vec::from_hex(full).ok();
        info.git_short_hash = Vec::from_hex(short).ok();
        info.version = with_short_hash(concat!("v", env!("CARGO_PKG_VERSION")));
    }
    info
}
