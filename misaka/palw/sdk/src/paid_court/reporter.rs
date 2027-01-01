//! RFC-0012 §10, RFC-0017 §7. A reservation, an award, a queued tranche and
//! a confirmed payment are distinct facts. Read only keyed selected receipts.
use super::{Hash64, PalwChainStateV2, Params, Value, invalid, io, json, palw_network_domain_v2_for};
use kaspa_consensus_core::{
    palw_bond_budget_v1::PalwBudgetOriginV1,
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{
        PALW_REPORTER_COMMIT_MLDSA87_CONTEXT, PalwBondKeyV2, PalwConsensusObjectV2, palw_reporter_commit_message_v1,
        palw_reporter_commit_object_v1, palw_reporter_commitment_v1, palw_reporter_filing_read_v1,
    },
    palw_vesting_v1::palw_reporter_payout_key_v1,
};

fn balances(debit: u64, reserve: u64, initial_burn: u64, pending: u64, awarded: u64, expired: u64, payee: bool) -> io::Result<u64> {
    if reserve.checked_add(initial_burn) != Some(debit)
        || pending.checked_add(awarded).and_then(|x| x.checked_add(expired)) != Some(reserve)
        || payee != (awarded != 0)
        || [pending, awarded, expired].iter().filter(|v| **v != 0).count() > 1
    {
        return Err(invalid("inconsistent finder and burn receipts"));
    }
    initial_burn.checked_add(expired).ok_or_else(|| invalid("Court burn overflow"))
}

