//! A local miss file records a Ticket. Its numerical comparison can be
//! checked against the selected slot without asserting how it was computed.
//! Never create or restore the attempt guards from a read-only review.
use super::super::selected_miss::{check_record, check_ticket};
use super::*;
use crate::paid_submission::MinerTicketMiss;
use kaspa_consensus_core::{
    palw_model_market_v1::moe2::settlement::Moe2ExecSlot, palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    palw_state_v2::CertifiedExecReadError,
};
use registration_resume::CertifiedAttempt;

pub(super) struct Request<'a> {
    pub attempt: &'a CertifiedAttempt,
    pub slot_id: Hash64,
    pub assignment: Hash64,
    pub selected: bool,
    pub parent: Hash64,
    pub shared: bool,
    pub group: &'a [Transaction],
    pub proposed: &'a ExecCloseCarrier<'a>,
    pub registration: &'a Path,
    pub miss: Option<&'a MinerTicketMiss>,
    pub retained: bool,
}

impl Request<'_> {
    fn paired(&self) -> Result<bool, CliError> {
        let a = self.attempt;
        a.require_recorded(self.registration)?;
        let Some(slot) = CertifiedAttempt::recorded(self.registration, a.genesis, self.slot_id, a.slot)? else {
            return Ok(false);
        };
        if (slot.close, slot.certificate) != (a.close, a.certificate) {
            return Err(error("registration and slot refer to different EXEC certificates"));
        }
        Ok(true)
    }

    pub(super) async fn review(&self, node: &wallet::NodeView, view: &PalwStateCarriageVerifiedV1) -> Result<Value, CliError> {
        let a = self.attempt;
        if let Some(record) = self.miss {
            check_record(record, a)?;
        }
        let report = |status: &str, slot: Option<Value>| {
            json!({
                "status":status,"parent":view.parent,"stateRoot":view.state_root,"parentDaa":view.parent_daa.to_string(),
                "assignment":self.assignment,"registrationTxHash":a.registration_tx,"close":a.close,"slot":a.slot.to_string(),
                "certificate":a.certificate,"selectedSlot":slot,"freshSignatureAllowed":false
            })
        };
        if !self.paired()? {
            return Ok(report("slotGuardUnavailable", None));
        }
        if self.miss.is_some() && !self.retained {
            return Ok(report("outcomeUnavailable", None));
        }
        if !self.selected {
            return Ok(report("assignmentDetached", None));
        }
        let (receipt, certificate) = match view.state.read_certified_exec(view.parent, a.close) {
            Ok(pair) => pair,
            Err(CertifiedExecReadError::MissingClose { .. }) => return Ok(report("closeUnobserved", None)),
            Err(CertifiedExecReadError::MissingCertificate { .. }) => return Ok(report("certificateUnobserved", None)),
            Err(e) => return Err(error(e)),
        };
        if certificate.certificate() != a.certificate {
            return Ok(report("certificateChanged", None));
        }
        if receipt.selected_parent() != self.parent
            || receipt.preparation_for(a.close) != Some(self.proposed.preparation)
            || (!self.shared && receipt.freeze_id != self.proposed.closure.commitment(self.parent))
        {
            return Err(error("certified EXEC differs from the registered attempt"));
        }
        match view.state.tb1_common_preparation_assignment(self.proposed.preparation) {
            None => return Ok(report("assignmentUnobserved", None)),
            Some(id) if id != self.assignment => return Ok(report("assignmentChanged", None)),
            _ => {}
        }
        let Some(block) = review_source(node, &view.state, a.close).await? else {
            return Ok(report("closeBodyUnavailable", None));
        };
        let matches = if self.shared {
            ExecCloseCarrier::from_block(&block, usize::from(u16::MAX), node.params.max_block_mass as usize)
                .map_err(|e| error(format!("invalid shared EXEC for attempt: {e:?}")))?
                .contains_signed_slot(self.proposed, a.slot)
        } else {
            contains_signed_group(&block.transactions, self.group)
        };
        if !matches {
            return Err(error("selected EXEC lacks the original signed slot"));
        }
        let (_, row, _) = ExecCloseCarrier::read_accepted_registration(&block, &receipt, a.slot)
            .map_err(|e| error(format!("invalid certified EXEC registration: {e:?}")))?;
        let (_, proposed) = self.proposed.proposed_registration(a.slot).map_err(|_| error("missing proposed slot"))?;
        if row.key != proposed.key {
            return Err(error("selected registration key changed"));
        }
        if let Some(record) = self.miss {
            check_ticket(&record.ticket, &row.target)?;
        }
        let intake = view.state.qf1_panel_intake(a.close, view.parent).is_some();
        let original = view.state.qf1_original_for_slot(a.close, a.slot).map_err(error)?;
        let status = if original.is_some() {
            "originalRequiresReconciliation"
        } else if !intake {
            "intakeUnobserved"
        } else if self.miss.is_some() {
            "recordedTicketMissesTarget"
        } else {
            "noLocalResult"
        };
        let mut contract = misaka_palw_sdk::registered_execution::observe(
            &node.params,
            &view.state,
            &row,
            misaka_palw_sdk::registered_execution::Context::Accepted,
        )
        .map_err(error)?;
        if let Some(doc) = &mut contract {
            doc["stateRoot"] = json!(view.state_root);
        }
        let reservation = Moe2ExecSlot {
            registration: row.key,
            slot: a.slot,
            close: a.close,
            close_daa: block.header.daa_score,
            quote: row.quote.ok_or_else(|| error("missing certified EXEC quote"))?,
        }
        .reservation_key();
        let selected = json!({
            "reservation":reservation,"retainedBytes":view.state.winner_work_material_bytes(reservation).map(|n|n.to_string()),
            "registrationKey":Hash64::from_bytes(row.key),"model":row.class_id,"artifact":row.model_root,
            "preparation":row.preparation,"openDaa":row.open_daa.to_string(),
            "deadlineExclusiveDaa":row.deadline_exclusive_daa.to_string(),
            "difficulty":row.difficulty,"targetHex":faster_hex::hex_string(&row.target),
            "ticketHex":self.miss.map(|r|faster_hex::hex_string(&r.ticket)),
            "intakeObserved":intake,"original":original.map(|(claim,r)|json!({"claim":claim,"block":r.original_block})),
            "executionContract":contract
        });
        Ok(report(status, Some(selected)))
    }
}

