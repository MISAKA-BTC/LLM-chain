//! RFC-0001 §11.7.2 for Assignment and Manifest archive reads. Only
//! inspect shapes and selected original material here. Full script and
//! purpose verification remain in the native archive reader and fold.
use super::{
    AuthBlock, PalwChainStateV2, RuleError, SUBNETWORK_ID_PALW_LIFECYCLE, Transaction, TxRuleError, VirtualStateProcessor, unavailable,
};
use crate::model::stores::headers::HeaderStoreReader;
use kaspa_consensus_core::{
    BlockHash,
    header::Header,
    palw_positive_court_v2::coordinator::assignment_body::{
        ASSIGNMENT_BUNDLE_BYTES_V2, AssignedResultPayloadV2, scan_assignment_continuation_id_v2,
    },
    palw_positive_journal_chain_v2::CaseJournalChainLimitsV2,
    palw_positive_rows_v2::{PositiveRowErrorV2, PositiveRowsV2},
    pq_accounts::auth_limits::{Declaration, Scheme, TX_MAX, Usage, native_static},
};
use misaka_palw_positive_contract::{
    assignment::{
        AssignmentAdmissionBundleV2, AssignmentRoleV2,
        funding_relay::{FUNDING_RELAY_MAX_BODY_BYTES_V2, FundingRelayRegistrationBodyV2, RelayFundingPurposeV2 as Purpose},
        journal::AssignmentJournalEventKindV2 as Kind,
        role_actions::AssignmentProverJoinV2,
        rows::{AssignmentRoleAuthorizationV2, AssignmentRow, AssignmentStatusV2},
    },
    identity::SIGNATURE_BYTES,
    native::{KERNEL_AUX_TABLE, NativeRowKey as Key},
    rows::{AcceptedOrigin, NativeHash64, NativeOutpoint, NativeRowBody as Row, NativeRowValue},
};

mod case;
mod draw;

#[derive(Clone, Copy)]
enum Carrier<'a> {
    Transaction(&'a Transaction),
    Scheduled(u8),
}
impl Carrier<'_> {
    fn refuse(self) -> RuleError {
        match self {
            Self::Transaction(tx) => RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit),
            Self::Scheduled(algo_id) => {
                RuleError::BadPalwCarriageAdmission { algo_id, reason: "Assignment system operation exceeds AUTH_LIMITS_V1".into() }
            }
        }
    }
}

struct Quote<'a> {
    processor: &'a VirtualStateProcessor,
    state: &'a PalwChainStateV2,
    carrier: Carrier<'a>,
    daa: u64,
    direct: Usage,
    extra: Usage,
    append: Option<misaka_palw_positive_contract::identity::CaseId>,
    strict_checks: u64,
}

fn add(direct: Usage, current: Usage, cost: Usage, times: u64) -> Option<Usage> {
    let next = current.add_checked(cost.times(times).ok()?).ok()?;
    direct.add_checked(next).ok()?.fits(TX_MAX).then_some(next)
}

// native_static includes the first reconstruction and request. Neither
// preparation reuses the original's Full input validation.
fn manifest_extra(direct: Usage, preparation: Usage, original_inputs: Usage) -> Option<Usage> {
    let replay = add(direct, Usage::default(), preparation, 1)?;
    add(direct, replay, original_inputs, 2)
}

fn accepting_point(at: AcceptedOrigin, header: &Header) -> bool {
    at.event_ordinal == 0
        && header.hash.as_bytes() == at.accepting_block.0
        && header.daa_score == at.accepted_daa
        && header.blue_score == at.accepted_blue_score
        && kaspa_consensus_core::hashing::header::hash(header) == header.hash
}

fn archived_inputs(
    processor: &VirtualStateProcessor,
    state: &PalwChainStateV2,
    at: AcceptedOrigin,
    work: u64,
    limit: impl FnOnce() -> RuleError,
) -> Result<Usage, RuleError> {
    let accepting = BlockHash::from_bytes(at.accepting_block.0);
    let parent = state.last_point().ok_or_else(unavailable)?.block;
    let header = processor.headers_store.get_header(accepting).map_err(|_| unavailable())?;
    if !accepting_point(at, &header)
        || !processor.gc2_is_chain_ancestor_checked_v1(accepting, parent).map_err(|_| unavailable())?
    {
        return Err(unavailable());
    }
    let (block, entry, _) = processor
        .acceptance_data_store
        .accepted_origin_at_bounded_v2(accepting, at.accepted_tx_ordinal, work)
        .map_err(|_| unavailable())?
        .ok_or_else(unavailable)?;
    if block.as_bytes() != at.carrier_block.0
        || entry.index_within_block == 0
        || entry.transaction_id.as_bytes() != at.carrier_transaction.0
    {
        return Err(unavailable());
    }
    processor
        .block_transactions_store
        .archived_input_usage_v2(block, entry.index_within_block, entry.transaction_id, work)
        .map_err(|_| unavailable())?
        .ok_or_else(limit)
}

