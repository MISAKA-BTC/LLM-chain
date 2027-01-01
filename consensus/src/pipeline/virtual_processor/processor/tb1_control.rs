//! Body-bound authentication before header admission and read-only replay
//! of selected occurrences. No second debit journal or chain preference.
use super::*;
use crate::consensus::reader_store_io_error;
use kaspa_consensus_core::{
    block::Block,
    palw_native_resource_v1::NativeCoverageV1,
    palw_tb1::carriage_block::{self, Candidate},
    pow_layer0::POW_ALGO_ID_TB1_CONTROL_V1,
};
use std::io;

fn wait(why: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, why.to_string())
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid TB1 control occurrence")
}

impl VirtualStateProcessor {
    /// Ingress, template, selected fold and historical replay all authenticate
    /// paid proposals against the same parent, before a candidate may escape.
    /// No projected proof or debit is written by this additional check.
    pub(super) fn prepare_tb1_carrier(
        &self,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        history: &dyn kaspa_consensus_core::api::ConsensusApi,
        header: &Header,
        txs: &[Transaction],
        mut lookup: impl FnMut(&kaspa_consensus_core::tx::TransactionOutpoint) -> Option<kaspa_consensus_core::tx::UtxoEntry>,
    ) -> io::Result<Candidate> {
        use kaspa_consensus_core::{
            palw_model_market_v1::moe2::award_reference::Moe2AwardSource,
            palw_state_v2::{PalwBlockContextV2, fast_jobs},
            palw_tb1::{carriage::Purpose, qf1_original_carrier::{self, Qf1OriginalCarrier}},
        };
        use super::gc2_original_input_v1::Gc2OriginalInputFaultV1;
        let params = &self.native_redemption_params_v33;
        let candidate = carriage_block::prepare(params, state, history, header, txs, &mut lookup)?;
        let parent = header.gc2_extension.security_parent;
        let daa = header.daa_score;
        match candidate.statement().original.purpose {
            Purpose::PaidOperator => {
                let [_, tx] = txs else { return Err(invalid()) };
                let point = PalwBlockContextV2 {
                    block: header.hash, daa_score: daa, blue_score: header.blue_score,
                    subsidy: self.coinbase_manager.calc_block_subsidy(daa),
                };
                kaspa_consensus_core::palw_state_v2::minimal_operator::verify_admission(
                    params, state, point, &tx.payload,
                    |p| if tx.inputs.iter().any(|i| i.previous_outpoint == *p) { None } else { lookup(p).map(|e| e.amount) },
                )?;
            }
            Purpose::PaidJob => {
                let [_, job] = txs else { return Err(invalid()) };
                let locks = self.palw_v2_locked_bond_outpoints(state, daa).map_err(|_| wait("Job lock history unavailable"))?;
                let point = PalwBlockContextV2 {
                    block: header.hash,
                    daa_score: daa,
                    blue_score: header.blue_score,
                    subsidy: self.coinbase_manager.calc_block_subsidy(daa),
                };
                fast_jobs::verify_admission(params, history, state, point, &job.payload,
                    |p| txs.iter().any(|tx| tx.inputs.iter().any(|i| i.previous_outpoint == *p)),
                    &mut lookup, |p| locks.contains(p))?;
            }
            Purpose::PaidFacts | Purpose::PaidG14 | Purpose::MinimalSecond => {
                let [_, request] = txs else { return Err(invalid()) };
                let point = PalwBlockContextV2 {
                    block: header.hash,
                    daa_score: daa,
                    blue_score: header.blue_score,
                    subsidy: self.coinbase_manager.calc_block_subsidy(daa),
                };
                if candidate.statement().original.purpose == Purpose::PaidFacts {
                    let (claim, _) = kaspa_consensus_core::palw_tb1::carriage_payload::accepted_subject(
                        Purpose::PaidFacts, &txs[1..],
                    )?.ok_or_else(invalid)?;
                    fast_jobs::funding::verify_facts_payment(params, history, state, &point, claim, |p| {
                        if request.inputs.iter().any(|i| i.previous_outpoint == *p) { None } else { lookup(p) }
                    })?;
                }
                kaspa_consensus_core::palw_state_v2::minimal_review::verify_admission(
                    params, history, state, point, request, &mut lookup,
                )?;
            }
            Purpose::PaidSupply | Purpose::PaidFinal => {
                use kaspa_consensus_core::{
                    coinbase::{coinbase_payload_extra_data, palw_coinbase_marker},
                    palw_tb1::panel_material::{PUBLIC_END_REQUEST_TAG, material_payment},
                };
                let marker = coinbase_payload_extra_data(&txs[0].payload).and_then(palw_coinbase_marker).ok_or_else(invalid)?;
                let body = Block::new(header.clone(), txs.to_vec());
                if candidate.statement().original.purpose == Purpose::PaidFinal {
                    let (expected, _) = self.prepare_fow1_success_final(state, parent, &body)
                        .map_err(|_| wait("Final selected source unavailable"))?.ok_or_else(invalid)?;
                    if marker != expected { return Err(invalid()); }
                } else {
                    let reference = Moe2AwardSource::from_transactions(txs.iter()).map_err(|_| invalid())?.reference;
                    let (request, _) = self.prepare_qf1_material_request(state, parent, &body, reference, Some(marker))
                        .map_err(|_| wait("Original material unavailable"))?.ok_or_else(invalid)?;
                    let payment = material_payment(params, state, &body, PUBLIC_END_REQUEST_TAG, &mut lookup).ok_or_else(invalid)?;
                    let bound = request.with_payment(payment).ok_or_else(invalid)?;
                    if !state.minimal_supply_accepts_open(&bound)? { return Err(invalid()); }
                }
            }
            Purpose::PaidOriginal => {
                let reference = Moe2AwardSource::from_transactions(txs.iter()).map_err(|_| invalid())?.reference;
                let cert = state.execution_certificate_block(reference.close)?.ok_or_else(invalid)?;
                if !history.palw_gc2_checked_ancestor_v1(reference.close, parent)?
                    || !history.palw_gc2_checked_ancestor_v1(cert, parent)? {
                    return Err(invalid());
                }
                let close = history.get_block(reference.close).map_err(wait)?;
                let tx = txs[1..].iter().find(|t| t.payload.starts_with(qf1_original_carrier::TAG)).ok_or_else(invalid)?;
                let original = Qf1OriginalCarrier::decode(&tx.payload).map_err(|_| invalid())?;
                let packet = self.gc2_original_packet_v1(state, parent, &close, reference, &original).map_err(|e| match e {
                    Gc2OriginalInputFaultV1::Invalid(_) => invalid(),
                    Gc2OriginalInputFaultV1::Pending(_) => wait("GC2 Original history unavailable"),
                })?;
                let (terms, funding, local) = qf1_original_carrier::check_original_submission_gc2(
                    params, state, &close, txs, header.blue_score, daa, &packet,
                ).map_err(|_| invalid())?.ok_or_else(invalid)?;
                if !state.minimal_supplier_pair_free(params, funding.inputs)?
                    || !funding.covers_registration(params, state, terms, local, &mut lookup) {
                    return Err(invalid());
                }
                let [input] = tx.inputs.as_slice() else { return Err(invalid()) };
                let entry = lookup(&input.previous_outpoint).ok_or_else(invalid)?;
                fast_jobs::funding::check_attempt_payment(params, history, state, parent, daa, reference, tx, entry)?;
            }
            _ => {}
        }
        Ok(candidate)
    }

