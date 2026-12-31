//! RFC-0006: an incident-specific T12 contract. Requires a separately
//! pinned profile that is absent from all shipped network configurations.
//! A historical ROLE failure is not authority to use another owner's Bond.
use super::{
    PalwChainStateV2,
    qf1_terminal_court::{COMMON_RECOVERY_KEY, TABLE, common_keys_row},
};
use crate::{
    Hash64,
    config::params::Params,
    palw_tb1::{
        common_keys::channel_commitment,
        common_rebootstrap::CommonRecovery,
        common_role::handover::{self, authorization},
        rebootstrap::RecoveryPurpose,
        vss_public::successor_ready::common_round_ref,
    },
};
use sha3::{Digest, Sha3_512};
use std::{collections::BTreeSet, io};

mod enrollment;
mod fence;
pub use enrollment::SnapshotCodec;
pub use enrollment::history::{review_joint_template, review_selected_start};
pub use enrollment::native::{EnrollmentFault, NativeEnrollment, native_enrollment};
pub use enrollment::{
    CheckedEnrollment, EnrollmentReview, RestoredEnrollment, ReviewContract, check_local_relay, restore_local_state, review_carrier,
};
pub(crate) use enrollment::{IncidentFrames, SavedRoute, check_pinned_rpc, decode_pinned_rpc};
pub use enrollment::{consent, payments};
pub use fence::EnrollmentFence;
pub(crate) use fence::apply_release;
mod origin;
pub(crate) use origin::VerifiedStart;
pub use origin::{HolderScope, ServiceReview};
pub(crate) use origin::{check_joint_window, selected_epoch, selected_paid_ready};
mod parts;
mod transport;
pub use parts::{Parts, PublicSeat};
pub use transport::{Cost, FeeInput, Transport};
mod proposal;
pub use proposal::{Draft, FundingReview, Review, review};
#[cfg(test)]
mod tests;

const PRIOR_PARAMS: &str = "87cba8afb61a28886787f18ab1f4a7a2e83e49ec32498a869a1587477936a2c8";
const PRIOR_SCHEDULE: &str = "0e78b8f149e85933ebde93a10b99f4443ccad9c981bd3897dff56888d576d320";
const INCIDENT: &str =
    "4c907c23183db653a3b4d539d40eb97240ff8405c34f2070f209d449bd71782eaf67530ae7f16dfaedf80b55597e6891fd8a4a041160bbf214f61a5e06f439e0";
const CONSUMED: &[u8] = b"TB1/T12/expired-keys/consumed/v1/";

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "missing or inconsistent T12 failed handover history")
}

/// A match identifies a failed contract. It is never a permit to sign.
pub struct Incident {
    id: Hash64,
    initial: CommonRecovery,
    authority: Hash64,
    generation_rule: Hash64,
    old_keys: BTreeSet<Hash64>,
    network: Hash64,
}
impl Incident {
    pub fn id(&self) -> Hash64 {
        self.id
    }
    pub fn original_owners(&self) -> &[crate::palw_tb1::common_role::CommonRoleSeat; 4] {
        &self.initial.seats
    }
    fn consumption_key(&self) -> Vec<u8> {
        [CONSUMED, self.authority.as_byte_slice()].concat()
    }
}

fn profile(params: &Params) -> bool {
    if let Some(fence) = &params.palw_t12_enrollment {
        let mut prior = params.clone();
        prior.palw_t12_enrollment = None;
        return fence.valid_prior(&prior);
    }
    params.is_palw_testnet12_genesis()
        && params.consensus_params_id().to_string() == PRIOR_PARAMS
        && params.consensus_schedule_id().to_string() == PRIOR_SCHEDULE
}

/// Inspect only pinned T12 profiles and its selected state. History
/// unavailability, malformed data, and a different branch must not grant rights.
pub fn selected(params: &Params, state: &PalwChainStateV2) -> io::Result<Option<Incident>> {
    if !profile(params) {
        return Ok(None);
    }
    inspect(state, params.genesis.hash)
}

