//! Allocation-free accounting for the source transaction before any cache,
//! registry access or public-key verification. Shape never grants a spend.
use super::{Block, Declaration, Scheme, Usage, authority_static, dual, invalid};
use crate::{
    evm::EvmSystemOp,
    palw_claim_local_v1::prefix_v1::PalwPrefixDependencyEnvelopeV1 as Prefix,
    pq_accounts::{is_authority_carrier, native},
    subnets::{SUBNETWORK_ID_NATIVE, SUBNETWORK_ID_PALW_LIFECYCLE},
    tx::{Transaction, TransactionInput},
};
use misaka_pq_auth::{
    account::KEY_PAIR_BYTES,
    evm::{SpendWitness, spend_shape},
};
use std::io;

pub fn registered_input(input: &TransactionInput, dual_required: bool) -> io::Result<Usage> {
    if !input.signature_script.starts_with(native::MAGIC) {
        return Err(invalid());
    }
    let cost = native_input(input)?;
    if cost != if dual_required { dual() } else { Scheme::MlDsa87.cost() } {
        return Err(invalid());
    }
    Ok(cost)
}

fn native_input(input: &TransactionInput) -> io::Result<Usage> {
    native_input_shape(&input.signature_script, input.sig_op_count)
}

/// Retained body readers can price the original input before allocating
/// its transaction. A matching extent never authenticates the owner.
pub fn native_input_shape(bytes: &[u8], sig_ops: u8) -> io::Result<Usage> {
    if let Some(rest) = bytes.strip_prefix(native::MAGIC) {
        return match (sig_ops, rest.len()) {
            (1, n) if n == KEY_PAIR_BYTES + 4627 => Ok(Scheme::MlDsa87.cost()),
            (2, _) if bytes.len() == native::MAX_WITNESS_BYTES => Ok(dual()),
            _ => Err(invalid()),
        };
    }
    // PQ-only P2PKH including the refund leg of a deposit. Two shortest
    // OP_PUSHDATA2 pushes. Sighash and stack checks still belong to script.
    use crate::mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN, push_data2};
    let (_, rest) = push_data2::<{ MLDSA87_SIGNATURE_LEN + 1 }>(bytes).ok_or_else(invalid)?;
    let (_, rest) = push_data2::<MLDSA87_PUBKEY_LEN>(rest).ok_or_else(invalid)?;
    if sig_ops != 1 || !rest.is_empty() {
        return Err(invalid());
    }
    Ok(Scheme::MlDsa87.cost())
}

/// Reserve the explicit ALL rechecks in Order::accepted_for_market and
/// LockPolicy::open, independently of the script checks below. Structural
/// reads do not add checks. A cache hit never releases either reservation.
fn market_rechecks(tx: &Transaction) -> io::Result<Option<Usage>> {
    use crate::{
        market_external_v1::{LOCK_TAG, LockPolicy},
        market_external_v2::{self as v2, PayoutPolicy},
        palw_state_v2::moe3_order::provisional,
    };
    let n = if provisional::is_order(tx) {
        provisional::order_input(tx, None).ok_or_else(invalid)?;
        1
    } else if tx.payload.starts_with(LOCK_TAG) {
        LockPolicy::lock_shape(tx)?;
        2
    } else if tx.payload.starts_with(v2::LOCK_TAG) {
        PayoutPolicy::lock_shape(tx)?;
        2
    } else if tx.payload.starts_with(v2::PAY_TAG) {
        PayoutPolicy::payout_shape(tx)?;
        2
    } else {
        return Ok(None);
    };
    for input in tx.inputs.get(..n).ok_or_else(invalid)? {
        crate::mldsa87_primitives::all_payer_shape(&input.signature_script).ok_or_else(invalid)?;
    }
    Scheme::MlDsa87.cost().times(n as u64).map(Some)
}

/// TER1 is a signed input's settlement selector. It has no independent
/// signature. Only the selected escrow row can authenticate the contract,
/// decide its path and authorize its outputs (palw_escrow_qualified_spend_v1).
fn escrow_relay_shape(tx: &Transaction) -> io::Result<()> {
    use crate::palw_funded_escrow_v1::{
        PALW_ESCROW_RELAY_TEMPLATE_MAGIC_V1, PalwEscrowSpendPathV1 as Path, palw_escrow_settlement_rule_id_v1,
    };
    let (first, other) = tx.inputs.split_first().ok_or_else(invalid)?;
    let point = first.previous_outpoint;
    let (_, tail) = tx.payload.strip_prefix(PALW_ESCROW_RELAY_TEMPLATE_MAGIC_V1)
        .and_then(|body| body.split_first_chunk::<64>()) // contract id
        .ok_or_else(invalid)?;
    let rule = tail
        .strip_prefix(point.transaction_id.as_byte_slice())
        .and_then(|body| body.strip_prefix(&point.index.to_le_bytes()))
        .ok_or_else(invalid)?;
    if other.iter().any(|input| input.previous_outpoint == point)
        || ![Path::Settlement, Path::PayerReturnAfterHardDeadline]
            .into_iter()
            .any(|path| rule == palw_escrow_settlement_rule_id_v1(path).as_byte_slice())
    {
        return Err(invalid());
    }
    Ok(())
}

pub fn native_static(tx: &Transaction) -> io::Result<Usage> {
    if tx.is_coinbase() && tx.inputs.is_empty() {
        return Ok(Usage::default());
    }
    if tx.inputs.len() > super::TX_MAX.checks as usize {
        return Err(invalid());
    }
    let sum = if tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && is_authority_carrier(&tx.payload) {
        authority_static(&tx.payload)?
    } else if tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE {
        if tx.payload.starts_with(crate::palw_model_pause_v1::carrier::TAG) {
            // FundedControl preflight reopens the first ALL payer before
            // testing the distinct registrant or quorum approval.
            crate::mldsa87_primitives::all_payer_shape(&tx.inputs.first().ok_or_else(invalid)?.signature_script)
                .ok_or_else(invalid)?;
            super::palw::price(&tx.payload)?.add_checked(Scheme::MlDsa87.cost())?
        } else if let Some(cost) = market_rechecks(tx)? {
            cost
        } else if let Some(cost) = super::palw::qf1::direct(tx)? {
            cost
        } else {
            super::palw::price(&tx.payload)?
        }
    } else if tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_FP_COMMITMENT {
        super::palw::free_prompt::price(&tx.payload)?
    } else if tx.subnetwork_id == SUBNETWORK_ID_NATIVE {
        if !tx.payload.is_empty() {
            escrow_relay_shape(tx)?;
        }
        Usage::default()
    } else {
        // Never silently assign zero to an unpriced system authorization.
        return Err(invalid());
    };
    with_inputs(sum, &tx.inputs, false)
}

fn with_inputs(mut sum: Usage, inputs: &[TransactionInput], draft: bool) -> io::Result<Usage> {
    if !sum.fits(super::TX_MAX) {
        return Err(invalid());
    }
    for input in inputs {
        let usage = if draft && input.signature_script.is_empty() {
            // Only a prospective carrier can have blank scripts. One
            // sigop is ML-DSA-87 in both accepted layouts, two means AND.
            match input.sig_op_count {
                1 => Scheme::MlDsa87.cost(),
                2 => dual(),
                _ => return Err(invalid()),
            }
        } else {
            native_input(input)?
        };
        sum = sum.add_checked(usage)?;
        if !sum.fits(super::TX_MAX) {
            return Err(invalid());
        }
    }
    Ok(sum)
}