    fn read_control_candidate(&self, header: &Header, txs: &[Transaction]) -> io::Result<Candidate> {
        let params = &self.native_redemption_params_v33;
        if params.palw_tb1_carriage.is_none()
            || header.pow_algo_id != POW_ALGO_ID_TB1_CONTROL_V1
            || header.direct_parents() != [header.gc2_extension.security_parent]
            || !matches!(txs.len(), 2 | 3) && !(matches!(txs.len(), 4 | 5) && params.palw_tb1_carriage.is_some_and(|r| r.paid_transport()))
            || kaspa_consensus_core::hashing::header::hash(header) != header.hash
        {
            return Err(invalid());
        }
        let parent = header.gc2_extension.security_parent;
        let owner = self.palw_historical_state_checked_v1(parent).map_err(wait)?;
        if owner.block() != parent || owner.committed_root() != header.palw_state_root {
            return Err(invalid());
        }
        let stores = self.virtual_stores.try_read().ok_or_else(|| wait("virtual writer busy"))?;
        let warm = stores.state.get().map_err(wait)?;
        let tip = self.gc2_virtual_ledger_tip_v1(&warm).map_err(wait)?;
        // Never read the warm virtual overlay as the historical parent.
        // Use the same bounded accepted path as template / snapshot repair.
        let mut diff = warm.utxo_diff.clone().to_reversed();
        if tip != parent {
            let path = self.gc2_repair_path_v1(tip, parent).map_err(wait)?;
            let mut cursor = tip;
            for &id in &path.removed {
                if cursor != id {
                    return Err(wait("incomplete TB1 reverse path"));
                }
                cursor = self.gc2_accepted_link_inner_checked_v1(id).map_err(wait)?.parent();
                let step = self.utxo_diffs_store.get(id).map_err(wait)?;
                compose_virtual_diff_v1(&mut diff, &step.as_reversed()).map_err(wait)?;
            }
            for &id in &path.added {
                if self.gc2_accepted_link_inner_checked_v1(id).map_err(wait)?.parent() != cursor {
                    return Err(wait("incomplete TB1 forward path"));
                }
                let step = self.utxo_diffs_store.get(id).map_err(wait)?;
                compose_virtual_diff_v1(&mut diff, &*step).map_err(wait)?;
                cursor = id;
            }
            if cursor != parent {
                return Err(wait("TB1 historical view incomplete"));
            }
        }
        let view = (&stores.utxo_set).compose(&diff);
        let history = super::super::private_tb1_close::CloseHistory(self, Some(owner.state()));
        let candidate = self.prepare_tb1_carrier(owner.state(), &history, header, txs, |point| view.get(point));
        drop(stores);
        self.check_palw_historical_state_v1(&owner)?;
        candidate
    }

