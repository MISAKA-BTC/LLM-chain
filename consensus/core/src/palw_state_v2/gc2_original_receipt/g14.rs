use super::super::{
    PalwBlockContextV2, PalwStateV2Error, TransitionBuilder, gc2_protocol_profile,
    qf1_terminal_court::TABLE,
};
use super::{
    OriginalOpening, retain_original,
    source::{OriginalSource, read_source},
};
use crate::{
    Hash64, palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_tb1::panel_reply_carrier::PanelReplayDuty,
};
use sha3::{Digest, Sha3_512};
use std::io::{self, ErrorKind};

fn invalid() -> io::Error {
    io::Error::new(
        ErrorKind::InvalidData,
        "GC2 G14 receipt differs from its native single-attestor duty",
    )
}

pub(crate) fn g14_approval(source: &OriginalSource, draw: &PanelReplayDuty) -> io::Result<Hash64> {
    if draw.selected.len() != 1
        || draw.original != source.subject.original_id
        || draw.original_block != source.original_block
        || draw.deadline != source.deadline
        || draw.chain != source.work.network_id.as_bytes()
    {
        return Err(invalid());
    }
    let input = (
        source.work.protocol_profile,
        source.work.execution_context_id().map_err(|_| invalid())?,
        source.subject.subject_id().map_err(|_| invalid())?,
        draw.certificate,
        draw.duty,
        draw.selected[0],
    );
    Ok(Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/PALW/GC2/native-g14-approval/v1")
            .chain_update(borsh::to_vec(&input)?)
            .finalize()
            .into(),
    ))
}

pub(super) fn check_opening(
    opening: &OriginalOpening,
    route: &PalwKernelRouteStateV1,
) -> io::Result<()> {
    if gc2_protocol_profile::read(route)?.is_none() {
        return Ok(());
    }
    let id = opening.subject.original_id;
    let source = read_source(route, id)?.ok_or_else(invalid)?;
    let raw = route
        .aux
        .get(&(TABLE, [b"D".as_slice(), id.as_byte_slice()].concat()))
        .ok_or_else(invalid)?;
    // Single native G14 position: five fixed 64-byte values, u64, Vec length, one hash.
    if raw.len() != 5 * 64 + 8 + 4 + 64 {
        return Err(invalid());
    }
    let draw: PanelReplayDuty = borsh::from_slice(raw)?;
    if opening.work != source.work
        || opening.subject != source.subject
        || opening.original_block != source.original_block
        || opening.g14_approval != g14_approval(&source, &draw)?
    {
        return Err(invalid());
    }
    Ok(())
}

/// Native QF1 already verified the actual owner, signature, reserved single
/// attestor, Original, deadline, selected parent and accepting block. Bind that
/// exact approved duty to the GC2 source in the same state transaction.
pub(crate) fn retain_g14(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    claim: Hash64,
    draw: &PanelReplayDuty,
) -> Result<(), PalwStateV2Error> {
    let mismatch =
        || PalwStateV2Error::DeltaMismatch("GC2 G14 approval differs from its Original source");
    let route = builder.state.kernel_route.as_ref().ok_or_else(mismatch)?;
    let Some(source) = read_source(route, claim).map_err(|_| mismatch())? else {
        return Ok(());
    };
    let opening = OriginalOpening {
        work: source.work,
        subject: source.subject,
        original_block: source.original_block,
        g14_block: point.block,
        g14_approval: g14_approval(&source, draw).map_err(|_| mismatch())?,
    };
    retain_original(builder, &opening)?;
    super::super::gc2_dealer_lifecycle::selected_slots::record_claim(
        builder, point, source.work.registration_slot_key, claim, source.deadline, true,
    )
}