pub fn check_metered_call(
    ctx: &misaka_pq_auth::evm::SpendContext,
    budget: misaka_pq_auth::evm::metered::Budget,
) -> Result<(), &'static str> {
    let from = super::activation::boundary(ctx.genesis).ok_or("no approved authorization limits")?;
    if ctx.daa < from
        || ctx.chain_id != crate::evm::EVM_CHAIN_ID
        || ctx
            .falcon
            .is_none_or(|s| s.genesis != ctx.genesis || !misaka_pq_auth::evm::metered::matches_schedule(s, ctx.chain_id, from))
    {
        return Err("wrong metered CALL profile or activation");
    }
    let d = Declaration::read(super::SignedFields::InternalAndF003, budget.as_bytes()).map_err(|_| "bad declaration")?;
    Block::default()
        .reserve(Scheme::Falcon512.cost(), d)
        .and_then(|limit| limit.finish())
        .map(drop)
        .map_err(|_| "authorization work exceeds capacity")
}

/// Lifetime of a row already authenticated by the pool, independent
/// of key rotation and the signed expiry. Never written to consensus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::pq_accounts) enum PoolWindow {
    Either,
    Before(u64),
    From(u64),
}

impl PoolWindow {
    pub(in crate::pq_accounts) fn for_row(raw: &[u8], genesis: crate::Hash64) -> Option<Self> {
        let Some(from) = super::activation::boundary(genesis) else {
            // No change to old inventory on an unopened network.
            return Some(Self::Either);
        };
        let (_, gas, declaration) = evm_quote(raw, Some((genesis, from))).ok()?;
        Some(Self::at_cut(from, gas, declaration.is_some()))
    }

    fn at_cut(from: u64, gas: u64, signed: bool) -> Self {
        if signed {
            Self::From(from)
        } else if super::activation::legacy_hold(gas) {
            Self::Before(from)
        } else {
            Self::Either
        }
    }

    pub(in crate::pq_accounts) fn includes(self, daa: u64) -> bool {
        match self {
            Self::Either => true,
            Self::Before(cut) => daa < cut,
            Self::From(cut) => daa >= cut,
        }
    }
}

/// Local admission has no selected DAA. Orphans may survive the cut.
/// A wide legacy CALL occupies the full waiting allowance even when
/// its individual bound fits. This grants no execution budget and
/// leaves the original gas and admission contract intact.
pub fn waiting_evm_units(raw: &[u8]) -> io::Result<u64> {
    let (cost, gas, declaration) = evm_quote(raw, None)?;
    match declaration {
        Some(declared) => Ok(cost.add_checked(declared.dynamic)?.units),
        None if super::activation::legacy_hold(gas) => Ok(super::TX_MAX.units),
        None => Ok(cost.units),
    }
}

/// Existing callers need the static work for the verification lease.
pub fn evm_static(raw: &[u8]) -> io::Result<(Usage, u64)> {
    let (cost, gas, _) = evm_quote(raw, None)?;
    Ok((cost, gas))
}

fn selected_legacy_limits(cost: Usage, gas: u64, daa: u64, from: Option<u64>) -> Result<(), &'static str> {
    if from.is_some_and(|from| daa >= from) {
        super::activation::legacy_limits(cost, gas)?;
    }
    Ok(())
}

/// Quote only the undeclared CALL work before signing. The caller must
/// separately check the account binding and ordinary fee and gas rules.
pub fn check_legacy_falcon_call(genesis: crate::Hash64, daa: u64, gas: u64) -> Result<(), &'static str> {
    selected_legacy_limits(Scheme::Falcon512.cost(), gas, daa, super::activation::boundary(genesis))
}

/// Bound the request before any verification on a selected source or
/// execution view. This is a quote, not a second block reservation.
/// Keep the original gas domain for old blocks and unopened networks.
pub fn evm_static_at(raw: &[u8], genesis: crate::Hash64, daa: u64) -> io::Result<(Usage, u64)> {
    let (cost, gas, declared) = evm_quote(raw, Some((genesis, daa)))?;
    if declared.is_none() {
        selected_legacy_limits(cost, gas, daa, super::activation::boundary(genesis)).map_err(|_| invalid())?;
    }
    Ok((cost, gas))
}

// Source shape can be read before a parent is chosen. Execution, historical
// replay and tracing must additionally match the selected Genesis and clock.
fn check_selected_profile(selected: Option<(crate::Hash64, u64)>, genesis: crate::Hash64, from_daa: u64) -> io::Result<()> {
    if selected.is_some_and(|(network, daa)| network != genesis || daa < from_daa) {
        return Err(invalid());
    }
    Ok(())
}

fn evm_quote(raw: &[u8], selected: Option<(crate::Hash64, u64)>) -> io::Result<(Usage, u64, Option<Declaration>)> {
    if raw.len() > crate::pq_accounts::call_limit() {
        return Err(invalid());
    }
    let (kind, gas) = spend_shape(raw).ok_or_else(invalid)?;
    let cost = match kind {
        SpendWitness::Ml => Scheme::MlDsa87.cost(),
        SpendWitness::Dual => dual(),
        SpendWitness::Falcon => Scheme::Falcon512.cost(),
        SpendWitness::MeteredFalcon { genesis, chain, from_daa, budget } => {
            if chain != crate::evm::EVM_CHAIN_ID || super::activation::boundary(genesis) != Some(from_daa) {
                return Err(invalid());
            }
            check_selected_profile(selected, genesis, from_daa)?;
            let d = Declaration::read(super::SignedFields::InternalAndF003, budget.as_bytes())?;
            let cost = Scheme::Falcon512.cost();
            if !cost.add_checked(d.dynamic)?.fits(super::TX_MAX) {
                return Err(invalid());
            }
            return Ok((cost, gas, Some(d)));
        }
    };
    Ok((cost, gas, None))
}

impl Block {
    /// For a prospective quote only. Take neither role counts nor class
    /// semantics from the proposed supplier list. The resulting native
    /// inventory and eventual transaction still receive independent checks.
    pub fn reserve_family_candidate(
        &mut self,
        state: &crate::palw_state_v2::PalwChainStateV2,
        object: &crate::palw_state_v2::PalwConsensusObjectV2,
        history: bool,
        prefix: Option<&Prefix>,
        inputs: Option<&[TransactionInput]>,
    ) -> io::Result<()> {
        use crate::palw_court_family_supplier_v1::FamilySupplierRoleV1;
        let crate::palw_state_v2::PalwConsensusObjectV2::FreePromptCommitted { public_job: Some(job), .. } = object else {
            return Err(invalid());
        };
        let sem = state.class_semantics_v1(&job.job.class_id);
        let roles = FamilySupplierRoleV1::original_roles(sem, job.job.tail.as_ref()).count();
        self.reserve_family_plan(history, roles, prefix, inputs)
    }

