//! Shared candidate construction and revalidation for the TB1 control lane.
//! A signed proposal is not a selected occurrence. Only the ordinary GC2
//! materialized fold and the subsequent accepting child bind an occurrence.
use super::{
    carriage::{self, Authority, Original, Proof, Rules, SelectedParent, Statement, Verified},
    carriage_genesis, carriage_payload as payload,
    direct::Config,
};
use crate::{
    Hash64,
    config::params::Params,
    header::Header,
    palw_gc2::header::{Gc2AcceptedLink, PinnedGc2Header, SecurityParentFold},
    palw_state_v2::PalwChainStateV2,
    pow_layer0::POW_ALGO_ID_TB1_CONTROL_V1,
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use sha3::{Digest, Sha3_512};
use std::{collections::HashSet, io};

pub mod budget;
pub mod duty;
mod history;
pub use history::selected_parent;

pub const MAGIC: &[u8; 8] = b"TB1CCB01";
pub const BYTES: usize = 8 + carriage::PROOF_BYTES;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unbound TB1 control block")
}

/// Only the four ML-DSA signatures and the times need wire space. The parent,
/// original, reservation and fee inputs are recomputed, never header hints.
pub fn decode(raw: &[u8]) -> io::Result<Proof> {
    if raw.len() != BYTES || !raw.starts_with(MAGIC) {
        return Err(invalid());
    }
    let proof: Proof = borsh::from_slice(&raw[8..])?;
    if proof.votes.windows(2).any(|w| w[0].seat >= w[1].seat)
        || proof.votes.iter().any(|v| v.seat >= 4 || v.time_ms == 0 || v.signature.iter().all(|&b| b == 0))
        || proof.signature.iter().all(|&b| b == 0)
    {
        return Err(invalid());
    }
    Ok(proof)
}

fn digest(domain: &[u8], value: &impl borsh::BorshSerialize) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(borsh::to_vec(value)?).finalize().into()))
}

/// Recompute the exact invoice from the selected UTXOs. Consensus checks
/// scripts, fee bounds, original role signatures and reservation debits
/// separately. A future output in this same batch is never a funding source.
fn invoice(
    txs: &[Transaction],
    daa: u64,
    maturity: u64,
    mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> io::Result<Vec<(Hash64, u64)>> {
    let mut used = HashSet::new();
    let mut fees = Vec::new();
    for tx in txs {
        if tx.is_coinbase() || !tx.id_is_current() || tx.inputs.is_empty() {
            return Err(invalid());
        }
        let mut total = 0u64;
        for input in &tx.inputs {
            let point = input.previous_outpoint;
            if !used.insert(point) {
                return Err(invalid());
            }
            let utxo = lookup(&point).ok_or_else(invalid)?;
            if utxo.block_daa_score > daa || utxo.is_coinbase && utxo.block_daa_score.checked_add(maturity).is_none_or(|d| d > daa) {
                return Err(invalid());
            }
            total = total.checked_add(utxo.amount).ok_or_else(invalid)?;
        }
        let fee = tx.outputs.iter().try_fold(total, |sum, o| sum.checked_sub(o.value)).ok_or_else(invalid)?;
        if fee == 0 {
            return Err(invalid());
        }
        fees.push((tx.id(), fee));
    }
    if fees.is_empty() {
        return Err(invalid());
    }
    Ok(fees)
}

/// Selected contract terms from native owners, never deserialized from a packet.
pub struct Scope<'a> {
    pub parent: &'a SelectedParent,
    pub authority: &'a Authority,
    pub stage: payload::Stage,
    pub reservation: Hash64,
    pub deadline_ms: u64,
    pub deadline_daa: u64,
}

/// A prepared statement is tied to the exact unsigned GC2 template. The
/// hash includes timestamp, state, GC2 order and the full transaction root.
pub struct Candidate {
    control: Option<ControlUse>,
    statement: Statement,
    authority: Authority,
    charge: budget::Charge,
    position: Hash64,
    rules: Rules,
    transactions: Vec<Hash64>,
    template: Hash64,
}

/// Derived only from the authenticated parent and the signed candidate.
/// Never read from the peer or used to authorize a proposal.
#[derive(Clone, Copy, Debug)]
pub struct ControlUse {
    pub elapsed_ms: u64,
    pub turn: u64,
    pub owner: Option<Hash64>,
    pub next_ms: u64,
    pub accepting_round: Option<Hash64>,
    pub booking: Option<crate::palw_unified_carrier_and_eligibility_v1::schedule::reserved::Booking>,
}