// The original Open fixes the replay cap and relay requirement even
// across a later profile change. This view does not execute Full.
fn original(
    processor: &VirtualStateProcessor,
    state: &PalwChainStateV2,
    a: &AssignmentRow,
) -> Result<(bool, u64, Option<CaseJournalChainLimitsV2>), RuleError> {
    processor
        .with_assignment_open_v2(state, a, |m| {
            (
                m.funding_relay.requires_relay(),
                m.custody.replay_work.min(m.assignment_policy.max_replay_work),
                super::super::positive_assignment_archive::case_journal_limits_v2(m).ok(),
            )
        })
        .map_err(|why| {
            RuleError::LocalNativeCapacityUnavailable(
                kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<AuthBlock>(
                    "AUTH_LIMITS_V1 selected Assignment Open",
                    why,
                ),
            )
        })
}

// load_assignment_control_history_v2 reopens the last A creator after
// loading the controls. Its current R or R2 has a purpose signature and a
// relay signature, even when C has a separate pair or A paid long ago.
// A drained account has no package to verify. Use the original Open profile.
fn live_poster_relay(state: &PalwChainStateV2, a: &AssignmentRow, relay: bool) -> Result<bool, RuleError> {
    if !relay {
        return Ok(false);
    }
    let Row::AssignmentFunding(f) =
        PositiveRowsV2::new(state).read(Key::AssignmentFunding(a.id())).map_err(|_| unavailable())?.ok_or_else(unavailable)?.body
    else {
        return Err(unavailable());
    };
    if f.authorization != a.bundle.funding || f.funding_origin != a.origin {
        return Err(unavailable());
    }
    Ok(f.current_outpoint.is_some())
}

// One live signature pair per raw Open, BindResult or Poster payment.
// The selected registration archive has its own independent check.
const POSTER_PAYMENT_BINDINGS: u64 = 1;

// (additional ordinary checks, additional ordered replay checks).
// native_static already includes the first literal pass. A strict
// replay executes one more live fold, never another archive capture.
fn control_rechecks(kind: u8) -> Option<(u64, u64)> {
    let literal = match kind {
        8 => 3, // Open installation reads back all three authenticated roles
        // One immutable Open, plus miner and payer once per live fold.
        9 => return Some((3 + 2, 2)),
        10 | 14 => 2, // cancellation or fresh relay registration
        11 => 0,      // expiry still needs the live census
        13 => 1,      // incoming prover
        _ => return None,
    };
    Some((literal, literal))
}

// Source zero is the selected parent. Its script is skipped only on
// the old unregistered path. The registered verifier checks all inputs
// even with SkipScriptChecks. Case and both op12 walks already charge
// their own capture. Own-block accounting has no delayed Full pass yet.
// Local admission separately estimates the minimum at source zero.
fn extra_control_capture(kind: u8, delayed_source: Option<usize>, registered: bool) -> bool {
    matches!(kind, 8..=11 | 13 | 14) && delayed_source.is_some_and(|index| index != 0 || registered)
}

fn relay_checks(bindings: u64) -> Option<u64> {
    bindings.checked_add(1)?.checked_mul(2)
}

fn poster_reads(direct: Usage, used: Usage, live: bool, walks: u64) -> Option<Usage> {
    add(direct, used, Scheme::MlDsa87.cost(), if live { walks.checked_mul(2)? } else { 0 })
}

