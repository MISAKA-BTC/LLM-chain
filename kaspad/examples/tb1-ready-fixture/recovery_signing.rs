use std::error::Error;

pub(super) fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    let (local, args) = match args {
        [network, manifest, pin, economics, rest @ ..] if network == "devnet-1" => {
            let profile = kaspa_consensus_core::config::paid_devnet::GenesisManifest::load_pinned(network, manifest.as_ref(), pin)?;
            (Some(profile.assemble(economics.as_ref())?), rest)
        }
        _ => (None, args),
    };
    let [port, role, slot, directory, packet, approved_digest, output] = args else {
        return Err("expected LOCAL_WRPC_JSON_PORT common-authorize SLOT CUSTODY SIGNING_PACKET APPROVED_SHA3_512 DETACHED_OUT".into());
    };
    let port = port.parse()?;
    if role != "common-authorize" {
        return Err("new recovery signatures require common-authorize".into());
    }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    if let Some(params) = local {
        return runtime.block_on(misaka_palw_remote::tb1_exposure::recovery_authorization::sign_common_recovery_file_for(
            &params,
            port,
            directory.as_ref(),
            packet.as_ref(),
            approved_digest.parse()?,
            slot.parse()?,
            output.as_ref(),
        ));
    }
    runtime.block_on(misaka_palw_remote::tb1_exposure::recovery_authorization::sign_common_recovery_file(
        port,
        directory.as_ref(),
        packet.as_ref(),
        approved_digest.parse()?,
        slot.parse()?,
        output.as_ref(),
    ))
}
