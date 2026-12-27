//! Producer-only atomic selection for a paid common EXEC close and its disclosures.
//! Native validation and the canonical branch-owned EXEC verifier still decide
//! whether a shortlisted group is eligible; tags alone never authorize a row.
use super::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier};
use crate::{
    Hash64,
    config::params::Params,
    hashing::tx::hash,
    mass::MassCalculator,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        exec_registration::ExecRegistrationProfile,
        moe2_exec_close::BALLOT_PROGRAM_TAG,
        panel_payee, panel_policy,
        panel_reply_carrier::actor_id,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionId, TransactionOutpoint, UtxoEntry},
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use std::collections::{BTreeSet, HashSet};

// Local producer work bounds, never block-admission or consensus limits.
// The shared work budget charges both payee authentication and full close checks.
pub const MAX_ROWS_PER_ROLE: usize = 8;
const MAX_VERIFICATION_WORK: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecTemplateRole { Close, Program, Payee }

pub fn exec_template_role(tx: &Transaction) -> Option<ExecTemplateRole> {
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE { return None; }
    match tx.payload.get(..8)? {
        tag if tag == EXEC_CLOSE_CARRIER_TAG => Some(ExecTemplateRole::Close),
        tag if tag == BALLOT_PROGRAM_TAG => Some(ExecTemplateRole::Program),
        tag if tag == panel_payee::TAG => Some(ExecTemplateRole::Payee),
        _ => None,
    }
}

/// The exact signed native transactions selected for one complete close.
pub struct PaidExecTemplatePacket {
    member_ids: Vec<TransactionId>,
    members: Vec<Hash64>,
    protected_inputs: HashSet<TransactionOutpoint>,
}

impl PaidExecTemplatePacket {
    fn from_members(rows: &[&Transaction], mut protected_inputs: HashSet<TransactionOutpoint>) -> Self {
        protected_inputs.extend(rows.iter().flat_map(|tx| tx.inputs.iter().map(|input| input.previous_outpoint)));
        Self {
            member_ids: rows.iter().map(|tx| tx.id()).collect(),
            members: rows.iter().map(|tx| hash(tx)).collect(),
            protected_inputs,
        }
    }

    pub fn member_ids(&self) -> &[TransactionId] { &self.member_ids }

    pub fn contains(&self, tx: &Transaction) -> bool {
        self.member_ids.iter().position(|&id| id == tx.id())
            .is_some_and(|index| hash(tx) == self.members[index])
    }

    /// The secondary selector is unfiltered. Other offers can still be
    /// deferred by permits(), but every selected id must have one witness.
    pub fn all_members_present(&self, txs: &[&Transaction]) -> bool {
        let mut seen = HashSet::new();
        for &tx in txs {
            if self.member_ids.contains(&tx.id()) && (!seen.insert(tx.id()) || !self.contains(tx)) {
                return false;
            }
        }
        seen.len() == self.members.len()
    }

    pub fn complete(&self, txs: &[Transaction]) -> bool {
        let mut seen = HashSet::new();
        for tx in txs {
            if !Self::permits(Some(self), tx) { return false; }
            if exec_template_role(tx).is_some() && !seen.insert(tx.id()) { return false; }
        }
        seen.len() == self.members.len()
    }

    /// A later ordinary producer filter can defer the whole group without
    /// reporting a valid pending transaction as invalid or misaligning its fee.
    pub fn remove_if_incomplete(&self, txs: &mut Vec<Transaction>, fees: &mut Vec<u64>) {
        if self.complete(txs) { return; }
        assert_eq!(txs.len(), fees.len(), "template fee follows selected transaction");
        let mut index = 0;
        let mut retained = 0;
        txs.retain(|tx| {
            // A displaced member may have the same id and a different
            // signature. Do not leave an orphan auxiliary or a conflicting
            // protected spend in this primary slot after the last refill.
            let keep = exec_template_role(tx).is_none() && Self::permits(Some(self), tx);
            if keep { fees[retained] = fees[index]; retained += 1; }
            index += 1;
            keep
        });
        fees.truncate(retained);
    }

    /// Applied only for the current paid common path. Legacy non-paid closes
    /// retain the existing template path at the call site's activation gate.
    pub fn permits(selection: Option<&Self>, tx: &Transaction) -> bool {
        if exec_template_role(tx).is_some() { return selection.is_some_and(|packet| packet.contains(tx)); }
        selection.is_none_or(|packet| !tx.inputs.iter().any(|input| packet.protected_inputs.contains(&input.previous_outpoint)))
    }
}