impl Quote<'_> {
    fn refuse(&self) -> RuleError {
        self.carrier.refuse()
    }

    fn charge(&mut self, price: Usage, count: u64) -> Result<(), RuleError> {
        self.extra = add(self.direct, self.extra, price, count).ok_or_else(|| self.refuse())?;
        Ok(())
    }

    fn ml(&mut self, count: u64) -> Result<(), RuleError> {
        self.charge(Scheme::MlDsa87.cost(), count)
    }

    fn strict_ml(&mut self, checks: u64) -> Result<(), RuleError> {
        self.strict_checks = self.strict_checks.checked_add(checks).ok_or_else(|| self.refuse())?;
        Ok(())
    }

    fn per_pass(&mut self, checks: u64, passes: u64) -> Result<(), RuleError> {
        self.ml(checks.checked_mul(passes).ok_or_else(|| self.refuse())?)?;
        self.strict_ml(checks)
    }

    fn row(&self, key: Key) -> Result<Row, RuleError> {
        match PositiveRowsV2::new(self.state).read(key) {
            Ok(Some(row)) => Ok(row.body),
            Ok(None) | Err(PositiveRowErrorV2::MissingKernelRoute) => Err(self.refuse()),
            Err(_) => Err(unavailable()),
        }
    }

    // load_positive_accepted_carriage_v2 and replay_original_relay_carrier_v2
    // execute Full validation, including the original inputs. Neither an ID
    // nor its number of sigops identifies a registered dual witness.
    fn full(&mut self, at: AcceptedOrigin, work: u64, times: u64) -> Result<(), RuleError> {
        let cost = self.archived_input_cost(at, work)?;
        self.charge(cost, times)
    }

    fn archived_input_cost(&self, at: AcceptedOrigin, work: u64) -> Result<Usage, RuleError> {
        archived_inputs(self.processor, self.state, at, work, || self.refuse())
    }

    fn relay(&mut self, purpose: Purpose, funding: NativeOutpoint, bindings: u64) -> Result<(), RuleError> {
        let Row::FundingRelayAuthorization(auth) = self.row(Key::FundingRelayAuthorization { funding, purpose })? else {
            return Err(unavailable());
        };
        let Row::FundingRelayCustody(custody) = self.row(Key::FundingRelayCustody { funding, purpose }).map_err(|_| unavailable())?
        else {
            return Err(unavailable());
        };
        custody.check_pair(&auth).map_err(|_| unavailable())?;
        if custody.binding.is_some() || self.daa >= custody.retention_until_daa {
            return Err(self.refuse());
        }
        // One selected registration read, followed by each independent
        // prefix binding. Exact op14 retry has its own literal charge.
        self.ml(relay_checks(bindings).ok_or_else(|| self.refuse())?)?;
        self.full(auth.origin, auth.quote.usage.replay_work, 1)
    }

    fn control(&mut self, kind: u8) -> Result<(), RuleError> {
        let (extra, strict) = control_rechecks(kind).ok_or_else(|| self.refuse())?;
        self.ml(extra)?;
        self.strict_ml(strict)
    }

    fn roles(&mut self, a: &AssignmentRow, check_capital: bool, immutable: bool) -> Result<(), RuleError> {
        // Same keyed range as assignment_role_census_v2, including retirees.
        // Stop at the first role that would exceed this transaction's bound.
        let charge = |quote: &mut Self| {
            if immutable { quote.ml(1) } else { quote.per_pass(1, 2) }
        };
        let mut prefix =
            Key::AssignmentRole { assignment: a.id(), role: AssignmentRoleV2::Poster, bond: a.bundle.terms.poster }.encode();
        prefix.truncate(prefix.len().checked_sub(1 + 64 + 4).ok_or_else(unavailable)?);
        let state = self.state;
        let route = state.kernel_route_state_v1().ok_or_else(unavailable)?;
        let mut count = 0u64;
        for ((table, key), value) in route.aux.range((KERNEL_AUX_TABLE, prefix.clone())..) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            charge(self)?;
            if check_capital {
                let Row::AssignmentRole(role) = NativeRowValue::decode(key, value).map_err(|_| unavailable())?.body else {
                    return Err(unavailable());
                };
                if matches!(role.authorization, AssignmentRoleAuthorizationV2::Joined(_)) {
                    // selected_join_capital checks the original purpose. A
                    // rotated account also checks the current successor's.
                    let Row::AssignmentProverFunding(f) =
                        self.row(Key::AssignmentProverFunding { assignment: a.id(), prover: role.bond }).map_err(|_| unavailable())?
                    else {
                        return Err(unavailable());
                    };
                    charge(self)?;
                    if f.last_settlement.is_some() {
                        charge(self)?;
                    }
                }
            }
            count = count.checked_add(1).ok_or_else(|| self.refuse())?;
        }
        if count < 3 {
            return Err(unavailable());
        }
        Ok(())
    }

    fn output(&self, index: u32) -> Result<NativeOutpoint, RuleError> {
        let Carrier::Transaction(tx) = self.carrier else { return Err(self.refuse()) };
        Ok(NativeOutpoint { transaction: NativeHash64(tx.id().as_bytes()), index })
    }

    fn retry(&mut self, body: FundingRelayRegistrationBodyV2) -> Result<(), RuleError> {
        let funding = body.terms.funding_outpoint;
        let purpose = body.terms.funding_purpose;
        let auth = match PositiveRowsV2::new(self.state).read(Key::FundingRelayAuthorization { funding, purpose }) {
            Ok(None) | Err(PositiveRowErrorV2::MissingKernelRoute) => return self.control(14),
            Ok(Some(row)) => row.body,
            Err(_) => return Err(unavailable()),
        };
        let Row::FundingRelayAuthorization(auth) = auth else { return Err(unavailable()) };
        if auth.terms != body.terms || auth.purpose_signature != body.purpose_signature {
            return Ok(());
        }
        let Row::FundingRelayCustody(c) = self.row(Key::FundingRelayCustody { funding, purpose }).map_err(|_| unavailable())? else {
            return Err(unavailable());
        };
        if c.relay_signature != body.relay_signature {
            return Ok(());
        }
        c.check_pair(&auth).map_err(|_| unavailable())?;
        if c.binding.is_none() && self.daa < c.retention_until_daa {
            self.full(auth.origin, auth.quote.usage.replay_work, 1)?;
        }
        Ok(())
    }

    fn close(&mut self, a: &AssignmentRow, relay: bool, work: u64) -> Result<(), RuleError> {
        let last = match a.status {
            AssignmentStatusV2::Cancelled => Kind::Cancel,
            AssignmentStatusV2::ExpiredUnconsumed => Kind::Expire,
            _ => return Err(self.refuse()),
        };
        let id = a.id();
        let Row::AssignmentJournalHead(head) = self.row(Key::AssignmentJournalHead(id)).map_err(|_| unavailable())? else {
            return Err(unavailable());
        };
        // Each accepted control has at least one Full input per walk. Do
        // not let a claimed journal length drive unbounded archive reads.
        if head.next_ordinal < 2 || head.next_ordinal > TX_MAX.checks {
            return Err(self.refuse());
        }
        // Ordinary inputs and Full capture both pay. Only the immutable
        // close (Open, roles, controls) is shared with the two folds.
        self.charge(self.direct, 1)?;
        // The unused-return reader reopens each Join's full signed pair
        // below. Its structural capital scan never verifies a second purpose.
        self.roles(a, false, true)?;
        self.full(a.origin, work, 1)?;
        for ordinal in 1..head.next_ordinal {
            let Row::AssignmentJournalFrame(frame) =
                self.row(Key::AssignmentJournalFrame { assignment: id, ordinal }).map_err(|_| unavailable())?
            else {
                return Err(unavailable());
            };
            let expected = if ordinal + 1 == head.next_ordinal { last } else { Kind::JoinProver };
            if frame.header.kind != expected || frame.header.ordinal != ordinal || frame.header.assignment != id {
                return Err(unavailable());
            }
            if expected == Kind::Cancel || (expected == Kind::JoinProver && relay) {
                self.ml(2)?
            }
            self.full(frame.header.origin, work, 1)?;
        }
        if relay {
            let Row::AssignmentFunding(f) = self.row(Key::AssignmentFunding(id)).map_err(|_| unavailable())? else {
                return Err(unavailable());
            };
            self.extra = poster_reads(self.direct, self.extra, f.current_outpoint.is_some(), 1).ok_or_else(|| self.refuse())?;
            // Only fees and capital survive a first unused return. If
            // both are drained, output 1 is change, never a relay probe.
            if f.fee.remaining != 0 || f.capital.remaining != 0 {
                self.relay(Purpose::PosterA, self.output(1)?, POSTER_PAYMENT_BINDINGS)?;
            }
        }
        Ok(())
    }

    fn price(&mut self, raw: &[u8], active_relay: bool, meter: &AuthBlock) -> Result<(), RuleError> {
        // native_static has already checked every variable-length field.
        // Decode only the fixed fields required to locate selected rows.
        let kind = *raw.get(4).ok_or_else(|| self.refuse())?;
        match kind {
            1..=7 => return self.case(kind, raw, meter),
            8 => {
                self.control(kind)?;
                if active_relay {
                    let b: AssignmentAdmissionBundleV2 =
                        borsh::from_slice(raw.get(5..5 + ASSIGNMENT_BUNDLE_BYTES_V2 as usize).ok_or_else(|| self.refuse())?)
                            .map_err(|_| self.refuse())?;
                    self.relay(Purpose::PosterA, self.output(b.funding.funding_output_index)?, POSTER_PAYMENT_BINDINGS)?;
                }
                return Ok(());
            }
            14 if active_relay => {
                let body =
                    FundingRelayRegistrationBodyV2::decode(raw, FUNDING_RELAY_MAX_BODY_BYTES_V2 as u64).map_err(|_| self.refuse())?;
                return self.retry(body);
            }
            12 if raw.get(69) == Some(&1) => return self.case(kind, raw, meter),
            9..=13 => {}
            _ => return Err(self.refuse()),
        }
        let id = scan_assignment_continuation_id_v2(raw).map_err(|_| self.refuse())?;
        let Row::Assignment(a) = self.row(Key::Assignment(id))? else { return Err(unavailable()) };
        let (relay, work, _) = original(self.processor, self.state, &a)?;
        if kind == 12 {
            return self.close(&a, relay, work);
        }
        self.full(a.origin, work, 1)?;
        self.control(kind)?;
        match kind {
            9 => {
                if relay {
                    let b: AssignedResultPayloadV2 =
                        borsh::from_slice(raw.get(69..).ok_or_else(|| self.refuse())?).map_err(|_| self.refuse())?;
                    self.relay(Purpose::CaseC, self.output(b.consent.funding_output_index)?, 1)?;
                }
            }
            10 | 11 | 13 => {
                self.roles(&a, kind == 13 && relay, false)?;
                if kind == 13 && relay {
                    let end = raw.len().checked_sub(SIGNATURE_BYTES).ok_or_else(|| self.refuse())?;
                    let j: AssignmentProverJoinV2 =
                        borsh::from_slice(raw.get(5..end).ok_or_else(|| self.refuse())?).map_err(|_| self.refuse())?;
                    self.relay(Purpose::ProverJoin, self.output(j.funding_output_index)?, 2)?;
                    self.strict_ml(2)?;
                }
            }
            _ => return Err(self.refuse()),
        }
        Ok(())
    }
}

