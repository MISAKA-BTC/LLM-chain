//! Under the series lease, recover the same public result a worker would
//! have exported before a crash. Never infer selection, allocate an attempt,
//! or reopen an expired mining window from these local files.
use super::{Assignment, Hash64, JobGuard, MinerInputs, Path, error, registration_resume};
use crate::{CliResult, paid_submission::registration_resume::CertifiedAttempt};
use kaspa_consensus_core::{
    hashing::tx::hash, palw_tb1::exec_close_carrier::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier}, tx::Transaction,
};

pub(super) fn recover(
    directory: &Path, genesis: Hash64, selector: Assignment, miner: &Path, inputs: &MinerInputs, visible: bool,
) -> CliResult {
    let registration = directory.join("registration.json");
    let pin = JobGuard::recorded_assignment(directory, genesis)?;
    let assignment = match selector {
        Assignment::Exact(id) => {
            if pin.as_ref().is_some_and(|pin| pin.assignment != id) {
                return Err(error("saved miner assignment differs from its result directory"));
            }
            id
        }
        Assignment::Successor { .. } | Assignment::Eligible { .. } => match selector.recorded_identity(genesis, &registration)? {
            Some((id, authority)) => {
                if let Some(pin) = &pin { super::check_assignment_pin(pin, id, Some(authority))?; }
                id
            }
            None if !visible && pin.is_none() => return Ok(()),
            None => return Err(error("saved miner result lacks its original successor binding")),
        },
    };
    let journal = registration_resume::journal_path(&registration, genesis, assignment, miner,
        &inputs.registration_bytes, &inputs.miner_bytes, inputs.signer_bytes.as_deref(), inputs.route.shared())?;
    let Some(record) = original_stage(&journal, &registration, visible)? else { return Ok(()) };
    if record.stage.genesis != genesis {
        return Err(error("retained miner registration belongs to another genesis"));
    }
    let mut carriers = record.stage.transactions.iter().filter(|tx| tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
    let tx = Transaction::try_from(carriers.next().ok_or_else(|| error("missing retained EXEC carrier"))?.clone()).map_err(error)?;
    if carriers.next().is_some() {
        return Err(error("ambiguous retained EXEC carriers"));
    }
    // The local journal already enforces the byte bound. Network mass
    // and selected acceptance are checked separately by each live duty.
    let close = ExecCloseCarrier::decode(&tx.payload, usize::from(u16::MAX), tx.payload.len())
        .map_err(|why| error(format!("invalid retained EXEC registration: {why:?}")))?;
    let slot = inputs.miner.slot();
    let slot_id = registration_resume::slot_attempt_id(&close, slot)?;
    let signed_tx = hash(&tx);
    registration_resume::check_outcome_guards(&registration, genesis, signed_tx, slot_id, slot)?;
    if !record.linked { record.publish(&journal, &registration)?; }
    export(&registration, &directory.join("original.json"), genesis, signed_tx, slot_id, slot)
}

fn original_stage(journal: &Path, registration: &Path, required: bool)
    -> Result<Option<registration_resume::RegistrationRecord>, crate::CliError>
{
    let stage = registration_resume::inspect(journal, registration)?;
    if required && stage.is_none() {
        return Err(error("retained miner result has no signed registration"));
    }
    Ok(stage)
}

fn export(registration: &Path, output: &Path, genesis: Hash64, tx: Hash64, slot_id: Hash64, slot: u64) -> CliResult {
    registration_resume::check_outcome_guards(registration, genesis, tx, slot_id, slot)?;
    let Some(attempt) = CertifiedAttempt::recorded(registration, genesis, tx, slot)? else {
        // A registration alone is still pending; an exported result without
        // its reservation cannot be passed to a successor or archive.
        return registration_resume::check_empty_outcome(output);
    };
    attempt.restore_outcome(registration, slot_id, output)?;
    if output.try_exists().map_err(error)? || registration_resume::miss_path(output).try_exists().map_err(error)? {
        attempt.require_pair(registration, slot_id)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paid_submission::{SignedStage, unsigned_committee_carrier, write_new_json};
    use kaspa_consensus_core::{palw_model_market_v1::moe2::award_reference::Moe2AwardReference, palw_tb1::qf1_original_carrier::TAG};
    use std::fs;

    #[test]
    fn expiry_alone_never_creates_a_registration_but_recovers_a_lost_link() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let journal = dir.path().join("signed.json");
        let public = dir.path().join("registration.json");
        assert!(original_stage(&journal, &public, false).unwrap().is_none());
        assert!(original_stage(&journal, &public, true).is_err());
        assert!(!public.exists());
        let h = Hash64::from_u64_word;
        let stage = serde_json::json!({"genesis":h(1),"pinned_block":h(2),"source_parent":h(3),"transactions":[]});
        fs::write(&journal, serde_json::to_vec(&stage).unwrap()).unwrap();
        let record = original_stage(&journal, &public, false).unwrap().unwrap();
        assert_eq!(record.stage.genesis, h(1));
        assert!(!public.exists());
        record.publish(&journal, &public).unwrap();
        assert_eq!(fs::metadata(&public).unwrap().ino(), fs::metadata(&journal).unwrap().ino());
        fs::remove_file(&public).unwrap();
        fs::copy(&journal, &public).unwrap();
        assert!(original_stage(&journal, &public, false).is_err());
    }

    #[test]
    fn expired_series_recovers_the_sealed_original_without_reopening_mining() {
        let dir = tempfile::tempdir().unwrap();
        let registration = dir.path().join("registration.json");
        let output = dir.path().join("original.json");
        let expiry = dir.path().join("expired.json");
        fs::write(&expiry, b"fixed").unwrap();
        let h = Hash64::from_u64_word;
        let attempt = CertifiedAttempt { genesis:h(1), registration_tx:h(2), slot:3, close:h(4), certificate:h(5) };
        let slot = CertifiedAttempt { registration_tx:h(6), ..attempt };
        let sealed = registration_resume::outcome_path(&registration,h(1),h(6),3);
        let job = Moe2AwardReference { claim:h(7), attempt:[8;32], close:h(4), slot:3, reservation:h(9) };
        let tx = |body| kaspa_rpc_core::RpcTransaction::from(&unsigned_committee_carrier(body, None));
        let original: SignedStage = serde_json::from_value(serde_json::json!({
            "genesis":h(1),"pinned_block":h(11),"source_parent":h(12),"transactions":[tx(TAG.to_vec()),tx(job.encode().to_vec())]
        })).unwrap();
        let recover = || export(&registration, &output, h(1), h(2), h(6), 3);
        recover().unwrap();
        assert!(!output.exists());
        write_new_json(&sealed, &original).unwrap();
        assert!(recover().is_err());
        attempt.reserve(&registration).unwrap();
        assert!(recover().is_err());
        assert!(!output.exists());
        slot.reserve(&registration).unwrap();
        recover().unwrap();
        recover().unwrap();
        assert_eq!(fs::read(&output).unwrap(), fs::read(&sealed).unwrap());
        assert_eq!(fs::read(&expiry).unwrap(), b"fixed");
        fs::write(&output, b"conflict").unwrap();
        assert!(recover().is_err());
        assert_eq!(fs::read(&output).unwrap(), b"conflict");
    }
}