/// Preserve an existing non-paid template path only after decoding its full
/// carrier. Missing common history or malformed paid bytes cannot obtain the
/// legacy exception and leave an incomplete funded group in the template.
pub fn has_legacy_nonpaid_exec(tx: &Transaction, params: &Params) -> bool {
    if exec_template_role(tx) != Some(ExecTemplateRole::Close) { return false; }
    let Ok(close) = ExecCloseCarrier::decode(&tx.payload, usize::from(u16::MAX), params.max_block_mass as usize) else { return false };
    !close.records.is_empty()
        && close.records.iter().all(|record| close.proposed_registration(record.slot).is_ok_and(|(_, row)| {
            row.quote.is_none()
                && !matches!(row.profile, ExecRegistrationProfile::RegisteredPaidHex64 { .. } | ExecRegistrationProfile::PrivatePaidQf1 { .. })
        }))
}

// Mirror the paid window checks in moe2_exec_close before charging
// signature work. One stale slot defers its entire close, not another Job.
fn paid_window_fits(
    daa: u64, panel_release: u64, registration: std::ops::Range<u64>,
    quote: std::ops::RangeInclusive<u64>, last_final: Option<u64>,
) -> bool {
    registration.contains(&daa) && panel_release < registration.end
        && quote.contains(&daa) && *quote.end() >= registration.end
        && last_final.is_none_or(|last| daa <= last && panel_release <= last)
}

fn payee_options<'a>(
    rows: &[&'a Transaction], state: &PalwChainStateV2, actors: &[Hash64],
    chain: &[u8; 64], freeze: &[u8; 64], daa: u64, work: &mut usize,
) -> Option<Vec<Vec<(&'a Transaction, TransactionOutpoint)>>> {
    let mut choices = vec![Vec::new(); actors.len()];
    for &tx in rows {
        let Some(bytes) = tx.payload.strip_prefix(panel_payee::TAG) else { continue };
        let Some((public, _)) = bytes.split_first_chunk() else { continue };
        let actor = actor_id(&MLDSA87VerificationKey::new(*public));
        let Some(index) = actors.iter().position(|expected| *expected == actor) else { continue };
        *work = work.checked_sub(2)?;
        let Ok(verified) = panel_payee::verify_payloads(state, chain, freeze, daa, [tx.payload.as_slice()]) else { continue };
        let [(verified_actor, bond, _)] = verified.as_slice() else { continue };
        if *verified_actor == actor { choices[index].push((tx, bond.0)); }
    }
    choices.iter().all(|options| !options.is_empty()).then_some(choices)
}

/// Receipt readers must not look up old fee inputs in the current UTXO set:
/// a successful carrier has already spent them. Share only the structural checks.
pub(super) fn distinct_paid_inputs(rows: &[&Transaction], protected: &HashSet<TransactionOutpoint>) -> bool {
    let mut inputs = HashSet::new();
    let ids: HashSet<_> = rows.iter().map(|tx| tx.id()).collect();
    ids.len() == rows.len() && rows.iter().all(|tx| {
        tx.id_is_current() && !tx.inputs.is_empty() && tx.inputs.iter().all(|input| {
            !protected.contains(&input.previous_outpoint)
                && !ids.contains(&input.previous_outpoint.transaction_id)
                && inputs.insert(input.previous_outpoint)
        })
    })
}