    pub(crate) fn authenticate_tb1_control(&self, block: &Block) -> Result<(), RuleError> {
        let pending = |msg: &str| {
            RuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<Self>("TB1 full body admission", msg))
        };
        if block.is_header_only() {
            return Err(pending("control header awaits original body"));
        }
        if !block.evm_payload.is_empty() {
            return Err(RuleError::InvalidGc2Header("control cannot include EVM transactions".into()));
        }
        self.gc2_checked_history_read_v1(|| {
            let c = self.read_control_candidate(&block.header, &block.transactions)?;
            c.verify_ingress(&self.native_redemption_params_v33, &block.header)
        })
        .map_err(|e| match e.kind() {
            io::ErrorKind::InvalidData => RuleError::InvalidGc2Header(e.to_string()),
            _ => pending(&e.to_string()),
        })
    }

    /// The caller pins the current tip. A submitted or merely stored
    /// carrier, an uncle or an unaccepted sibling yields no receipt.
    pub(crate) fn selected_tb1_control(&self, tip: Hash64, child: Hash64) -> io::Result<Option<serde_json::Value>> {
        self.gc2_checked_history_read_v1(|| {
            let params = &self.native_redemption_params_v33;
            if params.palw_tb1_carriage.is_none() || !self.gc2_is_chain_ancestor_inner_checked_v1(child, tip)? {
                return Err(invalid());
            }
            let accepting = self.headers_store.get_header(child).map_err(reader_store_io_error)?;
            let carrier = self.gc2_accepted_link_inner_checked_v1(child)?.parent();
            let h = self.headers_store.get_header(carrier).map_err(reader_store_io_error)?;
            if h.pow_algo_id != POW_ALGO_ID_TB1_CONTROL_V1 {
                return Ok(None);
            }
            let txs = self.block_transactions_store.get(carrier).map_err(reader_store_io_error)?;
            let c = self.read_control_candidate(&h, &txs)?;
            let pending = c.restore(params, &h, self.gc2_accepted_link_inner_checked_v1(carrier)?)?;
            let state = self.palw_historical_state_checked_v1(child)?;
            let profile = params.palw_fast_final600_at(accepting.daa_score).ok_or_else(invalid)?;
            let clock =
                profile.origin_ms.checked_add(state.state().selected_rate_clock_ms()?.ok_or_else(invalid)?).ok_or_else(invalid)?;
            self.with_accepted_link_inner_v1(child, |link, rows| {
                let verified = pending.accepted_link(&accepting, link, rows)?;
                let statement = verified.statement();
                if clock >= statement.original.deadline_ms {
                    return Err(invalid());
                }
                // Do not report configured ceilings as measured latency,
                // or a submission as an observed receipt.
                let a = c.authority();
                use kaspa_consensus_core::palw_tb1::carriage::Purpose;
                let subject = kaspa_consensus_core::palw_tb1::carriage_payload::accepted_subject(
                    statement.original.purpose, &txs[1..],
                )?;
                let purpose = match statement.original.purpose {
                    Purpose::Register => "registration",
                    Purpose::Start => "start",
                    Purpose::InitialLease => "lease",
                    Purpose::Vss => "vss",
                    Purpose::JointReady => "jointReady",
                    Purpose::ExecFreeze => "execFreeze",
                    Purpose::ExecShort => "execStable",
                    Purpose::ExecShare => "execShares",
                    Purpose::ExecCertificate => "execCertificate",
                    Purpose::PanelShort => "panelStable",
                    Purpose::PanelShare => "panelShares",
                    Purpose::PanelCertificate => "panelCertificate",
                    Purpose::Handover => "handover",
                    Purpose::Recovery => "recovery",
                    Purpose::NextLease => "nextLease",
                    Purpose::PaidJob => "job",
                    Purpose::PaidOriginal => "claim",
                    Purpose::PaidOperator => "operator",
                    Purpose::PaidFacts => "minerFacts",
                    Purpose::PaidG14 => "g14",
                    Purpose::MinimalSecond => "minimalSecond",
                    Purpose::PaidSupply => "supply",
                    Purpose::PaidFinal => "final",
                    Purpose::QueueFreeze | Purpose::PanelFreeze => return Err(invalid()),
                };
                let proof = carriage_block::decode(&h.palw_commitment)?;
                let [compute, transient, verification, io_bytes, transport, retained] = c.charge().resources.0;
                let operator = kaspa_consensus_core::palw_state_v2::palw_operator_id_v2(&a.keys[usize::from(statement.seat)]);
                let mut receipt = serde_json::json!({
                    "rulesId": statement.parent.rules, "carrier": carrier, "accepting": child,
                    "parent": statement.parent.block, "parentStateRoot": statement.parent.state_root,
                    "daa": h.daa_score, "blue": h.blue_score, "acceptingDaa": accepting.daa_score,
                    "acceptingBlue": accepting.blue_score, "acceptingClockMs": clock,
                    "nativeClaim": subject.map(|s| s.0), "replayApproval": subject.and_then(|s| s.1),
                    "purpose": purpose,"original": pending.position(), "validationReceipt": statement.id(),
                    "fees": statement.original.fees, "authority": statement.authority, "term": a.term,
                    "reservation": statement.original.reservation, "round": statement.original.round,
                    "transactions": txs.iter().skip(1).map(Transaction::id).collect::<Vec<_>>(),
                    "slot": statement.slot, "seat": statement.seat, "stampMs": statement.stamp_ms,
                    "operator": operator, "activeMask": a.active_mask, "firstSlot": a.first_slot, "endSlot": a.end_slot,
                    "deadlineMs": statement.original.deadline_ms, "deadlineDaa": statement.original.deadline_daa,
                    "timeVotes": proof.votes.iter().map(|v|serde_json::json!({"seat":v.seat,"timeMs":v.time_ms})).collect::<Vec<_>>(),
                    "spent": {"computeMass":compute,"transientMass":transient,"verification":verification,
                        "io":io_bytes,"transport":transport,"retained":retained,"storageMass":c.charge().storage_mass,
                        "signatures": c.charge().signatures, "feeSompi": c.charge().fee_sompi}
                });
                if let Some(control) = c.control_use() {
                    state.state().check_control_checkpoint(params)?;
                    let added = if let Some(booking) = control.booking {
                        let slots = state.state().tb1_selected_control_slots(booking.owner)?;
                        if slots != booking.slots()? {
                            return Err(wait("missing selected Job control reservation"));
                        }
                        Some(serde_json::json!({"offer":booking.owner,"cycleStartSlot":booking.start,"slots":slots}))
                    } else { None };
                    receipt["controlCalendar"] = serde_json::json!({
                        "originMs":profile.origin_ms, "elapsedMs":control.elapsed_ms,
                        "turn":control.turn, "owner":control.owner,
                        "nextTimestampMs":control.next_ms, "added":added, "acceptingRound":control.accepting_round
                    });
                }
                Ok(Some(receipt))
            })
        })
    }
}