/// Local files are independent of the RPC publication. Reopen them after
/// the last awaited operation, including service payment reconciliation.
pub(super) struct Guard {
    journal: std::path::PathBuf,
    registration: std::path::PathBuf,
    original: std::path::PathBuf,
    registration_digest: Hash64,
    linked: bool,
    attempt: CertifiedAttempt,
    slot_id: Hash64,
    paired: bool,
    retained: bool,
    miss: Option<Hash64>,
    expired: bool,
}

impl Request<'_> {
    pub(super) fn guard(
        &self,
        journal: &Path,
        original: &Path,
        registration_digest: Hash64,
        linked: bool,
        expired: bool,
    ) -> Result<Guard, CliError> {
        Ok(Guard {
            journal: journal.into(),
            registration: self.registration.into(),
            original: original.into(),
            registration_digest,
            linked,
            attempt: CertifiedAttempt { ..*self.attempt },
            slot_id: self.slot_id,
            paired: self.paired()?,
            retained: self.retained,
            miss: self.miss.map(signing_journal::digest).transpose()?,
            expired,
        })
    }
}

impl Guard {
    pub(super) fn check(&self) -> CliResult {
        let stale = || error("mining attempt changed during the reward review; repeat the selected read");
        let record = read_registration(&self.journal, &self.registration)?;
        if record.linked != self.linked || signing_journal::digest(&record.stage)? != self.registration_digest {
            return Err(stale());
        }
        let a = &self.attempt;
        a.require_recorded(&self.registration)?;
        let slot = CertifiedAttempt::recorded(&self.registration, a.genesis, self.slot_id, a.slot)?;
        if slot.is_some() != self.paired || slot.is_some_and(|s| (s.close, s.certificate) != (a.close, a.certificate)) {
            return Err(stale());
        }
        let outcome = a.retained_outcome(&self.registration, self.slot_id)?;
        if self.retained != outcome.is_some()
            || self.expired != self.original.with_file_name("expired.json").try_exists().map_err(error)?
        {
            return Err(stale());
        }
        match original::inspect(&self.original, outcome)? {
            original::Local::Missing { miss } if miss.as_ref().map(signing_journal::digest).transpose()? == self.miss => Ok(()),
            _ => Err(stale()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attempt_guard_rejects_late_results_and_slot_guard_changes() {
        let h = Hash64::from_u64_word;
        let tmp = tempfile::tempdir().unwrap();
        let registration = tmp.path().join("registration.json");
        let journal = tmp.path().join("journal");
        let original = tmp.path().join("original.json");
        let stage: SignedStage = serde_json::from_value(json!({"genesis":h(1),"pinned_block":h(2),
            "source_parent":h(3),"transactions":[]}))
        .unwrap();
        std::fs::write(&journal, serde_json::to_vec(&stage).unwrap()).unwrap();
        let attempt = CertifiedAttempt { genesis: h(1), registration_tx: h(4), slot: 7, close: h(5), certificate: h(6) };
        attempt.reserve(&registration).unwrap();
        let guard = Guard {
            journal,
            registration,
            original,
            registration_digest: signing_journal::digest(&stage).unwrap(),
            linked: false,
            slot_id: h(8),
            paired: false,
            retained: false,
            miss: None,
            expired: false,
            attempt,
        };
        guard.check().unwrap();
        CertifiedAttempt { registration_tx: h(8), ..guard.attempt }.reserve(&guard.registration).unwrap();
        assert!(guard.check().is_err());
        let guard = Guard { paired: true, ..guard };
        guard.check().unwrap();
        let miss =
            MinerTicketMiss { genesis: h(1), registration_tx: h(4), slot: 7, close: h(5), certificate: h(6), ticket: [1; 32] };
        std::fs::write(registration_resume::miss_path(&guard.original), serde_json::to_vec(&miss).unwrap()).unwrap();
        assert!(guard.check().is_err());
        let guard = Guard { miss: Some(signing_journal::digest(&miss).unwrap()), ..guard };
        guard.check().unwrap();
        std::fs::write(guard.original.with_file_name("expired.json"), b"{}").unwrap();
        assert!(guard.check().is_err());
        assert!(!guard.original.exists() && !guard.registration.exists());
    }
}