/// A later tranche is addressed by the cumulative amount queued before it.
/// A missing receipt is unknown, never evidence of full payment.
pub fn distribution(state: &PalwChainStateV2, claim: Hash64, offence: Hash64, progress: u64) -> io::Result<Value> {
    let receipt = state.qf1_bmr1_recovery(offence).ok_or_else(|| invalid("missing selected Court recovery"))?;
    let used = state.consumed_offence(&offence).ok_or_else(|| invalid("missing selected offence"))?;
    let pending = state.reward_pending(&offence);
    if receipt.claim != claim
        || used.claim_id != claim
        || used.accused != receipt.funding.0
        || used.collected != receipt.principal_debit
        || receipt.principal_debit > receipt.cap
        || pending.is_some_and(|p| {
            p.amount == 0 || p.reveal_until <= used.accepted_daa || (p.accepts_reveals() && p.evidence_id != receipt.evidence)
        })
    {
        return Err(invalid("Court reward does not belong to this debit"));
    }
    let held = pending.map_or(0, |p| p.amount);
    let burn = balances(
        used.collected,
        receipt.finder_reserve,
        receipt.initial_burn,
        held,
        receipt.awarded,
        receipt.terminal_burn,
        receipt.finder_output.is_some(),
    )?;
    let queue = palw_reporter_payout_key_v1(&offence);
    let vesting = state.reporter_reward(&offence);
    let cash = state.pending_payout(&queue);
    if vesting.is_some() && cash.is_some()
        || vesting.or(cash).is_some_and(|v| v.amount != receipt.awarded || Some(v.payload) != receipt.finder_output)
    {
        return Err(invalid("unmatched reporter payout"));
    }
    let mut tranche = None;
    let mut binding = None;
    if let Some((entry, debt)) = state.qf1_reporter_income(offence) {
        if entry.maximum != held.max(receipt.awarded)
            || receipt.finder_output.is_some_and(|p| p != entry.payload)
            || entry.paid_daa.is_some() && (cash.is_some() || vesting.is_some())
        {
            return Err(invalid("reporter income differs from frozen award"));
        }
        if let Some(debt) = debt {
            if debt.origin != PalwBudgetOriginV1::DeferredReporterIncome
                || Some(debt.bond) != entry.recipient
                || debt.reserved.reward_sompi != receipt.awarded
                || debt.consumed.reward_sompi > receipt.awarded
                || cash.is_some()
                || vesting.is_some()
            {
                return Err(invalid("reporter tranche entitlement differs"));
            }
        }
        binding = Some(json!({"recipient":entry.recipient.map(|v|v.0),"payout":entry.payload,"awardedDaa":entry.awarded_daa,
            "legacyPaidDaa":entry.paid_daa,"deferredSompi":debt.map(|d|d.reserved.reward_sompi-d.consumed.reward_sompi),
            "cumulativeQueuedSompi":debt.map(|d|d.consumed.reward_sompi)}));
        if let Some(bond) = entry.recipient {
            let id = PalwChainStateV2::qf1_reporter_tranche_key(offence, progress);
            if let Some(row) = state.bond_budget_native_queue_income_v1(id, &bond) {
                let amount = row.consumed.reward_sompi;
                let next = progress.checked_add(amount).ok_or_else(|| invalid("reporter payment overflow"))?;
                let queued = state.pending_payout(&id);
                if row.origin != PalwBudgetOriginV1::NativeIncomeQueued
                    || row.bond != bond
                    || amount == 0
                    || row.reserved.reward_sompi != amount
                    || next > receipt.awarded
                    || row.live != queued.is_some()
                    || queued.is_some_and(|p| p.amount != amount || p.payload != entry.payload)
                {
                    return Err(invalid("reporter tranche differs from its queue"));
                }
                tranche = Some(json!({"key":id,"priorQueuedSompi":progress,"nextQueuedSompi":next,"amountSompi":amount,
                    "queuedDaa":row.accepted_daa, "status":if row.live {"queued"} else {"paymentConfirmed"}}));
            }
        }
    }
    Ok(json!({
        "claim":claim,"offence":offence,"decisionBlock":receipt.decision,"acceptedDaa":used.accepted_daa,
        "debitSompi":used.collected,"reservedSompi":held,"awardedSompi":receipt.awarded,
        "initialBurnSompi":receipt.initial_burn,"expiredBurnSompi":receipt.terminal_burn,"totalBurnSompi":burn,
        "payee":receipt.finder_output,"revealUntilInclusiveDaa":pending.map(|p|p.reveal_until),
        "acceptsReveals":pending.is_some_and(|p|p.accepts_reveals()),"best":pending.and_then(|p|p.best).map(|b|
            json!({"reporter":b.reporter.0,"commitment":b.commitment,"committedDaa":b.committed_daa,"payout":b.payload})),
        "vestingSompi":vesting.map(|p|p.amount),"queuedSompi":cash.map(|p|p.amount),"binding":binding,"tranche":tranche
    }))
}

fn enabled(params: &Params, state: &PalwChainStateV2, daa: u64) -> io::Result<()> {
    if !params.palw_rcore_plus_active_at(daa)
        || state.last_point().is_none_or(|p| p.daa_score > daa)
        || !matches!(&params.palw_consensus_mode, PalwConsensusMode::ConsensusV2(b) if b.state.rcore_plus_active_at(daa))
    {
        return Err(invalid("reporter contract is unavailable at this inclusion clock"));
    }
    Ok(())
}