fn template(header: &Header) -> Hash64 {
    crate::hashing::header::hash_override_nonce_time_64(header, header.nonce, header.timestamp)
}

/// Rebuilt by both the ordinary template projection and accepted-link owner.
/// This rejects empty/mixed bodies and does not grant any signature authority.
pub fn projected_control(
    params: &Params,
    state: &PalwChainStateV2,
    header: &Header,
    transactions: &[Transaction],
) -> io::Result<(payload::Stage, payload::Original)> {
    let profile = params.isolated_gc2_profile_at(header.daa_score).ok_or_else(invalid)?;
    let point = state.last_point().ok_or_else(invalid)?;
    let rules = params.palw_tb1_carriage.ok_or_else(invalid)?;
    let slot = rules.slot(header.timestamp)?;
    let root = crate::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2::of(state, params).ok_or_else(invalid)?.committed_root();
    if !rules.proposal_window(slot)?.contains(&header.timestamp)
        || !profile.exec_annex_at(header.daa_score)
        || !params.palw_execution_lane.is_some_and(|lane| lane.activation.is_active(header.daa_score))
        || header.pow_algo_id != POW_ALGO_ID_TB1_CONTROL_V1
        || header.nonce != 0
        || header.version != crate::header::GC2_HEADER_VERSION
        || header.direct_parents().len() != 1
        || header.direct_parents()[0] != point.block
        || header.gc2_extension.security_parent != point.block
        || header.gc2_extension.contract_id != profile.id()
        || header.palw_state_root != root
        || transactions.len() < 2
        || !transactions[0].is_coinbase()
        // The ordinary coinbase verifier still renders inherited payouts.
        // A control block has zero own subsidy and cannot append a payout.
        || !transactions[0].id_is_current()
        || crate::merkle::calc_hash_merkle_root(transactions.iter()) != header.hash_merkle_root
    {
        return Err(invalid());
    }
    let txs = &transactions[1..];
    let stage = payload::infer(state, params, txs)?;
    let rows = payload::inspect_at(state, params, stage, txs, header.daa_score)?;
    let [row]: [payload::Original; 1] = rows.try_into().map_err(|_: Vec<payload::Original>| invalid())?;
    if params.palw_tb1_carriage.is_some_and(|r|r.reserved_control()) {
        state.check_control_checkpoint(params)?;
    }
    if row.kind == payload::Kind::PaidOriginal {
        use crate::coinbase::{coinbase_payload_extra_data, palw_coinbase_marker};
        let claim = super::qf1_original_carrier::template_packet::attempt::requested(txs)
            .map_err(|_| invalid())?.ok_or_else(invalid)?;
        if coinbase_payload_extra_data(&transactions[0].payload).and_then(palw_coinbase_marker) != Some(claim.as_bytes()) {
            return Err(invalid());
        }
    }
    Ok((stage, row))
}

