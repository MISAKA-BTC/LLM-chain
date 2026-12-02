use std::{
    error::Error,
    fs::File,
    io::{Read, Write},
    path::Path,
};

pub(super) fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    let [port, role, slot, directory, packet, approved_digest, output] = args else {
        return Err("expected LOCAL_WRPC_JSON_PORT common-authorize SLOT CUSTODY SIGNING_PACKET APPROVED_SHA3_512 DETACHED_OUT".into());
    };
    let port = port.parse()?;
    if role != "common-authorize" {
        return Err("new recovery signatures require common-authorize".into());
    }
    let mut request = Vec::new();
    let max = kaspa_consensus_core::palw_tb1::common_rebootstrap::MAX_PREVIEW_BYTES as u64;
    File::open(packet)?.take(max + 1).read_to_end(&mut request)?;
    if request.len() as u64 > max {
        return Err("oversize recovery signing packet".into());
    }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let signature = runtime.block_on(kaspad_lib::sign_common_recovery(
        port, directory.as_ref(), &request, approved_digest.parse()?, slot.parse()?,
    ))?;
    let path = Path::new(output);
    let directory = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut pending = tempfile::NamedTempFile::new_in(directory)?;
    pending.write_all(&signature)?;
    pending.as_file().sync_all()?;
    pending.persist_noclobber(path)?;
    File::open(directory)?.sync_all()?;
    Ok(())
}
