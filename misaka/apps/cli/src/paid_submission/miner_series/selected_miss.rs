//! A missed Ticket is not another prospective EXEC. Reconcile the retained
//! outcome against the selected registration without writing the outbox.
use super::super::{IntakeEnd, MinerTicketMiss, contains_signed_group, qf1_source_body};
use super::{Assignment, AssignmentPin, MinerInputs, award_receipts, error, registration_resume};
use crate::{CliError, wallet};
use kaspa_consensus_core::{
    Hash64,
    hashing::tx::hash,
    palw_model_market_v1::moe2::settlement::Moe2ExecSlot,
    palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    palw_state_v2::CertifiedExecReadError,
    palw_tb1::exec_close_carrier::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier},
    tx::Transaction,
};
use registration_resume::CertifiedAttempt;
use serde_json::{Value, json};
use std::path::Path;

pub(super) fn check_record(record: &MinerTicketMiss, attempt: &CertifiedAttempt) -> Result<(), CliError> {
    if (record.genesis, record.registration_tx, record.slot, record.close, record.certificate)
        != (attempt.genesis, attempt.registration_tx, attempt.slot, attempt.close, attempt.certificate)
    {
        return Err(error("local Ticket belongs to another certified mining attempt"));
    }
    Ok(())
}

pub(super) fn check_ticket(ticket: &[u8; 32], target: &[u8; 33]) -> Result<(), CliError> {
    let threshold = kaspa_consensus_core::palw_tb1::exec_registration::exec_target_threshold(target)
        .ok_or_else(|| error("invalid certified EXEC target"))?;
    if threshold.admits_ticket_be(ticket) {
        return Err(error("local miss Ticket qualifies under the signed registration"));
    }
    Ok(())
}

fn check_outcome(
    registration: &Path,
    slot_id: Hash64,
    attempt: &CertifiedAttempt,
    miss: &MinerTicketMiss,
) -> Result<(), CliError> {
    attempt.require_pair(registration, slot_id)?;
    let retained = registration_resume::outcome_path(registration, attempt.genesis, slot_id, attempt.slot);
    let record = MinerTicketMiss::read(&retained)?.ok_or_else(|| error("missing retained Ticket miss"))?;
    for entry in [&record, miss] {
        check_record(entry, attempt)?;
        if entry.ticket != miss.ticket {
            return Err(error("Ticket miss differs from its certified attempt or retained outcome"));
        }
    }
    Ok(())
}

fn accounted(bytes: Option<u64>, closed: bool) -> Result<bool, CliError> {
    match bytes {
        Some(0) => Err(error("empty selected EXEC material reservation")),
        Some(_) => Ok(true),
        None => Ok(closed),
    }
}

