//! A retained slot outcome is written before the public outbox. A reward
//! inspection may use it but must never restore, reserve or submit anything.
use super::{CliError, Path, SignedStage, error, follow_on, registration_resume, signing_journal};
use crate::paid_submission::MinerTicketMiss;
use registration_resume::Outcome;

pub(in crate::paid_submission::miner_series) enum Local {
    Missing { miss: Option<MinerTicketMiss> },
    Original { stage: SignedStage, digest: String, source: &'static str },
}

pub(in crate::paid_submission::miner_series) fn inspect(path: &Path, retained: Option<Outcome>) -> Result<Local, CliError> {
    let outbox = signing_journal::read_bytes(path, 64 << 20)?;
    let miss = MinerTicketMiss::read(&registration_resume::miss_path(path))?;
    match (retained, outbox) {
        (Some(Outcome::Miss(_)), Some(_)) => Err(error("paid Original conflicts with the retained ticket miss")),
        (Some(Outcome::Miss(record)), None) => {
            if let Some(miss) = miss && signing_journal::digest(&miss)? != signing_journal::digest(&record)? {
                return Err(error("exported ticket miss differs from its retained outcome"));
            }
            Ok(Local::Missing { miss: Some(record) })
        }
        (None, None) => Ok(Local::Missing { miss }),
        (_, _) if miss.is_some() => Err(error("both a paid Original and a ticket miss exist")),
        (Some(Outcome::Original(stage)), None) => {
            // Same serialization as registration_resume::restore_outcome.
            let digest = follow_on::sha(&serde_json::to_vec(&stage).map_err(error)?);
            Ok(Local::Original { stage, digest, source: "retainedOutcome" })
        }
        (retained, Some(bytes)) => {
            let stage: SignedStage = serde_json::from_slice(&bytes).map_err(error)?;
            if let Some(Outcome::Original(saved)) = retained
                && signing_journal::digest(&saved)? != signing_journal::digest(&stage)?
            {
                return Err(error("exported Original differs from the retained signed group"));
            }
            Ok(Local::Original { stage, digest: follow_on::sha(&bytes), source: "outbox" })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::Hash64;

    fn stage(parent: u64) -> SignedStage {
        let h = Hash64::from_u64_word;
        serde_json::from_value(serde_json::json!({
            "genesis":h(1),"pinned_block":h(2),"source_parent":h(parent),"transactions":[]
        })).unwrap()
    }

    #[test]
    fn reward_view_recovers_only_the_same_original_without_republishing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original.json");
        let retained = || Some(Outcome::Original(stage(3)));
        let original = serde_json::to_vec(&stage(3)).unwrap();
        let Local::Original { digest, source, .. } = inspect(&path, retained()).unwrap() else { panic!() };
        assert_eq!(source, "retainedOutcome");
        assert_eq!(digest, follow_on::sha(&original));
        assert!(!path.exists());
        std::fs::write(&path, &original).unwrap();
        for result in [None, retained()] {
            let Local::Original { digest: exported, source, .. } = inspect(&path, result).unwrap() else { panic!() };
            assert_eq!(source, "outbox");
            assert_eq!(digest, exported);
        }
        assert!(inspect(&path, Some(Outcome::Original(stage(4)))).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }

    #[test]
    fn a_miss_cannot_coexist_with_a_retained_or_exported_original() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original.json");
        let miss = registration_resume::miss_path(&path);
        let h = Hash64::from_u64_word;
        let lost = |value| MinerTicketMiss {
            genesis:h(1),registration_tx:h(2),close:h(3),certificate:h(4),slot:5,ticket:[value;32],
        };
        assert!(matches!(inspect(&path,Some(Outcome::Miss(lost(6)))).unwrap(), Local::Missing { miss:Some(_) }));
        assert!(!miss.exists());
        std::fs::write(&miss,serde_json::to_vec(&lost(6)).unwrap()).unwrap();
        assert!(inspect(&path,Some(Outcome::Original(stage(3)))).is_err());
        assert!(inspect(&path,Some(Outcome::Miss(lost(7)))).is_err());
        std::fs::write(&path,serde_json::to_vec(&stage(3)).unwrap()).unwrap();
        assert!(inspect(&path,Some(Outcome::Miss(lost(6)))).is_err());
        assert!(inspect(&path,None).is_err());
    }
}
