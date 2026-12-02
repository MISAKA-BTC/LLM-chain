use std::error::Error;

pub(super) fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    let [port, role, slot, directory, packet, approved_digest, output] = args else {
        return Err("expected LOCAL_WRPC_JSON_PORT common-authorize SLOT CUSTODY SIGNING_PACKET APPROVED_SHA3_512 DETACHED_OUT".into());
    };
    let port = port.parse()?;
    if role != "common-authorize" {
        return Err("new recovery signatures require common-authorize".into());
    }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(misaka_palw_remote::tb1_exposure::recovery_authorization::sign_common_recovery_file(
        port, directory.as_ref(), packet.as_ref(), approved_digest.parse()?, slot.parse()?, output.as_ref(),
    ))
}
