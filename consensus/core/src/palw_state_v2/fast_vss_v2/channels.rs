//! New three-purpose channel openings, co-signed by the real duty owner and
//! operational key. A legacy ROLE channel never grants Gate C authority.
use super::*;
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
pub const TAG: &[u8; 8] = b"TB1CKY02";
pub const OWNER_DOMAIN: &[u8] = b"MISAKA/PALW/three-purpose/channel-owner/v2";
pub const WORKER_DOMAIN: &[u8] = b"MISAKA/PALW/three-purpose/channel-worker/v2";
const CHANNEL: &[u8] = b"FastVss/v2/channels/";
const MESSAGE_BYTES: usize = 8 + 64 + 1 + 3 * 2592;
const PAYLOAD_BYTES: usize = MESSAGE_BYTES + 2 * 4627;

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ChannelKeysReceiptV2 {
    pub lease: Hash64,
    pub seat: u8,
    pub keys: [[u8; 2592]; 3],
    pub accepted: PhaseCutV2,
    pub signatures: Vec<u8>,
}
#[derive(Clone)]
pub struct VerifiedChannelKeysV2 {
    parent: Hash64,
    row: ChannelKeysReceiptV2,
}
fn channel_key(lease: Hash64, seat: u8) -> Vec<u8> {
    [CHANNEL, lease.as_byte_slice(), &[seat]].concat()
}
pub fn message(lease: Hash64, seat: u8, keys: &[[u8; 2592]; 3]) -> io::Result<Vec<u8>> {
    if lease == Hash64::default()
        || seat >= 4
        || keys.iter().any(|key| *key == [0; 2592])
        || keys[0] == keys[1]
        || keys[0] == keys[2]
        || keys[1] == keys[2]
    {
        return Err(invalid("channel opening must bind three distinct real keys"));
    }
    let mut out = Vec::with_capacity(MESSAGE_BYTES);
    out.extend_from_slice(TAG);
    out.extend_from_slice(lease.as_byte_slice());
    out.push(seat);
    for key in keys {
        out.extend_from_slice(key);
    }
    Ok(out)
}
fn decode(payload: &[u8]) -> io::Result<(Hash64, u8, [[u8; 2592]; 3])> {
    if payload.len() != PAYLOAD_BYTES || !payload.starts_with(TAG) {
        return Err(invalid("invalid three-purpose channel wire"));
    }
    let lease = Hash64::from_bytes(payload[8..72].try_into().expect("fixed channel header"));
    let seat = payload[72];
    let keys = std::array::from_fn(|i| payload[73 + i * 2592..73 + (i + 1) * 2592].try_into().expect("fixed channel key"));
    if message(lease, seat, &keys)?.as_slice() != &payload[..MESSAGE_BYTES] {
        return Err(invalid("noncanonical channel message"));
    }
    Ok((lease, seat, keys))
}
fn authenticate(state: &PalwChainStateV2, row: &ChannelKeysReceiptV2) -> io::Result<()> {
    let duty = state.fast_cycle_lease(row.lease)?.ok_or_else(|| invalid("channel owner has no actual accepted lease"))?;
    if duty.profile.publication.is_none() || row.seat >= 4 || row.signatures.len() != 2 * 4627 {
        return Err(invalid("channel keys do not belong to the new three-purpose policy"));
    }
    let operator = role_keys(state, row.lease)?[row.seat as usize];
    let bond = state.bond(&duty.seats[row.seat as usize].1).ok_or_else(|| invalid("channel original owner bond missing"))?;
    let owner: [u8; 2592] = bond.pubkey.as_slice().try_into().map_err(|_| invalid("invalid original channel owner key"))?;
    let msg = message(row.lease, row.seat, &row.keys)?;
    for (i, (key, domain)) in [(owner, OWNER_DOMAIN), (operator, WORKER_DOMAIN)].into_iter().enumerate() {
        let sig: [u8; 4627] = row.signatures[i * 4627..(i + 1) * 4627].try_into().expect("checked two signatures");
        ml_dsa_87::portable::verify(&MLDSA87VerificationKey::new(key), &msg, domain, &MLDSA87Signature::new(sig))
            .map_err(|_| invalid("three-purpose channel owner/worker consent invalid"))?;
    }
    Ok(())
}
impl PalwChainStateV2 {
    pub fn fast_vss_v2_channel_keys(&self, lease: Hash64, seat: u8) -> io::Result<Option<ChannelKeysReceiptV2>> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, channel_key(lease, seat)))) else {
            return Ok(None);
        };
        let row: ChannelKeysReceiptV2 = borsh::from_slice(raw)?;
        if row.lease != lease || row.seat != seat {
            return Err(invalid("channel lookup changed its original owner"));
        }
        Ok(Some(row))
    }
    pub fn fast_vss_v2_channels_ready(&self, lease: Hash64) -> io::Result<bool> {
        for seat in 0..4 {
            if self.fast_vss_v2_channel_keys(lease, seat)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
pub fn verify_channels(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    payload: &[u8],
    mut unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> io::Result<VerifiedChannelKeysV2> {
    let (lease, seat, keys) = decode(payload)?;
    let parent = state.last_point().ok_or_else(|| invalid("channel opening lacks actual parent"))?;
    let duty = state.fast_cycle_lease(lease)?.ok_or_else(|| invalid("channel opening has no accepted duty"))?;
    let clock = super::super::fast_jobs::inclusion_clock(params, native, state, &duty.profile)?;
    let start = duty.lease.phases.absolute(duty.profile.cycle_start(duty.lease.first_sequence).map_err(invalid)?).map_err(invalid)?[0];
    if params.palw_fast_final600_at(point.daa_score) != Some(duty.profile)
        || duty.profile.publication.is_none()
        || duty.closed()
        || clock.0 >= start
        || point.blue_score <= parent.blue_score
        || point.daa_score < parent.daa_score
        || state.fast_vss_v2_channel_keys(lease, seat)?.is_some()
        || !state.fast_cycle_service_backed(lease, seat as usize, clock, &mut unspent)?
    {
        return Err(invalid("channel key consent is late, duplicated or lacks real reserved collateral"));
    }
    for other in 0..4 {
        if let Some(row) = state.fast_vss_v2_channel_keys(lease, other)?
            && keys.iter().any(|key| row.keys.contains(key))
        {
            return Err(invalid("two channel seats reuse a key"));
        }
    }
    let row = ChannelKeysReceiptV2 {
        lease,
        seat,
        keys,
        accepted: PhaseCutV2::at(point, clock),
        signatures: payload[MESSAGE_BYTES..].to_vec(),
    };
    authenticate(state, &row)?;
    Ok(VerifiedChannelKeysV2 { parent: parent.block, row })
}
pub(in crate::palw_state_v2) fn bind_channels(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    proof: &VerifiedChannelKeysV2,
) -> Result<(), PalwStateV2Error> {
    if builder.state.last_point().map(|p| p.block) != Some(proof.parent)
        || proof.row.accepted.block != point.block
        || proof.row.accepted.blue_score != point.blue_score
        || proof.row.accepted.daa_score != point.daa_score
        || builder.state.fast_vss_v2_channel_keys(proof.row.lease, proof.row.seat).map_err(|_| INVALID)?.is_some()
    {
        return Err(INVALID);
    }
    transition::write(builder, proof.row.lease, channel_key(proof.row.lease, proof.row.seat), Some(&proof.row))
}
pub(super) fn owns(k: &[u8]) -> bool {
    k.starts_with(CHANNEL)
}
pub(super) fn owner(k: &[u8], raw: &[u8]) -> io::Result<Hash64> {
    let row: ChannelKeysReceiptV2 = borsh::from_slice(raw)?;
    if row.seat >= 4 || k != channel_key(row.lease, row.seat) {
        return Err(invalid("invalid channel native owner"));
    }
    Ok(row.lease)
}
pub(super) fn scan<R: io::Read>(k: &[u8], r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    if k.strip_prefix(CHANNEL).is_none_or(|s| s.len() != 65) {
        return Err(invalid("invalid channel native key"));
    }
    ChannelKeysReceiptV2::scan_native_wire_v1(r)
}
pub(super) fn validate(state: &PalwChainStateV2, signatures: bool) -> io::Result<()> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    for ((t, k), raw) in route.aux.range((TABLE, CHANNEL.to_vec())..) {
        if *t != TABLE || !owns(k) {
            break;
        }
        let lease = owner(k, raw)?;
        let row: ChannelKeysReceiptV2 = borsh::from_slice(raw)?;
        let point = state.last_point().ok_or_else(|| invalid("channel row has no native point"))?;
        if row.accepted.block == Hash64::default()
            || row.accepted.blue_score > point.blue_score
            || row.accepted.daa_score > point.daa_score
        {
            return Err(invalid("channel opening point is not actual prior state"));
        }
        let duty = state.fast_cycle_lease(lease)?.ok_or_else(|| invalid("channel row lost native lease"))?;
        let start =
            duty.lease.phases.absolute(duty.profile.cycle_start(duty.lease.first_sequence).map_err(invalid)?).map_err(invalid)?[0];
        if duty.profile.publication.is_none() || row.accepted.clock_ms >= start {
            return Err(invalid("channel opening changes signed preparation cut"));
        }
        if signatures {
            authenticate(state, &row)?;
        }
    }
    Ok(())
}
pub(super) fn check_delta(delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    for e in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = e else { continue };
        if !owns(k) {
            continue;
        }
        if old.is_some() || new.is_none() {
            return Err(INVALID);
        }
        let row: ChannelKeysReceiptV2 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
        if row.accepted.block != delta.point.block
            || row.accepted.blue_score != delta.point.blue_score
            || row.accepted.daa_score != delta.point.daa_score
        {
            return Err(INVALID);
        }
    }
    Ok(())
}
crate::palw_native_resource_v1::native_struct!(ChannelKeysReceiptV2;lease,seat,keys,accepted,signatures);
crate::palw_native_resource_v1::wire::wire_struct!(ChannelKeysReceiptV2;Hash64,u8,[[u8;2592];3],PhaseCutV2,Vec<u8>);
crate::palw_native_resource_v1::native_struct!(VerifiedChannelKeysV2;parent,row);