/// Recover only the exact signed slot. A crash after durable publication
/// may leave either public copy absent. Capacity review never restores it.
pub(in crate::paid_submission) fn local_outcome(
    node: &wallet::NodeView,
    directory: &Path,
    inputs: &MinerInputs,
    signed: Option<&super::super::SignedStage>,
) -> Result<(Option<MinerTicketMiss>, Option<super::super::SignedStage>), CliError> {
    let path = directory.join("original.json");
    let registration = directory.join("registration.json");
    let retained = if let Some(stage) = signed {
        let genesis = node.params.genesis.hash;
        let group =
            stage.transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
        let mut closes = group.iter().filter(|tx| tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
        let tx = closes.next().ok_or_else(|| error("sealed registration has no EXEC"))?;
        if closes.next().is_some() || stage.genesis != genesis {
            return Err(error("ambiguous sealed registration or wrong genesis"));
        }
        let proposed = ExecCloseCarrier::decode(&tx.payload, usize::from(u16::MAX), node.params.max_block_mass as usize)
            .map_err(|e| error(format!("invalid sealed EXEC: {e:?}")))?;
        let slot = inputs.miner.slot();
        let key = registration_resume::slot_attempt_id(&proposed, slot)?;
        if let Some(attempt) = CertifiedAttempt::recorded(&registration, genesis, hash(tx), slot)? {
            attempt.retained_outcome(&registration, key)?
        } else {
            registration_resume::check_outcome_guards(&registration, genesis, hash(tx), key, slot)?;
            None
        }
    } else {
        None
    };
    use award_receipts::original::{self, Local};
    match original::inspect(&path, retained)? {
        Local::Missing { miss } => Ok((miss, None)),
        Local::Original { stage, .. } => Ok((None, Some(stage))),
    }
}

pub(in crate::paid_submission) async fn reconcile(
    node: &wallet::NodeView,
    view: &PalwStateCarriageVerifiedV1,
    selector: Assignment,
    expected: Option<Hash64>,
    pin: Option<&AssignmentPin>,
    directory: &Path,
    miner: &Path,
    inputs: &MinerInputs,
    miss: &MinerTicketMiss,
) -> Result<Option<Value>, CliError> {
    let genesis = node.params.genesis.hash;
    let slot = inputs.miner.slot();
    let registration = directory.join("registration.json");
    let (assignment, selected) = award_receipts::retained_assignment(&view.state, genesis, selector, &registration, pin)?;
    if !selected {
        return Ok(None);
    }
    if expected != Some(assignment) {
        return Err(error("Ticket miss differs from the quoted assignment"));
    }
    let journal = registration_resume::journal_path(
        &registration,
        genesis,
        assignment,
        miner,
        &inputs.registration_bytes,
        &inputs.miner_bytes,
        inputs.signer_bytes.as_deref(),
        false,
    )?;
    let signed = award_receipts::read_registration(&journal, &registration)?.stage;
    let digest = super::signing_journal::digest(&signed)?;
    let group = signed.transactions.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    let mut closes = group.iter().filter(|tx| tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
    let tx = closes.next().ok_or_else(|| error("missing EXEC for retained Ticket miss"))?;
    if closes.next().is_some() || signed.genesis != genesis {
        return Err(error("ambiguous EXEC or wrong genesis for Ticket miss"));
    }
    let limit = node.params.max_block_mass as usize;
    let proposed = ExecCloseCarrier::decode(&tx.payload, usize::from(u16::MAX), limit)
        .map_err(|why| error(format!("invalid Ticket miss EXEC: {why:?}")))?;
    let slot_id = registration_resume::slot_attempt_id(&proposed, slot)?;
    let attempt = CertifiedAttempt { genesis, registration_tx: hash(tx), close: miss.close, certificate: miss.certificate, slot };
    check_outcome(&registration, slot_id, &attempt, miss)?;
    let state = &view.state;
    let (receipt, certificate) = match state.read_certified_exec(view.parent, attempt.close) {
        Ok(pair) => pair,
        Err(CertifiedExecReadError::MissingClose { .. } | CertifiedExecReadError::MissingCertificate { .. }) => return Ok(None),
        Err(why) => return Err(error(why)),
    };
    if certificate.certificate() != attempt.certificate
        || receipt.selected_parent() != signed.pinned_block
        || receipt.preparation_for(attempt.close) != Some(proposed.preparation)
        || state.tb1_common_preparation_assignment(proposed.preparation) != Some(assignment)
        || receipt.freeze_id != proposed.closure.commitment(signed.pinned_block)
    {
        return Err(error("Ticket miss belongs to another selected EXEC or assignment"));
    }
    let body = qf1_source_body(node, state, attempt.close).await?;
    // Follow-on manifests only authorize individual, fully signed EXEC groups.
    if !contains_signed_group(&body.transactions, &group) {
        return Err(error("selected EXEC lacks the signed Ticket miss registration"));
    }
    let (_, row, _) = ExecCloseCarrier::read_accepted_registration(&body, &receipt, slot)
        .map_err(|why| error(format!("invalid selected Ticket miss registration: {why:?}")))?;
    check_ticket(&miss.ticket, &row.target)?;
    if state.qf1_original_for_slot(attempt.close, slot).map_err(error)?.is_some() {
        return Err(error("retained miss has a selected Original"));
    }
    let reservation = Moe2ExecSlot {
        registration: row.key,
        slot,
        close: attempt.close,
        close_daa: body.header.daa_score,
        quote: row.quote.ok_or_else(|| error("Ticket miss lacks a paid EXEC quote"))?,
    }
    .reservation_key();
    let bytes = state.winner_work_material_bytes(reservation);
    // No release is inferred from a local miss. Only the committed parent
    // can prove that the final legal intake opportunity has passed.
    let closed = if bytes.is_none() && row.ticket_qualified_panel && state.qf1_panel_intake(attempt.close, view.parent).is_some()
    {
        let parent = state.last_point().ok_or_else(|| error("missing selected intake point"))?;
        state.tb1_prepared_mining_pair(proposed.preparation, view.parent).map_err(error)?.is_some_and(|rounds| {
            IntakeEnd::selected(
                parent.blue_score,
                parent.daa_score,
                rounds.panel().close_blue_score,
                row.post_final.map(|terms| terms.last_final_daa),
            )
            .is_some()
        })
    } else {
        false
    };
    if !accounted(bytes, closed)? {
        return Ok(None);
    }
    let current = award_receipts::read_registration(&journal, &registration)?.stage;
    if super::signing_journal::digest(&current)? != digest || directory.join("expired.json").try_exists().map_err(error)? {
        return Err(error("signed registration or expiry changed while checking the Ticket miss"));
    }
    check_outcome(&registration, slot_id, &attempt, miss)?;
    let (observed, _) = local_outcome(node, directory, inputs, Some(&current))?;
    if observed.is_none_or(|record| record.ticket != miss.ticket) {
        return Err(error("local Ticket changed during capacity review"));
    }
    Ok(Some(json!({"close":attempt.close,"certificate":attempt.certificate,"slot":slot,
        "reservation":reservation,"retainedBytes":bytes,"closedWithoutBooking":closed,
        "capacityAccounting":"no second EXEC; selected reservations remain charged"})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    #[test]
    fn recorded_ticket_is_bound_to_the_certified_attempt_and_exact_unsigned_threshold() {
        let a = CertifiedAttempt { genesis: h(1), registration_tx: h(2), slot: u64::MAX, close: h(3), certificate: h(4) };
        let miss = || MinerTicketMiss {
            genesis: h(1),
            registration_tx: h(2),
            slot: u64::MAX,
            close: h(3),
            certificate: h(4),
            ticket: [5; 32],
        };
        check_record(&miss(), &a).unwrap();
        for bad in [
            MinerTicketMiss { genesis: h(10), ..miss() },
            MinerTicketMiss { registration_tx: h(10), ..miss() },
            MinerTicketMiss { slot: u64::MAX - 1, ..miss() },
            MinerTicketMiss { close: h(10), ..miss() },
            MinerTicketMiss { certificate: h(10), ..miss() },
        ] {
            assert!(check_record(&bad, &a).is_err());
        }
        let mut target = [5; 33];
        target[0] = 0;
        check_ticket(&miss().ticket, &target).unwrap();
        target[32] += 1;
        assert!(check_ticket(&miss().ticket, &target).is_err());
        target[32] -= 2;
        check_ticket(&miss().ticket, &target).unwrap();
        target[0] = 1;
        assert!(check_ticket(&miss().ticket, &target).is_err());
        target[1..].fill(0);
        assert!(check_ticket(&[255; 32], &target).is_err());
    }

    #[test]
    fn detached_booking_without_closed_intake_cannot_remove_future_demand() {
        assert!(!accounted(None, false).unwrap());
        assert!(accounted(None, true).unwrap());
        assert!(accounted(Some(1), false).unwrap());
        assert!(accounted(Some(101), true).unwrap());
        assert!(accounted(Some(0), true).is_err());
    }

    fn fixture() -> (CertifiedAttempt, MinerTicketMiss, Hash64) {
        let h = Hash64::from_u64_word;
        let binding = CertifiedAttempt { genesis: h(1), registration_tx: h(2), slot: 3, close: h(4), certificate: h(5) };
        let miss =
            MinerTicketMiss { genesis: h(1), registration_tx: h(2), slot: 3, close: h(4), certificate: h(5), ticket: [7; 32] };
        (binding, miss, h(6))
    }

    #[test]
    fn missing_public_registration_never_replaces_both_certified_miss_guards() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("registration.json");
        let journal = dir.path().join("sealed.json");
        let (attempt, miss, key) = fixture();
        let outcome = registration_resume::outcome_path(&output, attempt.genesis, key, attempt.slot);
        let h = Hash64::from_u64_word;
        let sealed = json!({"genesis":attempt.genesis,"pinned_block":h(2),"source_parent":h(3),"transactions":[]});
        std::fs::write(&journal, sealed.to_string()).unwrap();
        std::fs::write(&outcome, serde_json::to_vec(&miss).unwrap()).unwrap();
        let record = award_receipts::read_registration(&journal, &output).unwrap();
        assert_eq!(record.source(), "retainedJournal");
        attempt.reserve(&output).unwrap();
        assert!(check_outcome(&output, key, &attempt, &miss).is_err());
        CertifiedAttempt { registration_tx: key, ..attempt }.reserve(&output).unwrap();
        check_outcome(&output, key, &attempt, &miss).unwrap();
        assert!(!output.exists());
        assert_eq!(std::fs::read(&outcome).unwrap(), serde_json::to_vec(&miss).unwrap());
    }

    #[test]
    fn miss_needs_both_guards_and_the_same_durable_ticket() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("registration.json");
        let (attempt, mut miss, key) = fixture();
        let outcome = registration_resume::outcome_path(&file, attempt.genesis, key, attempt.slot);
        let verify = |record: &MinerTicketMiss| check_outcome(&file, key, &attempt, record);
        attempt.reserve(&file).unwrap();
        assert!(verify(&miss).is_err());
        CertifiedAttempt { registration_tx: key, ..attempt }.reserve(&file).unwrap();
        assert!(verify(&miss).is_err());
        assert!(!outcome.exists());
        std::fs::write(&outcome, serde_json::to_vec(&miss).unwrap()).unwrap();
        verify(&miss).unwrap();
        miss.ticket[0] ^= 1;
        assert!(verify(&miss).is_err());
        miss.ticket[0] ^= 1;
        miss.certificate = Hash64::from_u64_word(35);
        assert!(verify(&miss).is_err());
        std::fs::write(&outcome, serde_json::to_vec(&miss).unwrap()).unwrap();
        assert!(verify(&miss).is_err());
    }

    #[test]
    fn conflicting_miss_cannot_replace_a_retained_original() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("registration.json");
        let (attempt, miss, key) = fixture();
        attempt.reserve(&file).unwrap();
        CertifiedAttempt { registration_tx: key, ..attempt }.reserve(&file).unwrap();
        let outcome = registration_resume::outcome_path(&file, attempt.genesis, key, attempt.slot);
        let other = br#"{"transactions":[],"pinned_block":"different"}"#;
        std::fs::write(&outcome, other).unwrap();
        assert!(check_outcome(&file, key, &attempt, &miss).is_err());
        assert_eq!(std::fs::read(&outcome).unwrap().as_slice(), other);
    }
}
