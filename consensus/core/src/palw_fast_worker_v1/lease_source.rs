//! One parent-bound source for unsigned lease previews and ordinary holder consent.
//! No role assignment, clock or retention horizon comes from an operator estimate.
use super::*;
use crate::palw_fast_final600::cycle::CycleLeaseV1;

mod start;
pub use start::certified_start_floor;
use crate::palw_state_v2::PalwChainStateV2;
use crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch;
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct CycleLeaseSourceFactsV1 {
    pub source_anchor: Hash64,
    pub source_daa_score: u64,
    pub source_cycle_sequence: u64,
    pub role_assignment: Hash64,
    pub role_epoch: u64,
    pub operational_keys: [Hash64; 4],
    pub original_service_until_exclusive_daa: u64,
    pub original_evidence_until_exclusive_daa: u64,
}

pub struct NativeLeaseSource {
    pub epoch: CommonVssEpoch,
    pub owners: [[u8; 2592]; 4],
    pub profile: FastFinalProfileV1,
    pub clock: ConsensusTimeMs,
    pub facts: CycleLeaseSourceFactsV1,
}

pub fn read(native: &dyn ConsensusApi, params: &Params, state: &PalwChainStateV2, anchor: Hash64) -> io::Result<NativeLeaseSource> {
    let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
    if point.block != anchor {
        return Err(invalid("lease source state identity differs"));
    }
    let epoch = CommonVssEpoch::from_state(state)?.ok_or_else(|| invalid("lease source has no certified role"))?;
    if epoch.direct_initial() {
        let selected = crate::palw_tb1::publication::initial::source_block(state, params, &epoch)?;
        if selected != anchor {
            return Err(invalid("read the direct lease source at the selected start child"));
        }
    }
    if epoch.authority_id.is_none() {
        return Err(invalid("lease source requires native key certification"));
    }
    let duty = state
        .tb1_common_service_duty(epoch.assignment)
        .map_err(io::Error::other)?
        .ok_or_else(|| invalid("lease source has no funded native role duty"))?;
    let mut owners = [[0u8; 2592]; 4];
    for (i, owner) in owners.iter_mut().enumerate() {
        let binding =
            state.tb1_common_duty_keys(epoch.assignment, i as u8)?.ok_or_else(|| invalid("lease owner key binding missing"))?;
        let (operator, bond) = duty.seats[i];
        let backing = state.bond(&bond).ok_or_else(|| invalid("lease native owner Bond missing"))?;
        if binding.operator != operator
            || binding.bond != bond
            || binding.signing_key != epoch.keys[i]
            || backing.operator_id != operator
        {
            return Err(invalid("lease source owner or role binding differs"));
        }
        *owner = backing.pubkey.as_slice().try_into().map_err(|_| invalid("lease Bond owner is not ML-DSA-87"))?;
    }
    let profile = params.palw_fast_final600_at(point.daa_score).ok_or_else(|| invalid("lease source lacks active profile"))?;
    let clock = inclusion_clock(params, native, state, &profile)?;
    let facts = CycleLeaseSourceFactsV1 {
        source_anchor: anchor,
        source_daa_score: point.daa_score,
        source_cycle_sequence: profile.cycle_at(clock).ok_or_else(|| invalid("lease source precedes consensus clock"))?,
        role_assignment: epoch.assignment,
        role_epoch: epoch.epoch_number,
        operational_keys: epoch.keys.map(|key| crate::palw_fast_final600::permit::owner_key_commitment(&key)),
        original_service_until_exclusive_daa: duty.service_until_exclusive,
        original_evidence_until_exclusive_daa: duty.evidence_until_exclusive,
    };
    Ok(NativeLeaseSource { epoch, owners, profile, clock, facts })
}

/// V4 never presents the pending roster as an activated CommonVssEpoch.
pub struct CertifiedLeaseSource {
    /// Always derived from the certificate state, never the moving tip.
    pub start_floor: u64,
    pub certificate_leases: Vec<CycleLeaseV1>,
    pub assignment: Hash64,
    pub authority: Hash64,
    pub keys: [[u8; 2592]; 4],
    pub owners: [[u8; 2592]; 4],
    pub profile: FastFinalProfileV1,
    pub clock: ConsensusTimeMs,
    pub facts: CycleLeaseSourceFactsV1,
}