    /// The native inventory determines the number of independent roles.
    /// V2 has no input list yet, so only its unavoidable one-input floor
    /// can be checked. A V3 proposal must name every intended payer.
    pub fn reserve_family_plan(
        &mut self,
        history: bool,
        roles: usize,
        prefix: Option<&Prefix>,
        inputs: Option<&[TransactionInput]>,
    ) -> io::Result<()> {
        let body = super::palw::free_prompt::family_plan(history, roles, prefix)?;
        let cost = match inputs {
            Some([]) => return Err(invalid()),
            Some(rows) => with_inputs(body, rows, true)?,
            None => body.add_checked(Scheme::MlDsa87.cost())?,
        };
        self.reserve(cost, Declaration::default())?.finish().map(drop)
    }

    /// Before a payer signs its final archive terms, the funded draft
    /// already fixes all supplier signatures and the input count.
    pub fn reserve_archive_draft(&mut self, tx: &Transaction, prefix: Option<&Prefix>) -> io::Result<()> {
        self.reserve_archive_draft_for_family(tx, prefix, false)
    }

    /// A non-genesis TFO2 consumer past the provenance fence needs the
    /// PrefixUse in the actual draft or in the signed detached proposal.
    /// Reuse the same bounded scan for the presence test and the quote.
    pub fn reserve_archive_draft_for_family(
        &mut self,
        tx: &Transaction,
        prefix: Option<&Prefix>,
        require_family_use: bool,
    ) -> io::Result<()> {
        if tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_FP_COMMITMENT || tx.inputs.is_empty() {
            return Err(invalid());
        }
        let body = super::palw::free_prompt::price_draft(&tx.payload, prefix, require_family_use)?;
        self.reserve(with_inputs(body, &tx.inputs, true)?, Declaration::default())?.finish().map(drop)
    }

    /// Add only the independent recheck of an admitted Original. The
    /// trigger's input authorizations are already in the source reservation,
    /// but must also fit the per-transaction limit with this extra work.
    pub fn reserve_reopened_original(&mut self, trigger: &Transaction, original: &Transaction) -> io::Result<()> {
        let extra = super::palw::qf1::original_usage(original)?;
        // ALL checks were separately reserved on this block. They also
        // share the transaction ceiling with the reopened Original.
        let subtotal = native_static(trigger)?.add_checked(extra)?.add_checked(super::palw::qf1::overlapping_all(trigger))?;
        use crate::palw_tb1::{qf1_terminal_carrier as court, qf1_work_carrier as work, split_filing};
        let preparing_court = matches!(trigger.payload.first_chunk::<8>(), Some(
            work::FINAL_TAG | court::TAG | court::PARAMETER_TAG | split_filing::TAG
        ));
        let preparing_award = trigger.payload.as_slice() == crate::palw_state_v2::moe3_award::TAG;
        if !subtotal.fits(super::TX_MAX)
            || (preparing_court && self.court_source.is_some())
            || (preparing_award && self.award_source.is_some())
        {
            return Err(invalid());
        }
        self.reserve(extra, Declaration::default())?.finish()?;
        if preparing_court {
            self.court_source = Some(subtotal);
        } else if preparing_award {
            self.award_source = Some(subtotal);
        }
        Ok(())
    }

    pub fn reserve_court_recheck(&mut self, trigger: &Transaction, checks: u64) -> io::Result<()> {
        self.reserve_ml_recheck(trigger, checks)
    }

    /// Caller aggregates all distinct ML-DSA-87 rechecks of a single
    /// trigger first. Its already reserved static part is tested for the
    /// combined transaction ceiling, never charged twice to the block.
    pub fn reserve_ml_recheck(&mut self, trigger: &Transaction, checks: u64) -> io::Result<()> {
        let extra = Scheme::MlDsa87.cost().times(checks)?;
        if !native_static(trigger)?.add_checked(extra)?.fits(super::TX_MAX) {
            return Err(invalid());
        }
        self.reserve(extra, Declaration::default())?.finish().map(drop)
    }

    pub fn reserve_native(&mut self, tx: &Transaction) -> io::Result<()> {
        self.reserve(native_static(tx)?, Declaration::default())?.finish().map(drop)
    }

    pub fn reserve_system(&mut self, op: &EvmSystemOp) -> io::Result<()> {
        // Neither operation carries or checks a new signature. A future
        // variant must explicitly account for its original authorizations.
        let cost = match op {
            EvmSystemOp::DepositClaim(_) | EvmSystemOp::MarketSettle(_) => Usage::default(),
        };
        self.reserve(cost, Declaration::default())?.finish().map(drop)
    }

    pub fn reserve_existing_evm(&mut self, raw: &[u8]) -> io::Result<()> {
        self.reserve_evm(raw, None)?.finish().map(drop)
    }

    /// The caller already selected the block-wide table. Bind each
    /// declaration to this network and its own source height as well as
    /// the accepting height. Never turn a missing release into free work.
    pub fn reserve_evm_at(&mut self, raw: &[u8], genesis: crate::Hash64, source_daa: u64, accepting_daa: u64) -> io::Result<()> {
        self.reserve_evm(raw, Some((genesis, source_daa.min(accepting_daa))))?.finish().map(drop)
    }

