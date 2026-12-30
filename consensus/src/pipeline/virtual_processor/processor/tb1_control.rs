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
    fn read_control_candidate(&self, header: &Header, txs: &[Transaction]) -> io::Result<Candidate> {
        let params = &self.native_redemption_params_v33;
        if params.palw_tb1_carriage.is_none()
            || header.pow_algo_id != POW_ALGO_ID_TB1_CONTROL_V1
            || header.direct_parents() != [header.gc2_extension.security_parent]
            || !(2..=3).contains(&txs.len())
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
        let candidate = carriage_block::prepare(params, owner.state(), &history, header, txs, |point| view.get(point));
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
                profile.consensus_time(state.state().selected_rate_clock_ms()?.ok_or_else(invalid)?).map_err(io::Error::other)?.0;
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
                    Purpose::QueueFreeze | Purpose::PanelFreeze => return Err(invalid()),
                };
                let proof = carriage_block::decode(&h.palw_commitment)?;
                let [compute, transient, verification, io_bytes, transport, retained] = c.charge().resources.0;
                let operator = kaspa_consensus_core::palw_state_v2::palw_operator_id_v2(&a.keys[usize::from(statement.seat)]);
                Ok(Some(serde_json::json!({
                    "rulesId": statement.parent.rules, "carrier": carrier, "accepting": child,
                    "parent": statement.parent.block, "parentStateRoot": statement.parent.state_root,
                    "daa": h.daa_score, "blue": h.blue_score, "acceptingDaa": accepting.daa_score,
                    "acceptingBlue": accepting.blue_score, "acceptingClockMs": clock,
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
                })))
            })
        })
    }
}