/// Re-check native availability at the pinned view and bound each independent
/// Mass axis. Ordinary transaction validation, including native signatures and
/// the committed storage Mass, is performed by the template caller first.
fn native_group_fits(
    rows: &[&Transaction], params: &Params, protected_inputs: &HashSet<TransactionOutpoint>,
    lookup_utxo: &mut impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> bool {
    let calculator = MassCalculator::new_with_consensus_params(params);
    if !distinct_paid_inputs(rows, protected_inputs) { return false; }
    let mut totals = [0u64; 3];
    for &tx in rows {
        if tx.inputs.iter().any(|input| lookup_utxo(&input.previous_outpoint).is_none()) { return false; }
        let masses = calculator.calc_non_contextual_masses(tx);
        for (total, mass) in totals.iter_mut().zip([masses.compute_mass, masses.transient_mass, tx.mass()]) {
            let Some(sum) = total.checked_add(mass) else { return false };
            if sum > params.max_block_mass { return false; }
            *total = sum;
        }
    }
    true
}

fn next_choices(indices: &mut [usize], choices: &[Vec<&Transaction>]) -> bool {
    for (index, options) in indices.iter_mut().zip(choices).rev() {
        *index += 1;
        if *index < options.len() { return true; }
        *index = 0;
    }
    false
}

/// Choose the first complete paid common EXEC from an ordinary validated draw
/// or the pool's bounded ready index. All expensive work shares one local
/// budget; missing, stale and oversubscribed rows stay pending in the pool.
///
/// `verify_complete` must invoke the existing selected-branch full EXEC
/// verifier, including its canonical registered-program validator. It must not
/// infer acceptance from the presence of the close or from a coinbase marker.
#[allow(clippy::too_many_arguments)]
pub fn select_paid_exec_packet<'a>(
    transactions: impl IntoIterator<Item = &'a Transaction>,
    params: &Params, state: &PalwChainStateV2, parent: Hash64, blue: u64, daa: u64,
    mut lookup_utxo: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    mut verify_complete: impl FnMut(&[&Transaction]) -> bool,
) -> Option<PaidExecTemplatePacket> {
    let mut roles: [Vec<&Transaction>; 3] = std::array::from_fn(|_| Vec::new());
    for tx in transactions {
        if let Some(role) = exec_template_role(tx) {
            let rows = &mut roles[role as usize];
            if rows.len() == MAX_ROWS_PER_ROLE { return None; }
            rows.push(tx);
        }
    }
    let [closes, programs, payees] = roles;
    let policy = panel_policy::public_panel_policy(params, daa).ok()?;
    let actors: Vec<_> = policy.candidates.iter().map(|(actor, _)| *actor).collect();
    let mut work = MAX_VERIFICATION_WORK;
    for close_tx in closes {
        // This local cap is the selected policy's maximum number of paid
        // Originals; it does not replace the canonical admission limits.
        let Ok(close) = ExecCloseCarrier::decode(&close_tx.payload, usize::from(policy.max_originals), params.max_block_mass as usize) else { continue };
        let r = &close.closure.round;
        if close.records.is_empty() || blue < r.close_blue_score || daa >= r.release_from_daa
            || r.release_from_daa >= r.deadline_exclusive_daa { continue; }
        let Ok(Some(epoch)) = state.tb1_common_prepared_epoch(close.preparation) else { continue };
        // A floor only admits a candidate for full selected-parent replay.
        if !epoch.has_selected_joint() && !r.accepts_exec_close_at(blue, daa) { continue; }
        let Some(rounds) = state.tb1_prepared_mining_pair(close.preparation, parent).ok().flatten() else { continue };
        if close.qualified_rounds.as_bytes() != rounds.commitment() || close.closure.round.id() != rounds.exec().id() { continue; }
        let mut registrations = BTreeSet::new();
        let mut descriptors = BTreeSet::new();
        let mut protected_inputs = HashSet::new();
        let mut paid = true;
        for record in &close.records {
            let Ok((_, row)) = close.proposed_registration(record.slot) else { paid = false; break };
            let descriptor = match row.profile {
                ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. }
                | ExecRegistrationProfile::PrivatePaidQf1 { descriptor, .. } => descriptor,
                _ => { paid = false; break },
            };
            let Some(quote) = row.quote else { paid = false; break };
            if !registrations.insert(row.key) || !paid_window_fits(
                daa, rounds.panel().release_from_daa, row.open_daa..row.deadline_exclusive_daa,
                quote.valid_from..=quote.deadline, row.post_final.map(|terms| terms.last_final_daa),
            ) {
                paid = false;
                break;
            }
            descriptors.insert(descriptor);
            protected_inputs.insert(quote.funding_bond.0);
        }
        if !paid || descriptors.is_empty() || descriptors.len() > MAX_ROWS_PER_ROLE { continue; }
        let mut choices: Vec<Vec<&Transaction>> = descriptors.iter().map(|descriptor| {
            programs.iter().copied().filter(|tx| {
                tx.payload.strip_prefix(BALLOT_PROGRAM_TAG)
                    .and_then(|bytes| bytes.get(..64)) == Some(descriptor.as_byte_slice())
            }).collect()
        }).collect();
        if choices.iter().any(Vec::is_empty) { continue; }
        let freeze = close.closure.commitment(parent);
        let Some(payee_choices) = payee_options(&payees, state, &actors, &close.closure.round.chain_id, &freeze, daa, &mut work) else { continue };
        // Keep the authenticated bond with each row so shared bonds cannot
        // be counted twice and no fee input can consume a promised payee bond.
        let payee_bonds: Vec<_> = payee_choices.iter().flatten().map(|(tx, bond)| (tx.id(), *bond)).collect();
        choices.extend(payee_choices.iter().map(|rows| rows.iter().map(|(tx, _)| *tx).collect()));
        let mut indices = vec![0; choices.len()];
        loop {
            let mut rows = vec![close_tx];
            rows.extend(indices.iter().zip(&choices).map(|(index, options)| options[*index]));
            let mut protected = protected_inputs.clone();
            let mut selected_bonds = HashSet::new();
            let distinct_payees = rows.iter().filter(|tx| exec_template_role(tx) == Some(ExecTemplateRole::Payee)).all(|tx| {
                let Some((_, bond)) = payee_bonds.iter().find(|(id, _)| *id == tx.id()) else { return false };
                protected.insert(*bond);
                selected_bonds.insert(*bond)
            });
            if distinct_payees && native_group_fits(&rows, params, &protected, &mut lookup_utxo) {
                // Owner and funder signatures are rechecked by the canonical
                // close verifier; model openings are checked at both cuts.
                let cost = close.records.len().checked_mul(2)?.checked_add(descriptors.len().checked_mul(2)?)?;
                work = work.checked_sub(cost)?;
                if verify_complete(&rows) { return Some(PaidExecTemplatePacket::from_members(&rows, protected)); }
            }
            if !next_choices(&mut indices, &choices) { break; }
        }
    }
    None
}

#[cfg(test)]
mod tests;