/// Repeat the checks possible from a saved object, even after restart.
/// Opaque commitments never disclose an offence or its evidence here.
pub fn preflight_object(params: &Params, state: &PalwChainStateV2, daa: u64, object: &PalwConsensusObjectV2) -> io::Result<()> {
    use kaspa_consensus_core::palw_constraint_stream_carriage_v1::palw_staged_verify_mldsa87_v1;
    enabled(params, state, daa)?;
    match object {
        PalwConsensusObjectV2::ReporterCommitted { commitment, reporter, signature } => {
            let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
                return Err(invalid("missing consensus profile"));
            };
            let bond = state.bond(reporter).ok_or_else(|| invalid("missing registered reporter"))?;
            let read = palw_reporter_filing_read_v1(state, &bundle.state, daa, &Hash64::default(), commitment, reporter);
            let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
            let msg = palw_reporter_commit_message_v1(&domain, commitment, reporter);
            if !read.reporter_may_commit
                || read.committed_daa.is_some()
                || *commitment == Hash64::default()
                || !palw_staged_verify_mldsa87_v1(&bond.pubkey, &msg, signature, PALW_REPORTER_COMMIT_MLDSA87_CONTEXT)
            {
                return Err(invalid("commitment is already rooted or fails current reporter admission"));
            }
        }
        PalwConsensusObjectV2::ReporterRevealed { offence_key, reporter, salt } => {
            let pending = state.reward_pending(offence_key).ok_or_else(|| invalid("missing pending reporter reward"))?;
            if !pending.accepts_reveals() || daa > pending.reveal_until {
                return Err(invalid("reward is named or reveal period closed"));
            }
            if state.qf1_bmr1_recovery(*offence_key).is_some() && !state.qf1_reporter_can_reveal(*offence_key, *reporter, salt, daa)? {
                return Err(invalid("opening does not match selected filing and responsibility"));
            }
        }
        _ => return Err(invalid("not a reporter commitment or reveal")),
    }
    Ok(())
}

/// Build only the opening of the previously signed reporter commitment. The
/// consumed offence pins the evidence, payee and original filing time.
pub fn reveal(
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
    claim: Hash64,
    offence: Hash64,
    reporter: PalwBondKeyV2,
    salt: [u8; 32],
) -> io::Result<PalwConsensusObjectV2> {
    enabled(params, state, daa)?;
    if state.qf1_bmr1_recovery(offence).is_none_or(|r| r.claim != claim)
        || !state.qf1_reporter_can_reveal(offence, reporter, &salt, daa)?
    {
        return Err(invalid("no eligible prior commitment for this conviction and reporter"));
    }
    Ok(PalwConsensusObjectV2::ReporterRevealed { offence_key: offence, reporter, salt })
}

/// Bind a prepared disclosure to a reporter. The caller supplies a signature
/// only after reviewing this message. Never sign or load a private key here.
pub struct Commitment {
    pub commitment: Hash64,
    pub message: Vec<u8>,
    pub committed_daa: Option<u64>,
    pub may_commit: bool,
    domain: Hash64,
    offence: Hash64,
    evidence: Hash64,
    reporter: PalwBondKeyV2,
    key: Vec<u8>,
}

fn prepare(
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
    offence: Hash64,
    evidence: Hash64,
    reporter: PalwBondKeyV2,
    salt: &[u8; 32],
) -> io::Result<Commitment> {
    enabled(params, state, daa)?;
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err(invalid("missing consensus profile")) };
    let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let commitment = palw_reporter_commitment_v1(&offence, &evidence, &reporter, salt);
    let read = palw_reporter_filing_read_v1(state, &bundle.state, daa, &offence, &commitment, &reporter);
    if read.consumed.is_some() || offence == Hash64::default() || evidence == Hash64::default() || commitment == Hash64::default() {
        return Err(invalid("invalid or already consumed offence"));
    }
    let key = state.bond(&reporter).ok_or_else(|| invalid("unknown reporter bond"))?.pubkey.to_vec();
    Ok(Commitment {
        commitment,
        message: palw_reporter_commit_message_v1(&domain, &commitment, &reporter),
        committed_daa: read.committed_daa,
        may_commit: read.reporter_may_commit && read.committed_daa.is_none(),
        domain,
        offence,
        evidence,
        reporter,
        key,
    })
}