pub fn read_certified(
    native: &dyn ConsensusApi, params: &Params, state: &PalwChainStateV2, anchor: Hash64,
) -> io::Result<CertifiedLeaseSource> {
    use crate::palw_fast_final600::cycle::certified;
    use crate::palw_state_v2::PalwBondStatusV2;
    let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
    let role = certified::at_certificate(params, state, anchor)?;
    let assignment = role.assignment;
    let duty = state.tb1_common_service_duty(assignment).map_err(io::Error::other)?
        .ok_or_else(|| invalid("certified successor lacks its original service duty"))?;
    let mut keys = [[0u8; 2592]; 4];
    let mut owners = [[0u8; 2592]; 4];
    for (i, owner) in owners.iter_mut().enumerate() {
        let row = state.tb1_common_duty_keys(assignment, i as u8)?
            .ok_or_else(|| invalid("missing certified successor key"))?;
        let (operator, bond) = duty.seats[i];
        let backing = state.bond(&bond).ok_or_else(|| invalid("missing certified successor Bond"))?;
        if (row.assignment, row.seat, row.operator, row.bond) != (assignment, i as u8, operator, bond)
            || backing.operator_id != operator || !matches!(backing.status, PalwBondStatusV2::Active)
            || point.daa_score >= duty.service_until_exclusive {
            return Err(invalid("certified successor duty or backing differs"));
        }
        keys[i] = row.signing_key;
        *owner = backing.pubkey.as_slice().try_into().map_err(|_| invalid("invalid certified owner key"))?;
    }
    let profile = params.palw_fast_final600_at(point.daa_score).ok_or_else(|| invalid("inactive certified cycle profile"))?;
    let clock = inclusion_clock(params, native, state, &profile)?;
    let facts = CycleLeaseSourceFactsV1 {
        source_anchor: anchor, source_daa_score: point.daa_score,
        source_cycle_sequence: profile.cycle_at(clock).ok_or_else(|| invalid("certification precedes the cycle origin"))?,
        role_assignment: assignment, role_epoch: role.generation,
        operational_keys: keys.map(|k| crate::palw_fast_final600::permit::owner_key_commitment(&k)),
        original_service_until_exclusive_daa: duty.service_until_exclusive,
        original_evidence_until_exclusive_daa: duty.evidence_until_exclusive,
    };
    let certificate_leases: Vec<_> = state.fast_cycle_leases()?.into_iter().map(|row| row.lease).collect();
    if certificate_leases.iter().any(|lease| lease.network != profile.network || lease.profile != profile.id()) {
        return Err(invalid("certified source includes a different cycle profile"));
    }
    let start_floor = certified_start_floor(&facts, &certificate_leases)?;
    Ok(CertifiedLeaseSource {
        start_floor, certificate_leases, assignment, authority: role.authority, keys, owners, profile, clock, facts,
    })
}

#[test]
fn preview_keeps_original_source_field_order_and_identity() {
    let h = Hash64::from_u64_word;
    let keys = [h(11), h(12), h(13), h(14)];
    let facts = CycleLeaseSourceFactsV1 {
        source_anchor: h(1),
        source_daa_score: 2,
        source_cycle_sequence: 3,
        role_assignment: h(4),
        role_epoch: 5,
        operational_keys: keys,
        original_service_until_exclusive_daa: 6,
        original_evidence_until_exclusive_daa: 7,
    };
    let original = borsh::to_vec(&(h(1), 2u64, 3u64, h(4), 5u64, keys, 6u64, 7u64)).unwrap();
    assert_eq!(borsh::to_vec(&facts).unwrap(), original);
    let mut json = serde_json::to_value(&facts).unwrap();
    assert_eq!(json["source_cycle_sequence"], 3);
    assert_eq!(json["operational_keys"][2], h(13).to_string());
    json["unauthorized"] = true.into();
    assert!(serde_json::from_value::<CycleLeaseSourceFactsV1>(json).is_err());
}
