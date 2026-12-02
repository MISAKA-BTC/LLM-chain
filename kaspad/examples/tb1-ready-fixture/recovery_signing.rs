use std::{
    error::Error,
    fs::File,
    io::{Read, Write},
    path::Path,
};

pub(super) fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    let [port, role, slot, directory, packet, approved_digest, output] = args else {
        return Err("expected LOCAL_WRPC_JSON_PORT holder|authorize|common-authorize SLOT CUSTODY SIGNING_PACKET APPROVED_SHA3_512 DETACHED_OUT".into());
    };
    let port = port.parse()?;
    let old_seat = match role.as_str() {
        "holder" => false,
        "authorize" | "common-authorize" => true,
        _ => return Err("unknown recovery signing role".into()),
    };
    let mut request = Vec::new();
    let common = role == "common-authorize";
    let max = if common {
        kaspa_consensus_core::palw_tb1::common_rebootstrap::MAX_PREVIEW_BYTES as u64
    } else {
        64 + 376 + 512 + 10520 + 8064 + 13236
    };
    File::open(packet)?.take(max + 1).read_to_end(&mut request)?;
    if request.len() as u64 > max {
        return Err("oversize recovery signing packet".into());
    }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let signature = if common {
        runtime.block_on(kaspad_lib::sign_common_recovery(
            port,
            directory.as_ref(),
            &request,
            approved_digest.parse()?,
            slot.parse()?,
        ))?
    } else {
        runtime.block_on(kaspad_lib::sign_testnet_recovery(
            port,
            directory.as_ref(),
            &request,
            approved_digest.parse()?,
            slot.parse()?,
            old_seat,
        ))?
    };
    let path = Path::new(output);
    let directory = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut pending = tempfile::NamedTempFile::new_in(directory)?;
    pending.write_all(&signature)?;
    pending.as_file().sync_all()?;
    pending.persist_noclobber(path)?;
    File::open(directory)?.sync_all()?;
    Ok(())
}