/// The disclosure stays local until the ordinary Court filing. For direct
/// terminal evidence use the selected Original and close, not a caller hash.
pub enum Disclosure<'a> {
    Minimal(&'a [u8]),
    /// The unfunded First payload from Filing::payload and the complete
    /// local witness. No grant, input or payee can be substituted here.
    Gc2First {
        reservation: Hash64,
        first: &'a [u8],
        witness: &'a [u8],
        inputs: kaspa_consensus_core::palw_gc2::court_v3::accepted::FilingInputs<'a>,
    },
    Terminal {
        packet: &'a [u8],
        original: &'a kaspa_consensus_core::block::Block,
        close: &'a kaspa_consensus_core::block::Block,
    },
}

pub fn commitments(
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
    claim: Hash64,
    reporter: PalwBondKeyV2,
    salt: &[u8; 32],
    source: Disclosure<'_>,
) -> io::Result<Vec<Commitment>> {
    use kaspa_consensus_core::{palw_minimal_review_v1::court::WorkFactsCaseV1, palw_tb1::qf1_terminal_carrier::Qf1TerminalCarrier};
    enabled(params, state, daa)?;
    let targets = match source {
        Disclosure::Minimal(bytes) => {
            if WorkFactsCaseV1::decode(bytes)?.claim != claim {
                return Err(invalid("work facts name another Claim"));
            }
            state.minimal_work_reporter_targets(bytes, Some(reporter))?
        }
        Disclosure::Gc2First { reservation, first, witness, inputs } => {
            let chain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
            state.gc2_filing_reporter_targets_v3(chain, claim, reservation, daa, reporter, first, witness, inputs)?
        }
        Disclosure::Terminal { packet, original, close } => {
            let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
            let pair =
                Qf1TerminalCarrier::checked_history_filing(domain.as_bytes(), state, claim, original, close, packet, params, daa)
                    .map_err(invalid)?
                    .ok_or_else(|| invalid("no eligible direct Court filing"))?;
            if pair[0].as_slice() != packet {
                return Err(invalid("Court packet is not the selected direct disclosure"));
            }
            state.qf1_reporter_terminal_offences(claim, packet, reporter)?
        }
    };
    targets.into_iter().map(|(offence, evidence)| prepare(params, state, daa, offence, evidence, reporter, salt)).collect()
}

impl Commitment {
    pub fn offence(&self) -> Hash64 {
        self.offence
    }
    pub fn evidence(&self) -> Hash64 {
        self.evidence
    }

    pub fn with_signature(&self, salt: &[u8; 32], signature: &[u8]) -> io::Result<PalwConsensusObjectV2> {
        use kaspa_consensus_core::palw_constraint_stream_carriage_v1::palw_staged_verify_mldsa87_v1;
        if !self.may_commit || self.committed_daa.is_some() {
            return Err(invalid("reporter commitment unavailable or already rooted"));
        }
        let (id, object) =
            palw_reporter_commit_object_v1(&self.domain, &self.offence, &self.evidence, self.reporter, salt, |message, context| {
                (message == self.message.as_slice()
                    && context == PALW_REPORTER_COMMIT_MLDSA87_CONTEXT
                    && palw_staged_verify_mldsa87_v1(&self.key, message, signature, context))
                .then(|| signature.to_vec())
            })
            .ok_or_else(|| invalid("reporter signature does not match the selected key or message"))?;
        if id != self.commitment {
            return Err(invalid("commitment changed"));
        }
        Ok(object)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finder_balance_distinguishes_pending_legacy_award_and_expiry() {
        assert_eq!(balances(101, 40, 61, 40, 0, 0, false).unwrap(), 61);
        assert_eq!(balances(101, 49, 52, 0, 49, 0, true).unwrap(), 52);
        assert_eq!(balances(101, 40, 61, 0, 0, 40, false).unwrap(), 101);
        assert_eq!(balances(0, 0, 0, 0, 0, 0, false).unwrap(), 0);
        assert!(balances(100, 40, 60, 40, 40, 0, true).is_err());
        assert!(balances(100, 40, 60, 0, 40, 0, false).is_err());
        assert!(balances(u64::MAX, u64::MAX, 1, 0, u64::MAX, 0, true).is_err());
    }
}