fn inspect(state: &PalwChainStateV2, genesis: Hash64) -> io::Result<Option<Incident>> {
    let found = incident_at(state, genesis, false)?;
    let Some(incident) = found else { return Ok(None) };
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    if route.aux.contains_key(&(TABLE, incident.consumption_key())) {
        return Ok(None);
    }
    Ok(Some(incident))
}

// Historical custody can be read after a later handover. Only the live
// admission path above decides whether the original authority is unused.
fn incident_at(state: &PalwChainStateV2, genesis: Hash64, historical: bool) -> io::Result<Option<Incident>> {
    let point = state.last_point().ok_or_else(invalid)?;
    if point.daa_score < 36536 || (!historical && state.tb1_current_common_handover()?.is_some()) {
        return Ok(None);
    }
    let Some(receipt) = state.tb1_common_initial_recovery()? else { return Ok(None) };
    let initial = receipt.terms;
    let id = initial.assignment();
    let role = common_round_ref(id, RecoveryPurpose::Role);
    if initial.genesis != genesis
        || initial.generation != 1
        || initial.plan.rounds[2].deadline_exclusive_daa != 36536
        || state.tb1_common_joint_ready(id)?.is_some()
    {
        return Ok(None);
    }
    let authority = state.tb1_cohort_authority(id)?.ok_or_else(invalid)?;
    if state.tb1_cohort_successor(authority)?.is_some() {
        return Ok(None);
    }
    let Some(result) = state.tb1_common_role_assignment(role)? else { return Ok(None) };
    let frozen = state.tb1_common_role_freeze(role)?.ok_or_else(invalid)?;
    let next = result.freeze;
    if result.round != role || frozen.round != role || frozen.id() != next {
        return Err(invalid());
    }
    if state.tb1_cohort_authority(next)?.is_some()
        || state.tb1_cohort_certificate(next)?.is_some()
        || state.tb1_common_joint_ready(next)?.is_some()
    {
        return Ok(None);
    }
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    let mut keys = vec![
        COMMON_RECOVERY_KEY.to_vec(),
        handover::CURRENT.to_vec(),
        [b"TB1CRF01".as_slice(), role.as_byte_slice()].concat(),
        [b"TB1CRA01".as_slice(), role.as_byte_slice()].concat(),
        [b"TB1/common-joint-ready/v2/".as_slice(), id.as_byte_slice()].concat(),
        [authorization::SUCCESSOR.as_slice(), authority.as_byte_slice()].concat(),
    ];
    let mut old_keys = BTreeSet::new();
    let mut network = None;
    for assignment in [id, next] {
        keys.push([authorization::AUTHORITY.as_slice(), assignment.as_byte_slice()].concat());
        keys.push([b"TB1/common-service/v1/".as_slice(), assignment.as_byte_slice()].concat());
        for i in 0..4 {
            keys.push(common_keys_row(assignment, i));
            let row = state.tb1_common_duty_keys(assignment, i)?;
            if row.is_some() != (assignment == id || i == 2) {
                return Ok(None);
            }
            if let Some(row) = row {
                if network.replace(row.network).is_some_and(|n| n != row.network) {
                    return Err(invalid());
                }
                old_keys.insert(channel_commitment(&row.signing_key));
                old_keys.extend(row.channels);
            }
        }
    }
    // Borsh byte-vector key and Option<byte-vector> value, ordered by raw
    // table key. Absence differs from an empty row. Check against observations
    // from all four nodes, never an RPC-supplied assertion of eligibility.
    keys.sort_unstable();
    let mut hash = Sha3_512::new().chain_update(b"MISAKA/T12/expired-keys/incident/v1");
    for key in keys {
        // CURRENT was absent at the incident. A later selection can only
        // affect historical reads, never a new admission.
        let raw = if historical && key.as_slice() == handover::CURRENT { None } else { route.aux.get(&(TABLE, key.clone())) };
        hash.update(borsh::to_vec(&(key, raw.map(|v| v.as_slice())))?);
    }
    let id = Hash64::from_bytes(hash.finalize().into());
    if id.to_string() != INCIDENT {
        return Ok(None);
    }
    let incident = Incident {
        id,
        initial,
        authority,
        generation_rule: frozen.terms.next_schedule,
        old_keys,
        network: network.ok_or_else(invalid)?,
    };
    Ok(Some(incident))
}
