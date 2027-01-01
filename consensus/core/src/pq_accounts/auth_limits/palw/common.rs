//! Common ROLE lifecycle carriers. Count authorizations, not distinct
//! identities. All Borsh reads here have fixed extents and no collections.
//! Profile, window, authority, and custody checks stay at the native cut.
use super::{SIG, Usage, count, invalid, seats, take};
use crate::palw_state_v2::exec_carrier::control as schedule_control;
use crate::palw_tb1::{
    bootstrap::Tb1BootstrapPlan,
    common_keys::{self as keys, CommonDutyKeyBinding},
    common_rebootstrap as recovery,
    common_role::{
        handover::{self, ScheduleOpening, authorization},
        intent,
    },
    panel_policy::{self as panel, Tb1PanelPolicy},
    publication,
    release_batch_carrier::{self as release, common_conflict},
    short_freeze,
};
use crate::{Hash64, palw_state_v2::PalwChainStateV2};
use std::io;

const VOTE: usize = 1 + SIG;

pub(super) fn quorum(rows: &[u8], n: usize) -> io::Result<Usage> {
    if !(3..=4).contains(&n) || rows.len() != n * VOTE {
        return Err(invalid());
    }
    let mut last = None;
    for row in rows.chunks_exact(VOTE) {
        if row[0] >= 4 || last.is_some_and(|previous| row[0] <= previous) {
            return Err(invalid());
        }
        last = Some(row[0]);
    }
    seats(n)
}

pub(super) fn price(payload: &[u8]) -> io::Result<Option<Usage>> {
    let Some((tag, mut body)) = payload.split_first_chunk::<8>() else { return Ok(None) };
    let cost = match tag {
        schedule_control::RESERVE | schedule_control::RESERVE_V2 | schedule_control::RELEASE | schedule_control::CANCEL => {
            schedule_control::check_authorization_shape(payload)?;
            Usage::default()
        }
        crate::palw_tb1::direct::REGISTER | crate::palw_tb1::direct::START => {
            use crate::palw_tb1::direct;
            if !direct::framed(payload) {return Err(invalid());}
            if tag==direct::REGISTER {
                borsh::from_slice::<intent::succession::Application>(&payload[8..intent::succession::WITHDRAW_LEN-SIG])
                    .map_err(|_| invalid())?;
                seats(7)?
            } else { Usage::default() }
        }
        intent::JOIN | intent::WITHDRAW => {
            if !intent::framed(payload) {
                return Err(invalid());
            }
            borsh::from_slice::<intent::Statement>(&payload[8..intent::WITHDRAW_LEN - SIG]).map_err(|_| invalid())?;
            // Withdrawal only checks the owner. Joining adds the operator
            // and the operational plus three purpose keys.
            seats(if tag == intent::JOIN { 2 + intent::PURPOSES.len() } else { 1 })?
        }
        keys::TAG | keys::SPLIT_TAG | keys::EVENT_TAG | keys::SCHEDULE_TAG => {
            let schedule = tag == keys::SCHEDULE_TAG;
            let expected = if schedule { keys::SCHEDULE_PAYLOAD_LEN } else { keys::PAYLOAD_LEN };
            if payload.len() != expected {
                return Err(invalid());
            }
            let binding: CommonDutyKeyBinding = borsh::from_slice(take(&mut body, keys::BODY_LEN)?).map_err(|_| invalid())?;
            if binding.seat >= 4 || CommonDutyKeyBinding::schedule_proposal(payload).map_err(|_| invalid())?.is_some() != schedule {
                return Err(invalid());
            }
            // Bond owner and operational possession, then one per channel.
            seats(2 + keys::CHANNEL_DOMAINS.len())?
        }
        recovery::TAG | recovery::KEY_BOUND_TAG => {
            borsh::from_slice::<recovery::CommonRecovery>(take(&mut body, recovery::BODY_LEN)?).map_err(|_| invalid())?;
            if tag == recovery::KEY_BOUND_TAG {
                take(&mut body, recovery::KEY_BOUND_BODY_LEN - recovery::BODY_LEN)?;
            }
            // Same fixed four-holder manifest as read_signed / read_key_bound.
            borsh::from_slice::<Tb1BootstrapPlan>(take(&mut body, 10_520)?).map_err(|_| invalid())?;
            let n = take(&mut body, 1)?[0];
            quorum(body, usize::from(n))?
        }
        b"TB1SPL01" => {
            // Four separate seat attestations and four channel proofs of
            // possession. The native decoder accepts only the fixed body.
            crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePlanBody::decode_funded(payload)
                .map_err(|_| invalid())?;
            seats(8)?
        }
        crate::palw_unified_carrier_and_eligibility_v1::schedule::SCHEDULE_FREEZE_TAG => {
            take(&mut body, 64)?;
            quorum(body, 3)?
        }
        short_freeze::TAG => {
            if payload.len() != short_freeze::CERTIFICATE_BYTES || body[3 * 64] >= 3 {
                return Err(invalid());
            }
            quorum(&payload[short_freeze::CERTIFICATE_BYTES - 3 * VOTE..], 3)?
        }
        authorization::TAG => {
            let opening = take(&mut body, authorization::OPENING_BYTES)?;
            borsh::from_slice::<ScheduleOpening>(opening).map_err(|_| invalid())?;
            quorum(body, 3)?
        }
        publication::EXEC_CERTIFICATE_TAG | publication::PANEL_CERTIFICATE_TAG => {
            // The trigger itself is two hashes. On the accepting branch
            // reserve_published_releases_v1 also charges the signed batch.
            if body.len() != 128 {
                return Err(invalid());
            }
            Usage::default()
        }
        panel::PANEL_CLOSE_TAG => {
            use borsh::BorshDeserialize;
            let mut fields = body.get(64..).ok_or_else(invalid)?;
            let policy = Tb1PanelPolicy::deserialize(&mut fields)?;
            // Reuse the fixed policy and exact assignment parser. This is
            // not a policy pin. Native admission still requires the accepted
            // EXEC's policy, provider and Original intake at the same parent.
            let (_, _, rows) = panel::decode_panel_payload(body, policy.id())?;
            let n = rows.len() / (64 + SIG);
            if n == 0 { Usage::default() } else { seats(n)? }
        }
        common_conflict::TAG => {
            conflict_round(payload)?;
            seats(2)?
        }
        handover::TAG => {
            // Handover::open is exactly the source round and opening.
            // restart::ledger::admission reads the approved record without
            // verifying its votes again. Snapshot import checks separately.
            take(&mut body, 64)?;
            borsh::from_slice::<ScheduleOpening>(body).map_err(|_| invalid())?;
            Usage::default()
        }
        _ => return Ok(None),
    };
    Ok(Some(cost))
}

