//! Prepare bounded public TB1 control payloads from existing signed packets.
use crate::paid_hex64::read;
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        rebootstrap::RecoveryPurpose,
        release_batch_carrier::{MAX_SUCCESSOR_PACKET_BYTES, assemble_successor_batch_at},
        short_freeze::{CERTIFICATE_BYTES, ShortFreeze, VOTE_BYTES},
    },
};
use std::{error::Error, path::Path};

pub fn freeze_payload<P: AsRef<Path>>(
    params: &Params,
    state: &PalwChainStateV2,
    purpose: RecoveryPurpose,
    close: Hash64,
    files: &[P],
) -> Result<Vec<u8>, Box<dyn Error>> {
    match files {
        [certificate] => {
            let bytes = read(certificate.as_ref(), CERTIFICATE_BYTES)?;
            ShortFreeze::verify_for_funding(params, state, purpose, close, &bytes)?;
            Ok(bytes)
        }
        [a, b, c] => {
            let votes = [read(a.as_ref(), VOTE_BYTES)?, read(b.as_ref(), VOTE_BYTES)?, read(c.as_ref(), VOTE_BYTES)?];
            Ok(ShortFreeze::assemble(params, state, purpose, close, votes.each_ref().map(Vec::as_slice))?)
        }
        _ => Err("expected one short freeze certificate or three original votes".into()),
    }
}

pub fn batch_payload<P: AsRef<Path>>(
    params: &Params,
    state: &PalwChainStateV2,
    purpose: RecoveryPurpose,
    close: Hash64,
    files: &[P],
) -> Result<Vec<u8>, Box<dyn Error>> {
    let daa = state.last_point().ok_or("missing TB1 signing point")?.daa_score;
    batch_payload_at(params, state, purpose, close, files, kaspa_consensus_core::palw_tb1::split_windows::Service::Release, daa)
}

pub fn batch_payload_at_point<P: AsRef<Path>>(
    params: &Params,
    state: &PalwChainStateV2,
    purpose: RecoveryPurpose,
    close: Hash64,
    files: &[P],
    blue: u64,
    daa: u64,
) -> Result<Vec<u8>, Box<dyn Error>> {
    if !(3..=4).contains(&files.len()) {
        return Err("expected three or four signed holder packets".into());
    }
    let packets = files.iter().map(|path| read(path.as_ref(), MAX_SUCCESSOR_PACKET_BYTES)).collect::<Result<Vec<_>, _>>()?;
    Ok(kaspa_consensus_core::palw_tb1::release_batch_carrier::assemble_successor_batch_at_point(
        params,
        state,
        purpose,
        close,
        &packets,
        kaspa_consensus_core::palw_tb1::split_windows::Service::Release,
        blue,
        daa,
    )?)
}

pub fn batch_payload_at<P: AsRef<Path>>(
    params: &Params,
    state: &PalwChainStateV2,
    purpose: RecoveryPurpose,
    close: Hash64,
    files: &[P],
    service: kaspa_consensus_core::palw_tb1::split_windows::Service,
    daa: u64,
) -> Result<Vec<u8>, Box<dyn Error>> {
    if !(3..=4).contains(&files.len()) {
        return Err("expected three or four signed holder packets".into());
    }
    let packets = files.iter().map(|path| read(path.as_ref(), MAX_SUCCESSOR_PACKET_BYTES)).collect::<Result<Vec<_>, _>>()?;
    Ok(assemble_successor_batch_at(params, state, purpose, close, &packets, service, daa)?)
}