impl VirtualStateProcessor {
    /// One prepare_palw_candidate_v3 attempt selects each request and
    /// rebuilds it at its physical replay position (even an omission).
    /// Projection retries and strict validation each start with the same
    /// reservation. Never charge a second copy of the current UTXO inputs.
    pub(in crate::pipeline::virtual_processor) fn reserve_manifest_auth_v3(
        &self,
        meter: &mut AuthBlock,
        state: Option<&PalwChainStateV2>,
        tx: &Transaction,
        source_daa: u64,
        daa: u64,
    ) -> Result<(), RuleError> {
        use kaspa_consensus_core::{
            palw_state_v2::claim_has_protected_frame_v1, palw_tfp1_original_history_v1::rooted_tfp1_original_history_v1,
            pq_accounts::auth_limits::manifest_request_shape,
        };
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE || !tx.payload.starts_with(b"PMR") {
            return Ok(());
        }
        let Some(policy) = self.palw_manifest_ingress_v3.filter(|p| p.active_at(source_daa) && p.active_at(daa)) else {
            return Ok(());
        };
        let refuse = || RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit);
        let (id, preparation) = manifest_request_shape(&tx.payload).map_err(|_| refuse())?;
        let state = state.ok_or_else(unavailable)?;
        let Some(claim) = state.claim(&id) else { return Ok(()) };
        if claim.accepted_daa >= daa || !claim_has_protected_frame_v1(state, &id) {
            return Ok(());
        }
        let at = rooted_tfp1_original_history_v1(state, id).map_err(|_| unavailable())?.ok_or_else(unavailable)?.origin;
        if at.accepted_daa != claim.accepted_daa || at.accepted_blue_score != claim.accepted_blue_score {
            return Err(unavailable());
        }
        let direct = native_static(tx).map_err(|_| refuse())?;
        let quote = Quote {
            processor: self,
            state,
            carrier: Carrier::Transaction(tx),
            daa,
            direct,
            extra: Usage::default(),
            strict_checks: 0,
            append: None,
        };
        let inputs = quote.archived_input_cost(at, policy.maximum_archive_work)?;
        let extra = manifest_extra(direct, preparation, inputs).ok_or_else(refuse)?;
        meter.reserve(extra, Declaration::default()).and_then(|e| e.finish()).map(drop).map_err(|_| refuse())
    }

    /// Called after reserve_native. Only the additional checks are charged
    /// to the block. Their sum with the literal body must fit one TX.
    pub(in crate::pipeline::virtual_processor) fn reserve_assignment_auth_v2(
        &self,
        meter: &mut AuthBlock,
        state: Option<&PalwChainStateV2>,
        tx: &Transaction,
        daa: u64,
        delayed_source: Option<usize>,
    ) -> Result<(), RuleError> {
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
            return Ok(());
        }
        let Some(raw) = tx.payload.strip_prefix(&[1, 0, 176]) else { return Ok(()) };
        let refuse = || RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit);
        let params = self
            .palw_positive_assignment_params_v2
            .as_deref()
            .filter(|p| p.palw_positive_assignment_v2_at(daa).is_some())
            .ok_or_else(refuse)?;
        let direct = native_static(tx).map_err(|_| refuse())?;
        use kaspa_consensus_core::{
            palw_native_resource_v1::reserve_native_requests_v1,
            palw_positive_funding_relay_v2::{CaseRelayOpenReplayQuoteV2, pending_funding_relay_archive_workspace_v2},
        };
        // Borrowed frames, fixed codec/row slots only. Decompression
        // carries the existing cold store's independent owner.
        let scratch = CaseRelayOpenReplayQuoteV2::scratch_bytes()
            .checked_add(pending_funding_relay_archive_workspace_v2())
            .ok_or_else(refuse)?;
        let _scratch =
            reserve_native_requests_v1(scratch).map_err(RuleError::LocalNativeCapacityUnavailable)?.ok_or_else(unavailable)?;
        let mut quote = Quote {
            processor: self,
            state: state.ok_or_else(unavailable)?,
            carrier: Carrier::Transaction(tx),
            daa,
            direct,
            extra: Usage::default(),
            strict_checks: 0,
            append: None,
        };
        let registered = self.native_redemption_params_v33.native_pq_launch().is_some_and(|rules| daa >= rules.activation_daa);
        if extra_control_capture(*raw.get(4).ok_or_else(refuse)?, delayed_source, registered) {
            use kaspa_consensus_core::pq_accounts::auth_limits::native_input_shape;
            // native_static has already bounded count and validated shapes.
            // Capture reruns inputs, not the body's literal signatures.
            for input in &tx.inputs {
                let usage = native_input_shape(&input.signature_script, input.sig_op_count).map_err(|_| refuse())?;
                quote.charge(usage, 1)?;
            }
        }
        quote.price(raw, params.palw_positive_funding_relay_v2_at(daa).is_some(), meter)?;
        meter.reserve_assignment_extra_v2(quote.extra, quote.append).map_err(|_| refuse())?;
        if delayed_source.is_some() && quote.strict_checks != 0 {
            let ordinary = direct.add_checked(quote.extra).map_err(|_| refuse())?;
            meter.note_assignment_strict_v2(ordinary, quote.strict_checks).map_err(|_| refuse())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_uses_the_hashed_accepting_clock_not_the_carrier_or_current_tip() {
        let mut header = Header::from_precomputed_hash(BlockHash::default(), vec![]);
        header.daa_score = 70;
        header.blue_score = 51;
        header.finalize();
        let at = AcceptedOrigin {
            accepting_block: NativeHash64(header.hash.as_bytes()),
            carrier_block: NativeHash64([1; 64]),
            carrier_transaction: NativeHash64([2; 64]),
            accepted_tx_ordinal: 1,
            event_ordinal: 0,
            accepted_daa: 70,
            accepted_blue_score: 51,
        };
        assert!(accepting_point(at, &header));
        assert!(!accepting_point(AcceptedOrigin { accepting_block: at.carrier_block, ..at }, &header));
        assert!(!accepting_point(AcceptedOrigin { accepted_daa: 71, ..at }, &header));
        assert!(!accepting_point(AcceptedOrigin { accepted_blue_score: 50, ..at }, &header));
        assert!(!accepting_point(AcceptedOrigin { event_ordinal: 1, ..at }, &header));
        header.nonce += 1;
        assert!(!accepting_point(at, &header));
    }

    #[test]
    fn manifest_selection_and_physical_replay_both_pay_full_original_inputs() {
        let ml = Scheme::MlDsa87.cost();
        let preparation = ml.times(5).unwrap();
        let direct = preparation.add_checked(ml.times(2).unwrap()).unwrap();
        let extra = manifest_extra(direct, preparation, ml.times(3).unwrap()).unwrap();
        assert_eq!(direct.add_checked(extra).unwrap(), ml.times(18).unwrap());
        assert!(manifest_extra(direct, preparation, ml.times(4).unwrap()).is_none());
        let dual = kaspa_consensus_core::pq_accounts::auth_limits::dual();
        assert!(manifest_extra(direct, preparation, dual).is_none());
        let mut meter = AuthBlock::default();
        meter.reserve(direct, Declaration::default()).unwrap().finish().unwrap();
        meter.reserve(extra, Declaration::default()).unwrap().finish().unwrap();
        assert_eq!(meter.used(), ml.times(18).unwrap());
    }

    #[test]
    fn unused_cancel_fits_one_successor_pair_and_charges_both_current_input_checks() {
        let ml = Scheme::MlDsa87.cost();
        // One locked input, one fee input, three original roles, one
        // Full input in each of Open, Expire and the successor R2.
        let direct = ml.times(2).unwrap();
        let cooperative = add(direct, direct, ml, 3 + 1 + 1).unwrap();
        let old = poster_reads(direct, cooperative, true, 1).unwrap();
        assert_eq!(direct.add_checked(old).unwrap(), ml.times(11).unwrap());
        let successor = add(direct, old, ml, relay_checks(POSTER_PAYMENT_BINDINGS).unwrap()).unwrap();
        let expiry = add(direct, successor, ml, 1).unwrap();
        assert_eq!(direct.add_checked(expiry).unwrap(), ml.times(16).unwrap());
        let cancel = add(direct, expiry, ml, 2).unwrap();
        assert_eq!(direct.add_checked(cancel).unwrap(), ml.times(18).unwrap());
        assert!(add(direct, cancel, ml, 1).is_none()); // extra archived input
        assert!(add(direct, cooperative, ml, 2).is_some());
        assert_eq!(poster_reads(direct, cooperative, false, 1), Some(cooperative));
        assert!(poster_reads(direct, cooperative, true, u64::MAX).is_none());
    }

    #[test]
    fn delayed_controls_count_registered_parent_and_merge_inputs_without_rebilling_case_or_close() {
        for kind in 1..=14 {
            let control = matches!(kind, 8..=11 | 13..=14);
            assert!(!extra_control_capture(kind, None, true));
            assert!(!extra_control_capture(kind, Some(0), false));
            assert_eq!(extra_control_capture(kind, Some(0), true), control);
            assert_eq!(extra_control_capture(kind, Some(1), false), control);
            assert_eq!(extra_control_capture(kind, Some(1), true), control);
        }
        let ml = Scheme::MlDsa87.cost();
        let dual = kaspa_consensus_core::pq_accounts::auth_limits::dual();
        // One ordinary and one registered dual input are checked twice.
        let current = ml.add_checked(dual).unwrap();
        let direct = current.add_checked(ml.times(3).unwrap()).unwrap();
        let captured = add(direct, Usage::default(), current, 1).unwrap();
        assert_eq!(direct.add_checked(captured).unwrap(), current.times(2).unwrap().add_checked(ml.times(3).unwrap()).unwrap());
    }

    #[test]
    fn registered_local_trial_rejects_unaffordable_capture_before_the_next_parent() {
        let ml = Scheme::MlDsa87.cost();
        for (kind, literal, inputs, archives, own) in [(8, 3, 4, 1, 15), (9, 2, 3, 2, 16)] {
            let direct = ml.times(inputs + literal).unwrap();
            let checks = control_rechecks(kind).unwrap().0 + archives + relay_checks(1).unwrap();
            let extra = add(direct, Usage::default(), ml, checks).unwrap();
            assert_eq!(direct.add_checked(extra).unwrap(), ml.times(own).unwrap());
            assert!(extra_control_capture(kind, Some(0), true));
            assert!(add(direct, extra, ml, inputs).is_none());
            let one_less = ml.times(inputs - 1 + literal).unwrap();
            assert!(add(one_less, extra, ml, inputs - 1).is_some());
        }
    }

    #[test]
    fn control_replay_reserves_each_live_fold_but_one_poster_package() {
        let ml = Scheme::MlDsa87.cost();
        let (extra, strict) = control_rechecks(8).unwrap();
        // One current input plus the three literal signatures. The
        // registration has one archived input and two signature pairs.
        let direct = ml.times(4).unwrap();
        let open = add(direct, Usage::default(), ml, extra + 1 + relay_checks(POSTER_PAYMENT_BINDINGS).unwrap()).unwrap();
        assert_eq!(direct.add_checked(open).unwrap(), ml.times(12).unwrap());
        assert_eq!(strict, 3);
        let captured = add(direct, open, ml, 1).unwrap();
        assert_eq!(direct.add_checked(add(direct, captured, ml, strict).unwrap()).unwrap(), ml.times(16).unwrap());
        let (result, ordered) = control_rechecks(9).unwrap();
        assert_eq!((result, ordered), (5, 2));
        let literal = ml.times(3).unwrap(); // current input and two signatures
        let bind = add(literal, Usage::default(), ml, result + 2 + relay_checks(1).unwrap()).unwrap();
        assert_eq!(literal.add_checked(bind).unwrap(), ml.times(14).unwrap());
        let captured = add(literal, bind, ml, 1).unwrap();
        let checked = add(literal, captured, ml, ordered).unwrap();
        assert_eq!(literal.add_checked(checked).unwrap(), ml.times(17).unwrap());
        assert!(add(literal, checked, ml, 2).is_none());
        assert_eq!(control_rechecks(10), Some((2, 2)));
        assert_eq!(control_rechecks(11), Some((0, 0)));
        assert_eq!(control_rechecks(12), None);
        assert_eq!(control_rechecks(13), Some((1, 1)));
        assert_eq!(control_rechecks(14), Some((2, 2)));
    }

    #[test]
    fn relay_meter_separates_payment_open_and_case_binding_counts() {
        assert_eq!(relay_checks(1), Some(4));
        assert_eq!(relay_checks(2), Some(6)); // J, rehearsal and application
        assert_eq!(relay_checks(3), Some(8)); // C, also checks the preview
        assert_eq!(relay_checks(u64::MAX / 2), None);
        assert_eq!(relay_checks(u64::MAX), None);
    }

    #[test]
    fn consumed_assignment_return_counts_both_walks_and_their_full_archived_inputs() {
        let ml = Scheme::MlDsa87.cost();
        let shared = case::initial_usage(ml, false, ml, ml).unwrap();
        // Parent, three roles, both Result journals, Open, Expire,
        // ordinary validation and independent Full capture.
        let expiry = add(ml, shared, ml, 1).unwrap();
        assert_eq!(ml.add_checked(expiry).unwrap(), ml.times(11).unwrap());
        assert!(add(ml, expiry, ml, 7).is_some());
        assert!(add(ml, expiry, ml, 8).is_none());
        let relay = case::initial_usage(ml, true, ml, ml).unwrap();
        let both = poster_reads(ml, relay, true, 1).unwrap();
        let expired = add(ml, both, ml, 1).unwrap();
        assert_eq!(ml.add_checked(expired).unwrap(), ml.times(15).unwrap());
        assert!(add(ml, expired, ml, 3).is_some());
        assert!(add(ml, expired, ml, 4).is_none());
        assert!(case::initial_usage(ml, false, ml, ml.times(6).unwrap()).is_none());
    }

    #[test]
    fn assignment_archive_and_literal_roles_share_one_transaction_ceiling() {
        let ml = Scheme::MlDsa87.cost();
        let direct = ml.times(4).unwrap();
        let max = TX_MAX.auth_bytes / ml.auth_bytes;
        let extra = add(direct, Usage::default(), ml, max - 4).unwrap();
        assert!(add(direct, extra, ml, 1).is_none());
        assert!(add(direct, extra, Scheme::SlhShake256s.cost(), 1).is_none());
        assert!(add(direct, Usage::default(), ml, u64::MAX).is_none());
    }
}