// Both contradictory releases must be from the same holder, on the
// same round, qualification and freeze. Do not allocate either share set.
fn conflict_round(payload: &[u8]) -> io::Result<Hash64> {
    let batch =
        payload.strip_prefix(common_conflict::TAG).filter(|_| payload.len() <= common_conflict::MAX_PAYLOAD).ok_or_else(invalid)?;
    let rows = batch.strip_prefix(release::COMMON_BATCH_TAG).or_else(|| batch.strip_prefix(b"TB1REL01")).ok_or_else(invalid)?;
    if !rows.starts_with(&2u32.to_be_bytes()) {
        return Err(invalid());
    }
    super::releases(rows, true)?;
    let mut bytes = &rows[4..];
    let n = count(&mut bytes, u32::from_be_bytes)?;
    let left = take(&mut bytes, n)?;
    take(&mut bytes, SIG)?;
    let m = count(&mut bytes, u32::from_be_bytes)?;
    let right = take(&mut bytes, m)?;
    const FIXED: usize = 4 + 3 * 64 + 4 + 4;
    if left >= right
        || left[..FIXED] != right[..FIXED]
        || left[FIXED..].chunks_exact(70).zip(right[FIXED..].chunks_exact(70)).any(|(a, b)| a[..4] != b[..4])
    {
        return Err(invalid());
    }
    Ok(Hash64::from_bytes(left[4..68].try_into().map_err(|_| invalid())?))
}

impl PalwChainStateV2 {
    /// A SCHEDULE conflict without a retained cut uses the historical
    /// prepare_on_branch verifier. Its VSS/Ready signatures are not covered
    /// by the two static releases. Keep that legacy fallback outside V1.
    /// Missing/corrupt state is distinct from an absent selected cut.
    pub fn schedule_conflict_has_auth_cut_v1(&self, payload: &[u8]) -> io::Result<bool> {
        if !common_conflict::is_schedule_evidence(payload) {
            return Ok(true);
        }
        Ok(self.schedule_cut(conflict_round(payload)?)?.is_some())
    }
}

impl crate::pq_accounts::auth_limits::Block {
    /// Disposable pre-signing quote. Shape and the selected qualification
    /// must pass before a single fee input or either release can be charged.
    /// The caller still checks both signatures, duty and evidence clocks.
    pub fn preview_conflict_fee_v1(&mut self, state: &PalwChainStateV2, payload: &[u8]) -> io::Result<bool> {
        use crate::pq_accounts::auth_limits::{Declaration, Scheme};
        if !payload.starts_with(common_conflict::TAG) {
            return Ok(false);
        }
        let Ok(Some(releases)) = price(payload) else { return Ok(false) };
        if !state.schedule_conflict_has_auth_cut_v1(payload)? {
            return Ok(false);
        }
        let paid = releases.add_checked(Scheme::MlDsa87.cost())?;
        self.reserve(paid, Declaration::default())?.finish()?;
        Ok(true)
    }

    /// For an authenticated selected release block. The certificate reopens
    /// every row in this batch, including retransmissions, but neither the
    /// publishing transaction's fee inputs nor the original holder consents.
    pub fn reserve_published_releases_v1(
        &mut self,
        trigger: &crate::tx::Transaction,
        batch: &[crate::tx::Transaction],
        common: bool,
    ) -> io::Result<()> {
        use crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;
        if trigger.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || !matches!(
                trigger.payload.first_chunk::<8>(),
                Some(publication::EXEC_CERTIFICATE_TAG | publication::PANEL_CERTIFICATE_TAG)
            )
        {
            return Err(invalid());
        }
        let tag = if common { release::COMMON_BATCH_TAG } else { b"TB1REL01" };
        let mut records =
            batch.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).filter_map(|tx| tx.payload.strip_prefix(tag));
        let rows = records.next().ok_or_else(invalid)?;
        if records.next().is_some() {
            return Err(invalid());
        }
        let n = super::releases(rows, common)?.checks;
        self.reserve_ml_recheck(trigger, n)
    }
}

#[cfg(test)]
mod tests;
