//! RFC-0001 §11.7.2 for Assignment and Manifest archive reads. Only
//! inspect shapes and selected original material here. Full script and
//! purpose verification remain in the native archive reader and fold.
use super::{
    AuthBlock, PalwChainStateV2, RuleError, SUBNETWORK_ID_PALW_LIFECYCLE, Transaction, TxRuleError, VirtualStateProcessor, unavailable,
};
use crate::model::{services::reachability::ReachabilityService, stores::headers::HeaderStoreReader};
use kaspa_consensus_core::{
    BlockHash,
    header::Header,
    palw_positive_assignment_material_v2::AssignmentAdmissionMaterialViewV2,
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
        journal::{ASSIGNMENT_JOURNAL_HEADER_BYTES_V2, AssignmentJournalEventKindV2 as Kind, AssignmentJournalRecordViewV2},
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
        || !processor.reachability_service.try_is_chain_ancestor_of(accepting, parent).map_err(|_| unavailable())?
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
    let Row::AssignmentJournalFrame(frame) = PositiveRowsV2::new(state)
        .read(Key::AssignmentJournalFrame { assignment: a.id(), ordinal: 0 })
        .map_err(|_| unavailable())?
        .ok_or_else(unavailable)?
        .body
    else {
        return Err(unavailable());
    };
    if frame.header.kind != Kind::Open || frame.header.origin != a.origin {
        return Err(unavailable());
    }
    let payload = u64::from(frame.header.payload_bytes);
    let limit = payload.checked_add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64).ok_or_else(unavailable)?;
    processor
        .palw_state_v2_store
        .read()
        .with_positive_assignment_journal_record_v2(frame.header.id(), limit, |raw| {
            let r = AssignmentJournalRecordViewV2::decode(raw, limit).ok()?;
            let (view, _) = AssignmentAdmissionMaterialViewV2::from_selected_open_v2(a, &frame, &r).ok()?;
            let m = &view.material;
            Some((
                m.funding_relay.requires_relay(),
                m.custody.replay_work.min(m.assignment_policy.max_replay_work),
                super::super::positive_assignment_archive::case_journal_limits_v2(m).ok(),
            ))
        })
        .map_err(|_| unavailable())?
        .ok_or_else(unavailable)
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

    fn relay(&mut self, purpose: Purpose, funding: NativeOutpoint, reads: u64, bindings: u64) -> Result<(), RuleError> {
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
        // Exact op14 retry already paid the two signatures in its literal
        // body. A consumer separately checks every reopening and binding.
        self.ml(reads.checked_add(bindings).and_then(|n| n.checked_mul(2)).ok_or_else(|| self.refuse())?)?;
        self.full(auth.origin, auth.quote.usage.replay_work, reads)
    }

    fn roles(&mut self, a: &AssignmentRow, times: u64, check_capital: bool) -> Result<(), RuleError> {
        // Same keyed range as assignment_role_census_v2, including retirees.
        // Stop at the first role that would exceed this transaction's bound.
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
            self.ml(times)?;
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
                    self.ml(times)?;
                    if f.last_settlement.is_some() {
                        self.ml(times)?;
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
            Ok(None) | Err(PositiveRowErrorV2::MissingKernelRoute) => return Ok(()),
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
        if head.next_ordinal < 2 || head.next_ordinal > TX_MAX.checks / 2 {
            return Err(self.refuse());
        }
        // UTXO source qualification and the selected fold both reconstruct
        // the original Open and each subsequent signed control.
        self.roles(a, 2, relay)?;
        self.full(a.origin, work, 2)?;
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
                self.ml(4)?
            }
            self.full(frame.header.origin, work, 2)?;
        }
        if relay {
            let Row::AssignmentFunding(f) = self.row(Key::AssignmentFunding(id)).map_err(|_| unavailable())? else {
                return Err(unavailable());
            };
            // Both walks verify the current reservation before the
            // successor below can be read or bound.
            self.extra = poster_reads(self.direct, self.extra, f.current_outpoint.is_some(), 2).ok_or_else(|| self.refuse())?;
            let funding = self.output(1)?;
            let purpose = Purpose::PosterA;
            // Unused refunds return worker and surplus. Only retained
            // fees/capital need a successor in prepare_worker_payment_v2.
            if f.fee.remaining != 0 || f.capital.remaining != 0 {
                self.relay(purpose, funding, 2, 1)?;
            } else if let Carrier::Transaction(tx) = self.carrier
                && let Some(output) = tx.outputs.get(1)
            {
                // With no continued balance this may be change. Account
                // for an optional matching probe in the native context,
                // without requiring or binding an unrelated registration.
                if let Some(row) = PositiveRowsV2::new(self.state)
                    .read(Key::FundingRelayAuthorization { funding, purpose })
                    .map_err(|_| unavailable())?
                {
                    let Row::FundingRelayAuthorization(auth) = row.body else { return Err(unavailable()) };
                    if auth.terms.assignment == id
                        && auth.terms.expected_amount == output.value
                        && self.daa < auth.terms.funding_admission_before_daa
                        && matches!(
                            auth.terms.target,
                            misaka_palw_positive_contract::assignment::funding_relay::RelayTargetV2::Continuation { .. }
                        )
                    {
                        self.relay(purpose, funding, 1, 0)?;
                    }
                }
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
                self.ml(3)?; // admission and installation each check all three
                if active_relay {
                    let b: AssignmentAdmissionBundleV2 =
                        borsh::from_slice(raw.get(5..5 + ASSIGNMENT_BUNDLE_BYTES_V2 as usize).ok_or_else(|| self.refuse())?)
                            .map_err(|_| self.refuse())?;
                    self.relay(Purpose::PosterA, self.output(b.funding.funding_output_index)?, 1, 2)?;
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
        match kind {
            9 => {
                // The Open roles, consume_positive_assignment_v2::validate_bundle
                // and begin_positive_certification_v2::bundle. The latter
                // two each re-authenticate miner and payer.
                self.ml(3 + 2 + 2)?;
                if relay {
                    let b: AssignedResultPayloadV2 =
                        borsh::from_slice(raw.get(69..).ok_or_else(|| self.refuse())?).map_err(|_| self.refuse())?;
                    self.relay(Purpose::CaseC, self.output(b.consent.funding_output_index)?, 1, 1)?;
                }
            }
            10 | 11 | 13 => {
                self.roles(&a, 1, kind == 13 && relay)?;
                if kind == 13 && relay {
                    let end = raw.len().checked_sub(SIGNATURE_BYTES).ok_or_else(|| self.refuse())?;
                    let j: AssignmentProverJoinV2 =
                        borsh::from_slice(raw.get(5..end).ok_or_else(|| self.refuse())?).map_err(|_| self.refuse())?;
                    self.relay(Purpose::ProverJoin, self.output(j.funding_output_index)?, 1, 1)?;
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
        let quote =
            Quote { processor: self, state, carrier: Carrier::Transaction(tx), daa, direct, extra: Usage::default(), append: None };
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
            append: None,
        };
        quote.price(raw, params.palw_positive_funding_relay_v2_at(daa).is_some(), meter)?;
        meter.reserve_assignment_extra_v2(quote.extra, quote.append).map_err(|_| refuse())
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
    fn unused_expiry_reserves_the_actual_successor_and_both_original_walks() {
        let ml = Scheme::MlDsa87.cost();
        // No Cancel, no J, one input per historical transaction.
        let cooperative = add(ml, Usage::default(), ml, 2 * (3 + 1 + 1)).unwrap();
        let original = poster_reads(ml, cooperative, true, 2).unwrap();
        assert_eq!(original, ml.times(14).unwrap());
        assert!(add(ml, original, ml, 2 * (2 + 1)).is_none()); // two successor reads
        assert_eq!(poster_reads(ml, cooperative, false, 2), Some(cooperative));
        assert!(poster_reads(ml, cooperative, true, u64::MAX).is_none());
        assert!(add(ml, cooperative, ml, 2 * 2).is_some()); // cooperative Cancel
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