pub fn prepare(
    params: &Params,
    state: &PalwChainStateV2,
    history: &dyn crate::api::ConsensusApi,
    header: &Header,
    transactions: &[Transaction],
    mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> io::Result<Candidate> {
    carriage_genesis::check(params)?;
    let rules = params.palw_tb1_carriage.ok_or_else(invalid)?;
    let config = Config::selected(params)?;
    let duty = duty::derive(params, state, history, header, transactions, &mut lookup)?;
    let scope = duty.scope();
    let parent = scope.parent;
    let mut control = None;
    if rules.reserved_control() {
        let policy=params.palw_active_exec_schedule_at(header.daa_score).ok_or_else(invalid)?;
        let calendar=state.tb1_effective_schedule(&policy)?;
        // The stored cursor predates the current parent's stamp. Fold
        // it exactly once, as in market acceptance and Job validation.
        let profile=params.palw_fast_final600_at(header.daa_score).ok_or_else(invalid)?;
        let clock=crate::palw_state_v2::fast_jobs::inclusion_clock(params,history,state,&profile)?;
        let elapsed=clock.0.checked_sub(policy.rate_clock.origin_ms()).ok_or_else(invalid)?;
        let turn=calendar.control_slot(elapsed).ok_or_else(invalid)?;
        let next_ms=calendar.next_control_timestamp(turn).ok_or_else(invalid)?;
        if header.timestamp<next_ms || state.exec_slot_cursor().is_some_and(|closed|turn<=closed){
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let owner = calendar.owner(turn);
        let accepting_round = match owner {
            None => None,
            Some(id) => crate::palw_state_v2::fast_jobs::control_slots::check_use(
                state,id,elapsed,parent.block,scope.stage,&duty.original,
            )?,
        };
        control=Some(ControlUse{elapsed_ms:elapsed,turn,owner,next_ms,accepting_round,booking:None});
    }
    let point = state.last_point().ok_or_else(invalid)?;
    let network = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let row = &duty.original;
    if header.palw_state_root != parent.state_root
        || (point.block, point.daa_score) != (parent.block, parent.daa)
        || scope.stage.carriage_stage() != scope.authority.kind
        || parent.network != network
        || parent.genesis != params.genesis.hash
        || header.daa_score < parent.daa
        || header.daa_score < config.open_daa
        || header.daa_score >= scope.deadline_daa
        || !params.resident_service_v3_active_at(header.daa_score)
        || !params.palw_tb1_common_roles_active_at(header.daa_score)
    {
        return Err(invalid());
    }
    let txs = &transactions[1..];
    let fees = invoice(txs, header.daa_score, params.coinbase_spend_maturity(), &mut lookup)?;
    let charge = budget::check(params, state, &scope, header, txs, row, &fees, history, &mut lookup)?;
    let template = template(header);
    // The existing four signatures bind the exact reservation as well as
    // the parent, state root, original transaction, generation and limits.
    let signed_fees = if rules.reserved_control() && row.kind == payload::Kind::PaidJob {
        let (job,_,_) = crate::palw_fast_final600::offer::authorization_frame(&txs[0].payload)?;
        let slots = crate::palw_state_v2::fast_jobs::control_slots::quote(params,history,state,&job,header.daa_score)?;
        control.as_mut().ok_or_else(invalid)?.booking=slots;
        if let Some(booking)=slots {
            let policy=params.palw_active_exec_schedule_at(header.daa_score).ok_or_else(invalid)?;
            let elapsed=header.timestamp.checked_sub(policy.rate_clock.origin_ms()).ok_or_else(invalid)?;
            let lead=(elapsed/1000).checked_add(policy.publication_lead_slots).ok_or_else(invalid)?;
            if booking.slots()?.into_iter().any(|s|s-4<=lead){return Err(invalid());}
        }
        digest(b"MISAKA/TB1/carriage/fees/controls/v1", &(fees,charge,slots))?
    } else {
        digest(b"MISAKA/TB1/carriage/fees/v1", &(fees,charge))?
    };
    let original = Original {
        purpose: row.carriage_purpose(),
        round: row.round,
        id: digest(b"MISAKA/TB1/carriage/candidate/v1", &(row.id, row.transaction, template))?,
        fees: signed_fees,
        reservation: scope.reservation,
        deadline_ms: scope.deadline_ms,
        deadline_daa: scope.deadline_daa,
    };
    let statement = carriage::prepare(&rules, parent, scope.authority, &original, header.timestamp)?;
    Ok(Candidate {
        control,
        statement,
        position: row.id,
        authority: duty.authority,
        charge,
        rules,
        template,
        transactions: txs.iter().map(Transaction::id).collect(),
    })
}

impl Candidate {
    /// A peer cannot replace the original body, the time, or the parent
    /// after the local full template projection produced this candidate.
    pub fn matches_unsigned(&self, header: &Header, transactions: &[Transaction]) -> bool {
        header.palw_commitment.is_empty()
            && header.hash == crate::hashing::header::hash(header)
            && template(header) == self.template
            && transactions.first().is_some_and(Transaction::is_coinbase)
            && transactions.iter().all(Transaction::id_is_current)
            && transactions[1..].iter().map(Transaction::id).eq(self.transactions.iter().copied())
            && crate::merkle::calc_hash_merkle_root(transactions.iter()) == header.hash_merkle_root
    }

    pub fn control_use(&self) -> Option<ControlUse> {
        self.control
    }
    pub fn authority(&self) -> &Authority {
        &self.authority
    }
    pub fn charge(&self) -> &budget::Charge {
        &self.charge
    }
    pub fn statement(&self) -> &Statement {
        &self.statement
    }
    pub fn position(&self) -> Hash64 {
        self.position
    }
    fn authenticate(&self, authority: &Authority, proof: &Proof) -> io::Result<Verified> {
        let s = &self.statement;
        let verified = carriage::verify(&self.rules, &s.parent, authority, &s.original, s.stamp_ms, proof)?;
        if verified.statement() != s {
            return Err(invalid());
        }
        Ok(verified)
    }

    /// Called after the normal template owner fixed the GC2 fold. Never
    /// reparent or reselect fees on a signed candidate.
    pub fn seal(&self, authority: &Authority, header: &Header, proof: &Proof) -> io::Result<Header> {
        if !header.palw_commitment.is_empty() || template(header) != self.template {
            return Err(invalid());
        }
        self.authenticate(authority, proof)?;
        let mut signed = header.clone();
        signed.palw_commitment = [MAGIC.as_slice(), &borsh::to_vec(proof)?].concat();
        decode(&signed.palw_commitment)?;
        signed.try_finalize().map_err(|_| invalid())?;
        Ok(signed)
    }

    /// Full bodies only. This permits entry into ordinary validation, never
    /// selection or consumption without the actual GC2 fold.
    pub fn verify_ingress(&self, params: &Params, header: &Header) -> io::Result<()> {
        if template(header) != self.template || params.palw_tb1_carriage != Some(self.rules) {
            return Err(invalid());
        }
        let profile = params.isolated_gc2_profile_at(header.daa_score).ok_or_else(invalid)?;
        PinnedGc2Header::read(profile, header, header.hash).map_err(|_| invalid())?;
        self.authenticate(&self.authority, &decode(&header.palw_commitment)?)?;
        Ok(())
    }

    /// Use only the native accepted-link reader, including after restart.
    pub fn restore(&self, params: &Params, header: &Header, link: Gc2AcceptedLink) -> io::Result<Pending> {
        let profile = params.isolated_gc2_profile_at(header.daa_score).ok_or_else(invalid)?;
        if template(header) != self.template
            || params.palw_tb1_carriage != Some(self.rules)
            || link.block() != header.hash
            || link.parent() != self.statement.parent.block
            || link.profile() != profile.id()
            || link.parent_palw_commitment() != self.statement.parent.state_root
        {
            return Err(invalid());
        }
        PinnedGc2Header::read(profile, header, header.hash).map_err(|_| invalid())?;
        let verified = self.authenticate(&self.authority, &decode(&header.palw_commitment)?)?;
        Ok(Pending { verified, link, position: self.position, transactions: self.transactions.clone() })
    }

    /// The receiver rebuilds Candidate from its own selected state before
    /// this step. Neither a template nor a mempool ACK creates a GC2 link.
    pub fn verify_fold(
        &self,
        params: &Params,
        authority: &Authority,
        header: &Header,
        fold: &SecurityParentFold<'_>,
    ) -> io::Result<Pending> {
        if template(header) != self.template || params.palw_tb1_carriage != Some(self.rules) {
            return Err(invalid());
        }
        let proof = decode(&header.palw_commitment)?;
        let verified = self.authenticate(authority, &proof)?;
        let profile = params.isolated_gc2_profile_at(header.daa_score).ok_or_else(invalid)?;
        let link =
            PinnedGc2Header::read(profile, header, header.hash).and_then(|h| h.bind_accepted_fold(fold)).map_err(|_| invalid())?;
        Ok(Pending { verified, link, position: self.position, transactions: self.transactions.clone() })
    }
}

pub struct Pending {
    verified: Verified,
    link: Gc2AcceptedLink,
    position: Hash64,
    transactions: Vec<Hash64>,
}

impl Pending {
    pub fn position(&self) -> Hash64 {
        self.position
    }
    /// The accepting child's ordinary fold must include every paid input
    /// transaction at its original position, including any required disclosure.
    pub fn accepted(&self, params: &Params, child: &Header, fold: &SecurityParentFold<'_>) -> io::Result<&Verified> {
        let profile = params.isolated_gc2_profile_at(child.daa_score).ok_or_else(invalid)?;
        let link =
            PinnedGc2Header::read(profile, child, child.hash).and_then(|h| h.bind_accepted_fold(fold)).map_err(|_| invalid())?;
        self.accepted_link(child, link, fold.acceptance)
    }

    pub fn accepted_link(
        &self,
        child: &Header,
        link: Gc2AcceptedLink,
        acceptance: &[crate::acceptance_data::MergesetBlockAcceptanceData],
    ) -> io::Result<&Verified> {
        if link.profile() != self.link.profile()
            || link.block() != child.hash
            || crate::hashing::header::hash(child) != child.hash
            || link.parent() != self.link.block()
            || child.daa_score >= self.verified.statement().original.deadline_daa
        {
            return Err(invalid());
        }
        exact_consumption(self.link.block(), &self.transactions, acceptance)?;
        Ok(&self.verified)
    }
}

fn exact_consumption(
    block: Hash64,
    txs: &[Hash64],
    acceptance: &[crate::acceptance_data::MergesetBlockAcceptanceData],
) -> io::Result<()> {
    let mut matches = acceptance.iter().filter(|a| a.block_hash == block);
    let row = matches.next().ok_or_else(invalid)?;
    if matches.next().is_some()
        || txs.is_empty()
        || !txs.iter().enumerate().all(|(i, id)| {
            let mut assigned = row.accepted_transactions.iter().filter(|t| t.index_within_block as usize == i + 1);
            assigned.next().is_some_and(|t| t.transaction_id == *id)
                && assigned.next().is_none()
                && acceptance.iter().flat_map(|r| &r.accepted_transactions).filter(|t| t.transaction_id == *id).count() == 1
        })
    {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{ScriptPublicKey, TransactionInput, TransactionOutput},
    };

    #[test]
    fn selection_requires_exactly_one_accepted_debit_and_disclosure() {
        use crate::acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData};
        let h = Hash64::from_u64_word;
        let row = |block: u64, ids: &[u64]| MergesetBlockAcceptanceData {
            block_hash: h(block),
            accepted_transactions: ids
                .iter()
                .enumerate()
                .map(|(i, &id)| AcceptedTxEntry { transaction_id: h(id), index_within_block: i as u32 + 1 })
                .collect(),
        };
        let paid = |rows: &[_]| exact_consumption(h(1), &[h(2), h(3), h(4), h(5)], rows);
        assert!(paid(&[row(1, &[2, 3, 4, 5])]).is_ok());
        assert!(paid(&[row(1, &[2, 3, 4])]).is_err());
        assert!(paid(&[row(1, &[2, 3, 5, 4])]).is_err());
        assert!(paid(&[row(1, &[2, 3, 4, 5]), row(6, &[4])]).is_err());
        let test = |rows: &[_]| exact_consumption(h(1), &[h(2), h(3)], rows);
        assert!(test(&[row(1, &[2, 3])]).is_ok());
        assert!(test(&[row(1, &[2])]).is_err());
        assert!(test(&[row(1, &[3, 2])]).is_err());
        assert!(test(&[row(1, &[2, 3]), row(4, &[3])]).is_err());
        assert!(test(&[row(4, &[2, 3])]).is_err());
        assert!(test(&[row(1, &[2, 3]), row(1, &[])]).is_err());
    }

    #[test]
    fn exact_width_and_order_even_before_signature_verification() {
        let proof = Proof {
            votes: std::array::from_fn(|i| carriage::TimeVote { seat: i as u8, time_ms: 100, signature: [1; 4627] }),
            signature: [2; 4627],
        };
        let mut raw = [MAGIC.as_slice(), &borsh::to_vec(&proof).unwrap()].concat();
        assert_eq!(raw.len(), BYTES);
        assert!(decode(&raw).is_ok());
        assert!(decode(&raw[..BYTES - 1]).is_err());
        raw.push(0);
        assert!(decode(&raw).is_err());
        raw.pop();
        raw[8] = 1;
        assert!(decode(&raw).is_err());
        raw[8] = 0;
        raw[BYTES - 4627..].fill(0);
        assert!(decode(&raw).is_err());
    }

    #[test]
    fn actual_disjoint_mature_debits_are_required_before_signing() {
        let script = || ScriptPublicKey::new(0, Default::default());
        let charge = |n| {
            Transaction::new(
                TX_VERSION,
                vec![TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(n), 0), vec![1], MAX_TX_IN_SEQUENCE_NUM, 1)],
                vec![TransactionOutput::new(7, script())],
                0,
                SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                vec![2],
            )
        };
        let entry = |amount| Some(UtxoEntry::new(amount, script(), 20, true));
        let txs = [charge(7), charge(8)];
        assert!(invoice(&[], 30, 10, |_| entry(8)).is_err());
        assert!(invoice(&txs, 29, 10, |_| entry(8)).is_err());
        assert!(invoice(&txs, 30, 10, |_| entry(7)).is_err());
        assert!(invoice(&txs, 30, 10, |_| None).is_err());
        assert!(invoice(&[charge(7), charge(7)], 30, 10, |_| entry(8)).is_err());
        assert_ne!(invoice(&txs, 30, 10, |_| entry(8)).unwrap(), invoice(&txs, 30, 10, |_| entry(9)).unwrap());
    }
}