    /// Include every candidate in source order, even duplicates, stale
    /// nonces, or rows beyond an execution gas cutoff. Only optional
    /// template selection may keep the fitted prefix on failure. The
    /// returned index is the first excluded row, never a skip count.
    pub fn reserve_evm_prefix_at<'a>(
        &mut self,
        raws: impl Iterator<Item = &'a [u8]>,
        genesis: crate::Hash64,
        source_daa: u64,
        accepting_daa: u64,
    ) -> Result<(), (usize, io::Error)> {
        for (index, raw) in raws.enumerate() {
            self.reserve_evm_at(raw, genesis, source_daa, accepting_daa).map_err(|e| (index, e))?;
        }
        Ok(())
    }

    /// Consensus and supplied templates commit all rows together.
    /// A refused stream leaves the previous reservation intact.
    pub fn reserve_evm_stream_at<'a>(
        &mut self,
        raws: impl Iterator<Item = &'a [u8]>,
        genesis: crate::Hash64,
        source_daa: u64,
        accepting_daa: u64,
    ) -> Result<(), (usize, io::Error)> {
        let mut trial = self.clone();
        trial.reserve_evm_prefix_at(raws, genesis, source_daa, accepting_daa)?;
        *self = trial;
        Ok(())
    }

    /// Execution and trace receive the immutable ordered list after
    /// source validation. Do not consult per-row outcomes or inspect
    /// historical envelopes through a table that had not fired.
    pub fn reserve_selected_evm_stream<'a>(
        &mut self,
        raws: impl Iterator<Item = &'a [u8]>,
        genesis: crate::Hash64,
        daa: u64,
    ) -> io::Result<()> {
        if super::activation::boundary(genesis).is_none_or(|from| daa < from) {
            return Ok(());
        }
        self.reserve_evm_stream_at(raws, genesis, daa, daa).map_err(|(_, e)| e)
    }

    /// Reconstruct an independent execution budget from the same raw
    /// candidates as source admission. Replaying never consumes a live
    /// reservation. Pre-activation spent no declared work.
    pub fn reserve_selected_evm(&mut self, raw: &[u8], genesis: crate::Hash64, daa: u64) -> io::Result<Option<super::Execution>> {
        if super::activation::boundary(genesis).is_none_or(|from| daa < from) {
            return Ok(None);
        }
        self.reserve_evm(raw, Some((genesis, daa))).map(Some)
    }

    fn reserve_evm(&mut self, raw: &[u8], selected: Option<(crate::Hash64, u64)>) -> io::Result<super::Execution> {
        let (cost, gas, declaration) = evm_quote(raw, selected)?;
        if let Some(limits) = declaration {
            return self.reserve(cost, limits);
        }
        // A legacy envelope can call a contract, including indirectly.
        // Do not price F003 by top-level destination, by valid lengths
        // alone or by assuming a successful call. A profile coexisting
        // with a wider legacy gas range must stay unarmed.
        let limits = super::activation::legacy_limits(cost, gas).map_err(|_| invalid())?;
        self.reserve(cost, limits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Hash64, evm::F003_VERIFY_GAS, tx::TransactionOutpoint};

    #[test]
    fn selected_profile_binds_signed_budget_to_its_genesis_and_original_clock() {
        let a = Hash64::from_u64_word(1);
        let b = Hash64::from_u64_word(2);
        check_selected_profile(None, a, 7).unwrap();
        for daa in [7, 8, u64::MAX] {
            check_selected_profile(Some((a, daa)), a, 7).unwrap();
            assert!(check_selected_profile(Some((b, daa)), a, 7).is_err());
        }
        assert!(check_selected_profile(Some((a, 6)), a, 7).is_err());
        // No approved format means that even malformed bytes are still
        // the legacy decoder's responsibility. Never infer activation.
        let mut block = Block::default();
        assert!(block.reserve_selected_evm(&[], a, 7).unwrap().is_none());
        assert!(block.reserve_evm_at(&[], a, 7, 7).is_err());
        assert_eq!(block.used(), Usage::default());
        let raw = envelope(true, 62_000, 897 + 666);
        assert_eq!(waiting_evm_units(&raw).unwrap(), Scheme::Falcon512.cost().units);
        assert!(waiting_evm_units(&[]).is_err());
        block.reserve_evm_at(&raw, a, 6, 7).unwrap();
        assert_eq!(block.used(), Scheme::Falcon512.cost());
        let wide = envelope(true, F003_VERIFY_GAS, 897 + 666);
        assert!(block.reserve_evm_at(&wide, a, 6, 7).is_err());
        assert_eq!(block.used(), Scheme::Falcon512.cost());
    }

    fn source(n: u32) -> Transaction {
        let mut bytes = native::MAGIC.to_vec();
        bytes.resize(native::MAX_WITNESS_BYTES, 0);
        let ins = (0..n)
            .map(|i| TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(1), i), bytes.clone(), 0, 2))
            .collect();
        Transaction::new(0, ins, vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![])
    }

    fn envelope(v2: bool, gas: u64, tail: usize) -> Vec<u8> {
        let mut raw = if v2 { b"LMC-EVM2".to_vec() } else { b"LMC-EVM1".to_vec() };
        raw.extend([0; 64 + 8]); // network
        if v2 {
            raw.extend([0; 12]);
        }
        raw.extend([0; 64]); // owner
        if v2 {
            raw.extend([0; 8]);
        }
        raw.extend([0; 8 + 20 + 16]); // generation, sender, nonce, expiry
        raw.push(1);
        raw.extend([0; 20 + 32]); // destination, value
        raw.extend(gas.to_be_bytes());
        raw.extend([0; 32]);
        raw.extend(3u32.to_be_bytes());
        raw.extend([4, 5, 6]);
        raw.resize(raw.len() + tail, 0);
        raw
    }

    #[test]
    fn freeze_inputs_failed_calls_and_selected_rechecks_share_the_block_unit_boundary() {
        use crate::pq_accounts::{
            FREEZE_MAGIC,
            auth_limits::{BLOCK_MAX, SignedFields, SourceTotals, recheck_exec_signature, with_source_preparation},
        };
        // Framing only. A valid preflight confers no vote, release or spend.
        let mut freeze = source(1);
        freeze.inputs[0].signature_script.truncate(native::MAGIC.len() + KEY_PAIR_BYTES + 4627);
        freeze.inputs[0].sig_op_count = 1;
        freeze.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
        freeze.payload = FREEZE_MAGIC.to_vec();
        freeze.payload.extend(1u64.to_be_bytes());
        for seat in 0..3u8 {
            freeze.payload.push(seat);
            freeze.payload.resize(freeze.payload.len() + 29_792, 0);
        }
        assert_eq!(native_static(&freeze).unwrap().units, 100);
        let outer = Scheme::Falcon512.cost();
        let inner = Scheme::SlhShake256s.cost();
        let fields = borsh::to_vec(&(inner, inner)).unwrap();
        let declared = Declaration::read(SignedFields::InternalAndF003, &fields).unwrap();
        let extra = envelope(true, F003_VERIFY_GAS - 1, 897 + 666);
        let mut legacy = Block::default();
        legacy.reserve_existing_evm(&extra).unwrap();
        let reserve = |meter: &mut Block, failed: bool| {
            for _ in 0..19 {
                meter.reserve_native(&freeze).unwrap();
            }
            for _ in 0..4 {
                let mut work = meter.reserve(outer, declared).unwrap();
                if failed {
                    work.charge(Scheme::SlhShake256s, 1, true).unwrap();
                    assert!(work.charge(Scheme::MlDsa87, 1, true).is_err());
                    assert!(work.finish().is_err());
                } else {
                    assert_eq!(work.finish().unwrap(), Usage::default());
                }
            }
        };
        let read_exec = |meter: &mut Block| {
            with_source_preparation(Some(meter), || {
                for _ in 0..4 {
                    assert!(recheck_exec_signature(|| true));
                }
            })
            .unwrap();
        };
        let mut quoted = Block::default();
        reserve(&mut quoted, false);
        let mut selected = SourceTotals::default();
        assert!(selected.include(&quoted));
        let mut rechecks = Block::default();
        read_exec(&mut rechecks);
        assert!(selected.include(&rechecks));
        assert!(!selected.include(&legacy));
        // A failed child CALL and subsequent replay must keep exactly
        // the candidate's reservation, even with spare checks and bytes.
        let exact = quoted.used().add_checked(rechecks.used()).unwrap();
        assert_eq!(exact.units, BLOCK_MAX.units);
        assert!(exact.checks + outer.checks <= BLOCK_MAX.checks);
        assert!(exact.auth_bytes + outer.auth_bytes <= BLOCK_MAX.auth_bytes);
        for failed in [true, false] {
            let mut replay = Block::default();
            reserve(&mut replay, failed);
            read_exec(&mut replay);
            assert_eq!(replay.used(), exact);
            assert!(replay.reserve_existing_evm(&extra).is_err());
            assert_eq!(replay.used(), exact);
        }
    }

    #[test]
    fn strict_stream_and_template_count_duplicate_rows_past_the_gas_prefix() {
        let genesis = Hash64::from_u64_word(31);
        let raw = envelope(true, F003_VERIFY_GAS - 1, 897 + 666);
        let row = Scheme::Falcon512.cost();
        // These identical candidates exhaust the base execution pool
        // long before the 512th authorization. No nonce filtering here.
        let rows = |n: usize| std::iter::repeat_n(raw.as_slice(), n);
        for _ in 0..2 {
            let mut block = Block::default();
            for _ in 0..8 {
                block.reserve_evm_stream_at(rows(64), genesis, 7, 10).unwrap();
            }
            assert_eq!(block.used(), row.times(512).unwrap());
            assert_eq!(block.reserve_evm_stream_at(rows(1), genesis, 9, 10).unwrap_err().0, 0);
            assert_eq!(block.used(), row.times(512).unwrap());
        }
        let mut supplied = Block::default();
        supplied.reserve_evm_stream_at(rows(510), genesis, 10, 10).unwrap();
        let mut optional = supplied.clone();
        assert_eq!(supplied.reserve_evm_stream_at(rows(3), genesis, 10, 10).unwrap_err().0, 2);
        assert_eq!(supplied.used(), row.times(510).unwrap());
        assert_eq!(optional.reserve_evm_prefix_at(rows(3), genesis, 10, 10).unwrap_err().0, 2);
        assert_eq!(optional.used(), row.times(512).unwrap());
    }

    #[test]
    fn legacy_mixed_sources_keep_the_full_selected_stream_before_execution() {
        use crate::evm::{EvmExecutionPayload, MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK};
        use crate::pq_accounts::auth_limits::BLOCK_MAX;
        let genesis = Hash64::from_u64_word(32);
        let gas = F003_VERIFY_GAS - 1;
        let pair = envelope(false, gas, 2656 + 4627 + 29792);
        let ml = envelope(false, gas, 2656 + 4627);
        let falcon = envelope(true, gas, 897 + 666);
        // Each physical source fits independently. Replayed nonce copies
        // still consume their entire reservation across source boundaries.
        let mut selected = Block::default();
        let mut replay = Block::default();
        for (raw, groups, count) in [(&pair, 12, 3), (&ml, 1, 13), (&falcon, 6, 64), (&falcon, 1, 42)] {
            let mut source = EvmExecutionPayload::default();
            source.transactions = vec![raw.clone(); count];
            assert!(source.payload_bytes().len() <= MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK);
            for _ in 0..groups {
                selected.reserve_evm_stream_at(source.transactions.iter().map(Vec::as_slice), genesis, 7, 10).unwrap();
                for row in &source.transactions {
                    replay.reserve_evm_at(row, genesis, 7, 10).unwrap();
                }
            }
        }
        let before = selected.used();
        assert_eq!(before, replay.used());
        assert_eq!(before.checks, BLOCK_MAX.checks - 1);
        let too_wide = before.add_checked(Scheme::MlDsa87.cost()).unwrap();
        assert!(too_wide.units <= BLOCK_MAX.units && too_wide.auth_bytes > BLOCK_MAX.auth_bytes);
        assert!(selected.reserve_evm_at(&ml, genesis, 9, 10).is_err());
        assert_eq!(selected.used(), before);
        let tail = [falcon.as_slice(), pair.as_slice()];
        assert_eq!(selected.reserve_evm_stream_at(tail.into_iter(), genesis, 9, 10).unwrap_err().0, 1);
        assert_eq!(selected.used(), before);
        assert_eq!(selected.reserve_evm_prefix_at(tail.into_iter(), genesis, 9, 10).unwrap_err().0, 1);
        replay.reserve_evm_at(&falcon, genesis, 9, 10).unwrap();
        assert_eq!(selected.used(), replay.used());
        assert_eq!(selected.used().checks, BLOCK_MAX.checks);
    }

    #[test]
    fn skipped_legacy_tail_stays_held_without_reinterpreting_an_old_trace() {
        let genesis = Hash64::from_u64_word(31);
        let light = envelope(true, F003_VERIFY_GAS - 1, 897 + 666);
        let held = envelope(true, F003_VERIFY_GAS, 897 + 666);
        let candidates = [light.as_slice(), held.as_slice(), light.as_slice()];
        let mut block = Block::default();
        block.reserve_selected_evm_stream(candidates.into_iter(), genesis, 11).unwrap();
        assert_eq!(block.used(), Usage::default());
        assert_eq!(block.reserve_evm_stream_at(candidates.into_iter(), genesis, 10, 11).unwrap_err().0, 1);
        assert_eq!(block.used(), Usage::default());
        assert_eq!(block.reserve_evm_prefix_at(candidates.into_iter(), genesis, 11, 11).unwrap_err().0, 1);
        assert_eq!(block.used(), Scheme::Falcon512.cost());
    }

    #[test]
    fn pool_window_follows_both_edges_without_changing_the_signed_expiry() {
        let ordinary = PoolWindow::at_cut(90, F003_VERIFY_GAS - 1, false);
        let held = PoolWindow::at_cut(90, F003_VERIFY_GAS, false);
        let signed = PoolWindow::at_cut(90, F003_VERIFY_GAS, true);
        for daa in [89, 90, 91, 89] {
            assert!(ordinary.includes(daa));
            assert_eq!(held.includes(daa), daa < 90);
            assert_eq!(signed.includes(daa), daa >= 90);
        }
        let raw = envelope(true, F003_VERIFY_GAS, 897 + 666);
        assert_eq!(PoolWindow::for_row(&raw, Hash64::from_u64_word(3)), Some(PoolWindow::Either));
    }

    #[test]
    fn pending_legacy_calls_hold_full_work_without_extending_their_signed_gas_domain() {
        for (falcon, tail) in [(false, KEY_PAIR_BYTES + 4627), (false, KEY_PAIR_BYTES + 4627 + 29792), (true, 897 + 666)] {
            for gas in [F003_VERIFY_GAS - 1, F003_VERIFY_GAS, F003_VERIFY_GAS + 1, 8 * F003_VERIFY_GAS, u64::MAX] {
                let raw = envelope(falcon, gas, tail);
                let (outer, quoted_gas) = evm_static(&raw).unwrap();
                assert_eq!(quoted_gas, gas);
                let expected = if gas < F003_VERIFY_GAS { outer.units } else { super::super::TX_MAX.units };
                assert_eq!(waiting_evm_units(&raw).unwrap(), expected);
                // A local hold is not a signed declaration. Historical
                // execution still sees the exact original transaction.
                assert_eq!(evm_static_at(&raw, Hash64::from_u64_word(3), 41).unwrap(), (outer, gas));
            }
        }
    }

    #[test]
    fn falcon_legacy_pre_sign_quote_tracks_the_source_boundary_without_arming_any_genesis() {
        let genesis = Hash64::from_u64_word(91);
        for gas in [F003_VERIFY_GAS - 1, F003_VERIFY_GAS, crate::evm::MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK] {
            let raw = envelope(true, gas, 897 + 666);
            assert!(check_legacy_falcon_call(genesis, u64::MAX, gas).is_ok());
            let cost = Scheme::Falcon512.cost();
            assert!(selected_legacy_limits(cost, gas, 49, Some(50)).is_ok());
            let quoted = selected_legacy_limits(cost, gas, 50, Some(50));
            assert_eq!(quoted.is_ok(), gas < F003_VERIFY_GAS);
            assert_eq!(quoted.is_ok(), Block::default().reserve_evm_at(&raw, genesis, 50, 51).is_ok());
        }
    }

    #[test]
    fn legacy_checks_keep_the_original_gas_domain_until_activation_and_refuse_unbounded_coexistence() {
        let genesis = Hash64::from_u64_word(123);
        for (falcon, len) in [(false, KEY_PAIR_BYTES + 4627), (false, KEY_PAIR_BYTES + 4627 + 29792), (true, 897 + 666)] {
            for gas in [F003_VERIFY_GAS - 1, F003_VERIFY_GAS, 8 * F003_VERIFY_GAS, 9 * F003_VERIFY_GAS,
                crate::evm::MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK] {
                let raw = envelope(falcon, gas, len);
                let (static_cost, _) = evm_static(&raw).unwrap();
                assert_eq!(evm_static_at(&raw, genesis, u64::MAX).unwrap(), (static_cost, gas));
                let mut block = Block::default();
                assert!(block.reserve_selected_evm(&raw, genesis, u64::MAX).unwrap().is_none());
                assert_eq!(block.used(), Usage::default());
                // Only the caller that has already selected the new table
                // enforces coexistence. No D field is added to old bytes.
                assert_eq!(block.reserve_evm_at(&raw, genesis, 11, 12).is_ok(), gas < F003_VERIFY_GAS);
                assert_eq!(block.used(), if gas < F003_VERIFY_GAS { static_cost } else { Usage::default() });
            }
        }
    }

    #[test]
    fn v1_and_v2_have_distinct_static_costs_and_no_trailing_dynamic_fields() {
        for (v2, bytes, expected) in [
            (false, KEY_PAIR_BYTES + 4627, Scheme::MlDsa87.cost()),
            (false, KEY_PAIR_BYTES + 4627 + 29792, dual()),
            (true, 897 + 666, Scheme::Falcon512.cost()),
        ] {
            let mut raw = envelope(v2, 61000, bytes);
            assert_eq!(evm_static(&raw).unwrap(), (expected, 61000));
            assert!(evm_static(&raw[..raw.len() - 1]).is_err());
            raw.extend([0; 48]);
            assert!(evm_static(&raw).is_err());
        }
    }

    #[test]
    fn p2_reopens_share_one_trigger_limit_even_with_spare_block_capacity() {
        let trigger = source(1);
        let mut block = Block::default();
        block.reserve_native(&trigger).unwrap();
        let input = block.used();
        let per_member = crate::palw_gc2::panel_v2::ENROLLMENT_CHECKS_V2;
        // One dual input and five reopened enrollments exceed the byte
        // ceiling even though the checks and verification units fit.
        assert!(block.reserve_ml_recheck(&trigger, 5 * per_member).is_err());
        assert_eq!(block.used(), input);
        block.reserve_ml_recheck(&trigger, 4 * per_member).unwrap();
        assert_eq!(block.used(), input.add_checked(Scheme::MlDsa87.cost().times(12).unwrap()).unwrap());
    }

    #[test]
    fn court_rereads_share_the_trigger_limit_and_the_full_selected_prefix() {
        let trigger = source(3);
        let mut block = Block::default();
        block.reserve_native(&trigger).unwrap();
        let input = block.used();
        // Two extra ML-DSA-87 messages fit after three legacy dual inputs.
        // A third cannot be split into another transaction's budget.
        assert!(block.reserve_court_recheck(&trigger, 3).is_err());
        assert_eq!(block.used(), input);
        block.reserve_court_recheck(&trigger, 2).unwrap();
        let expected = input.add_checked(Scheme::MlDsa87.cost().times(2).unwrap()).unwrap();
        assert_eq!(block.used(), expected);
        assert!(block.reserve_court_recheck(&trigger, u64::MAX).is_err());
        assert_eq!(block.used(), expected);
    }

    #[test]
    fn inputs_and_body_share_counters_and_replay_cannot_refund_duplicate_keys() {
        let tx = source(3);
        let raw = envelope(true, 62000, 897 + 666);
        let overflow = envelope(true, F003_VERIFY_GAS, 897 + 666);
        let dual_input = &tx.inputs[0];
        assert!(registered_input(dual_input, false).is_err());
        assert_eq!(registered_input(dual_input, true).unwrap(), dual());
        let mut changed = tx.clone();
        changed.inputs[1].signature_script.pop();
        assert!(native_static(&changed).is_err());
        assert!(native_static(&source(4)).is_err());
        let repeat = |tx: &Transaction| {
            let mut m = Block::default();
            for _ in 0..18 {
                m.reserve_native(tx).unwrap();
            }
            let before = m.used();
            assert_eq!(before, dual().times(54).unwrap());
            assert!(m.reserve_native(tx).is_err());
            assert!(m.reserve_existing_evm(&overflow).is_err());
            assert_eq!(m.used(), before);
            m.reserve_existing_evm(&raw).unwrap();
            assert_eq!(m.used(), before.add_checked(Scheme::Falcon512.cost()).unwrap());
            m.used()
        };
        let reopened = borsh::from_slice::<Transaction>(&borsh::to_vec(&tx).unwrap()).unwrap();
        assert_eq!(repeat(&tx), repeat(&reopened));
    }

    #[test]
    fn panel_and_native_share_one_transaction_limit() {
        use crate::palw_tb1::panel_reply_carrier::{PANEL_REPLY_KEY_BYTES, PANEL_REPLY_SIGNATURE_BYTES, TAG};
        let mut tx = source(1);
        tx.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
        tx.payload = TAG.to_vec();
        let stride = PANEL_REPLY_KEY_BYTES + PANEL_REPLY_SIGNATURE_BYTES;
        tx.payload.resize(TAG.len() + 13 * stride, 0);
        assert_eq!(native_static(&tx).unwrap().auth_bytes, 130922);
        tx.payload.resize(TAG.len() + 14 * stride, 0);
        assert!(native_static(&tx).is_err());
        tx.inputs.clear();
        assert_eq!(native_static(&tx).unwrap().checks, 14);
        tx.payload.pop();
        assert!(native_static(&tx).is_err());
    }

    fn market_source(n: u32) -> Transaction {
        let mut tx = source(n);
        tx.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
        for input in &mut tx.inputs {
            input.sig_op_count = 1;
            let bytes = &mut input.signature_script;
            bytes.clear();
            for len in [4628u16, 2592] {
                bytes.push(0x4d);
                bytes.extend(len.to_le_bytes());
                bytes.resize(bytes.len() + len as usize, 0);
            }
            bytes[3 + 4627] = crate::hashing::sighash_type::SIG_HASH_ALL.to_u8();
        }
        tx
    }

    fn schedule_source(tx_policy: bool) -> Transaction {
        use crate::palw_state_v2::exec_carrier::control::ReserveOpening;
        use crate::palw_unified_carrier_and_eligibility_v1::schedule::{ExecPurpose, ScheduleFreeze, allocation};
        let h = Hash64::from_u64_word;
        let allocation_policy = if tx_policy { allocation::tx_policy_id(100, true).unwrap() } else { allocation::rank_pair_policy_id() };
        let freeze = ScheduleFreeze {
            network: h(1), carrier_network: [2; 32], policy_generation: 1, generation: 2, round: 3,
            roster: h(4), purpose_domain: h(5), credit_set: h(6), reservation: h(7), allocation_policy,
            first_slot: 14, end_slot_exclusive: 24,
        };
        let mut tx = market_source(1);
        tx.payload = ReserveOpening::new(freeze, [(h(8), ExecPurpose::Transactions)].into()).payload().unwrap();
        tx
    }

    #[test]
    fn both_schedule_openings_and_terminal_controls_price_only_the_funding_script() {
        use crate::palw_state_v2::exec_carrier::control::{RESERVE, RESERVE_V2, terminal_payload};
        let h = Hash64::from_u64_word;
        for version in [false, true] {
            let mut tx = schedule_source(version);
            assert_eq!(native_static(&tx).unwrap(), Scheme::MlDsa87.cost());
            tx.payload[..8].copy_from_slice(if version { RESERVE } else { RESERVE_V2 });
            assert!(native_static(&tx).is_err());
            tx.payload[..8].copy_from_slice(if version { RESERVE_V2 } else { RESERVE });
            tx.payload.pop();
            assert!(native_static(&tx).is_err());
            for held in [None, Some(h(3))] {
                tx.payload = terminal_payload(version, h(1), 1, h(2), held).unwrap();
                assert_eq!(native_static(&tx).unwrap(), Scheme::MlDsa87.cost());
                tx.payload.push(0);
                assert!(native_static(&tx).is_err());
            }
        }
    }

    #[test]
    fn schedule_opening_preview_and_paid_replay_count_the_same_payer_before_any_signature_retry() {
        use crate::pq_accounts::auth_limits::{ChunkBudget, rechecks::signatures, with_schedule_opening_preview};
        for version in [false, true] {
            let tx = schedule_source(version);
            let mut paid = Block::default();
            paid.reserve_native(&tx).unwrap();
            // Four seats need four pairs. Failed earlier copies still cost
            // a pair, so five retransmissions cannot fit with the input.
            for reads in [8, 16, 17, 18] {
                let walk = || {
                    for _ in 0..reads / 2 {
                        signatures(2)?;
                    }
                    signatures(reads % 2)
                };
                for _ in 0..2 {
                    let preview = with_schedule_opening_preview(Some(Block::default()), &tx.payload, walk);
                    let replay = ChunkBudget::new(paid.clone());
                    let actual = replay.schedule_control_preparation(&tx, walk);
                    assert_eq!(preview.is_ok(), reads <= 17);
                    assert_eq!(preview.is_ok(), actual.is_ok());
                    if reads <= 17 {
                        preview.unwrap().unwrap();
                        actual.unwrap().unwrap();
                        assert_eq!(replay.into_meter().used(), Scheme::MlDsa87.cost().times(1 + reads as u64).unwrap());
                    } else {
                        assert_eq!(replay.into_meter().used(), paid.used());
                    }
                }
                with_schedule_opening_preview(None, &tx.payload, walk).unwrap().unwrap();
            }
            let truncated = &tx.payload[..tx.payload.len() - 1];
            assert!(with_schedule_opening_preview(Some(Block::default()), truncated, || panic!("malformed opening")).is_err());
        }
    }

    #[test]
    fn paid_schedule_replays_charge_stale_attempts_and_keep_the_input_in_the_operation_limit() {
        use crate::pq_accounts::auth_limits::{BLOCK_MAX, ChunkBudget, TX_MAX, rechecks::signatures};
        let tx = schedule_source(true);
        let unit = Scheme::MlDsa87.cost();
        let mut prefix = Block::default();
        prefix.reserve_native(&tx).unwrap();
        for _ in 0..2 {
            let meter = ChunkBudget::new(prefix.clone());
            // No backing checks if the anchor is unavailable.
            meter.schedule_control_preparation(&tx, || ()).unwrap();
            let stale = meter.schedule_control_preparation(&tx, || {
                for _ in 0..4 {
                    signatures(2).unwrap();
                }
                false
            }).unwrap();
            assert!(!stale);
            assert_eq!(meter.into_meter().used(), unit.times(9).unwrap());
        }
        let max = TX_MAX.auth_bytes / unit.auth_bytes;
        let meter = ChunkBudget::new(prefix.clone());
        meter.schedule_control_preparation(&tx, || signatures((max - 1) as usize)).unwrap().unwrap();
        assert_eq!(meter.into_meter().used(), unit.times(max).unwrap());
        let meter = ChunkBudget::new(prefix.clone());
        assert!(meter.schedule_control_preparation(&tx, || signatures(max as usize).is_ok()).is_err());
        assert_eq!(meter.into_meter().used(), prefix.used());
        for _ in 1..BLOCK_MAX.auth_bytes / unit.auth_bytes - 1 {
            prefix.reserve_native(&tx).unwrap();
        }
        let meter = ChunkBudget::new(prefix.clone());
        assert!(meter.schedule_control_preparation(&tx, || signatures(2).is_ok()).is_err());
        assert_eq!(meter.into_meter().used(), prefix.used());
    }

    #[test]
    fn legacy_escrow_relay_keeps_both_scripts_and_the_exact_first_outpoint_on_replay() {
        use crate::palw_funded_escrow_v1::{PalwEscrowSpendPathV1 as Path, palw_escrow_relay_template_payload_v1};
        let mut tx = market_source(2);
        tx.subnetwork_id = SUBNETWORK_ID_NATIVE;
        tx.inputs[0].previous_outpoint.index = 0x1234;
        let cost = Scheme::MlDsa87.cost().times(2).unwrap();
        assert_eq!(native_static(&tx).unwrap(), cost);
        for path in [Path::Settlement, Path::PayerReturnAfterHardDeadline] {
            tx.payload = palw_escrow_relay_template_payload_v1(Hash64::from_u64_word(9), tx.inputs[0].previous_outpoint, path);
            tx.finalize();
            assert_eq!(native_static(&tx).unwrap(), cost);
            let replay = borsh::from_slice::<Transaction>(&borsh::to_vec(&tx).unwrap()).unwrap();
            let mut block = Block::default();
            block.reserve_native(&replay).unwrap();
            assert_eq!(block.used(), cost);
            let mut bad = replay.clone();
            bad.inputs.swap(0, 1);
            assert!(block.reserve_native(&bad).is_err());
            bad.inputs[0] = replay.inputs[0].clone();
            assert!(block.reserve_native(&bad).is_err());
            bad = replay.clone();
            bad.inputs[1].signature_script.pop();
            assert!(block.reserve_native(&bad).is_err());
            for pos in [0, 4 + 64, 4 + 128, replay.payload.len() - 1] {
                bad = replay.clone();
                bad.payload[pos] ^= 1;
                assert!(block.reserve_native(&bad).is_err());
            }
            bad = replay;
            bad.payload.push(0);
            assert!(block.reserve_native(&bad).is_err());
            bad.payload.truncate(bad.payload.len() - 2);
            assert!(block.reserve_native(&bad).is_err());
            assert_eq!(block.used(), cost);
        }
    }

    #[test]
    fn market_rechecks_are_separate_from_script_and_never_discounted() {
        use crate::palw_state_v2::moe3_order::{Order, Side};
        let h = Hash64::from_u64_word(8);
        let mut tx = market_source(2);
        let mut block = Block::default();
        for (i, side) in [
            Side::Sell { atoms: 1, min_net: 2 },
            Side::ClaimLegacy,
            Side::Approve { spender: h, atoms: 1, nonce: 1 },
            Side::Cancel { period: 1, target: h, nonce: 2 },
        ]
        .into_iter()
        .enumerate()
        {
            tx.payload = Order { genesis: h, model: h, bond: None, deadline: 12, side }.payload();
            block.reserve_native(&tx).unwrap();
            let prefix = Scheme::MlDsa87.cost().times(3 * (i as u64 + 1)).unwrap();
            assert_eq!(block.used(), prefix);
            tx.payload.push(0);
            assert!(block.reserve_native(&tx).is_err());
            assert_eq!(block.used(), prefix);
            tx.payload.pop();
        }
        tx.inputs[0].signature_script[3 + 4627] = 0;
        assert!(native_static(&tx).is_err());
        tx.inputs.clear();
        assert!(native_static(&tx).is_err());
    }

    #[test]
    fn lock_rechecks_require_two_distinct_all_payers() {
        use crate::{
            market_external_v1::Request,
            tx::{ScriptPublicKey, TransactionOutput},
        };
        let mut tx = market_source(2);
        let h = Hash64::from_u64_word(2);
        tx.payload = Request {
            network: h,
            genesis: h,
            owner: h,
            asset: h,
            amount: 1,
            destination: h,
            nonce: 0,
            source: Request::source_id(&tx.inputs[0].previous_outpoint),
            policy: h,
        }
        .payload()
        .unwrap();
        tx.outputs.push(TransactionOutput::new(1, ScriptPublicKey::default()));
        assert_eq!(native_static(&tx).unwrap(), Scheme::MlDsa87.cost().times(4).unwrap());
        let first = tx.inputs[0].previous_outpoint.clone();
        tx.inputs[1].previous_outpoint = first;
        assert!(native_static(&tx).is_err());
        tx.inputs[1].previous_outpoint.index = 1;
        tx.inputs[1].signature_script[3 + 4627] = 0;
        assert!(native_static(&tx).is_err());
        tx.inputs.pop();
        assert!(native_static(&tx).is_err());
    }

    #[test]
    fn model_pause_and_resume_keep_the_all_payer_distinct_from_registration() {
        use crate::palw_model_pause_v1::{ModelPauseActionV1, ModelPauseIntentV1, carrier::Control};
        let h = Hash64::from_u64_word;
        let mut op = Control {
            network: h(1), policy: h(2),
            intent: ModelPauseIntentV1 { class: h(3), artifact_root: h(4), expected_generation: 1, action: ModelPauseActionV1::Pause },
            predecessor: h(5), burn: 1, maximum_burn: 2, deadline_exclusive: 17,
        };
        let mut tx = market_source(2);
        tx.payload = op.payload(&[]);
        assert_eq!(native_static(&tx).unwrap(), Scheme::MlDsa87.cost().times(3).unwrap());
        op.intent.action = ModelPauseActionV1::Resume;
        tx.payload = op.payload(&[0; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN]);
        assert_eq!(native_static(&tx).unwrap(), Scheme::MlDsa87.cost().times(4).unwrap());
        tx.inputs[0].signature_script[3 + 4627] = 0;
        assert!(native_static(&tx).is_err());
        tx.inputs.clear();
        assert!(native_static(&tx).is_err());
    }

    #[test]
    fn retained_input_prices_use_the_same_script_and_sigop_extent_as_the_live_transaction() {
        let mut registered = source(1);
        let dual_input = registered.inputs[0].clone();
        let input = &mut registered.inputs[0];
        input.signature_script.truncate(native::MAGIC.len() + KEY_PAIR_BYTES + 4627);
        input.sig_op_count = 1;
        let ordinary = market_source(1);
        assert!(native::is_dual_witness(&dual_input));
        for (input, price) in [(&dual_input, dual()), (&*input, Scheme::MlDsa87.cost()), (&ordinary.inputs[0], Scheme::MlDsa87.cost())] {
            let bytes = input.signature_script.as_slice();
            let ops = input.sig_op_count;
            assert_eq!(native_input_shape(bytes, ops).unwrap(), price);
            assert_eq!(native_input(input).unwrap(), price);
            assert!(native_input_shape(bytes, 3 - ops).is_err());
            assert!(native_input_shape(&bytes[..bytes.len() - 1], ops).is_err());
        }
    }

    #[test]
    fn tx09_lock_and_payment_charge_both_independent_all_rechecks_on_every_pass() {
        use crate::{
            market_external_v2::{Payout, Prefix, Request},
            tx::{ScriptPublicKey, TransactionOutput},
        };
        let h = Hash64::from_u64_word;
        let mut tx = market_source(2);
        let request = Request {
            network: h(1), genesis: h(2), owner: h(3), asset: h(4), amount: 9, destination: h(5), nonce: 7,
            source: Request::source_id(&tx.inputs[0].previous_outpoint), policy: h(6),
        };
        let pay = Payout {
            policy: request.policy, source: request.source, request: request.id().unwrap(),
            prefix: Prefix { block: h(7), root: h(8) },
        };
        tx.outputs.push(TransactionOutput::new(9, ScriptPublicKey::default()));
        let mut block = Block::default();
        for payload in [request.payload().unwrap(), pay.payload().unwrap()] {
            tx.payload = payload;
            assert_eq!(native_static(&tx).unwrap(), Scheme::MlDsa87.cost().times(4).unwrap());
            block.reserve_native(&tx).unwrap();
            let used = block.used();
            for i in 0..2 {
                let mut bad = tx.clone();
                bad.inputs[i].signature_script[3 + 4627] = 0;
                assert!(block.reserve_native(&bad).is_err());
            }
            let mut wrong = tx.clone();
            wrong.inputs[0].previous_outpoint.index = 2;
            assert!(block.reserve_native(&wrong).is_err());
            wrong = tx.clone();
            wrong.payload.push(0);
            assert!(block.reserve_native(&wrong).is_err());
            wrong = tx.clone();
            wrong.inputs.pop();
            assert!(block.reserve_native(&wrong).is_err());
            assert_eq!(block.used(), used);
        }
        assert_eq!(block.used(), Scheme::MlDsa87.cost().times(8).unwrap());
    }

    #[test]
    fn script_and_authority_are_charged_even_for_identical_inputs() {
        let mut tx = source(2);
        tx.payload = misaka_pq_auth::account::COMMAND_MAGIC.to_vec();
        tx.payload.resize(8 + 66 + native::MAX_WITNESS_BYTES - native::MAGIC.len(), 0);
        tx.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
        assert_eq!(native_static(&tx).unwrap(), dual().times(3).unwrap());
        let mut ordinary = vec![];
        for n in [4628u16, 2592] {
            ordinary.push(0x4d);
            ordinary.extend(n.to_le_bytes());
            ordinary.resize(ordinary.len() + n as usize, 0);
        }
        tx.inputs[0].sig_op_count = 1;
        tx.inputs[0].signature_script = ordinary;
        assert_eq!(native_static(&tx).unwrap(), dual().times(2).unwrap().add_checked(Scheme::MlDsa87.cost()).unwrap());
        tx.inputs[0].signature_script.push(0);
        assert!(native_static(&tx).is_err());
    }
}
