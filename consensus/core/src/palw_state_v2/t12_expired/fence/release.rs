//! Resolve the same pinned identities before opening a DB, including an
//! empty one. Neither this decoder nor the old calendar is a checkpoint.
//! Ownership, expiry finality and consumption remain selected-chain checks.
use super::*;
use crate::{Hash, palw_tb1::common_rebootstrap::CommonRecoveryReceipt};

// Public G1 receipt (block, parent, terms), taken from the incident rows.
// Reuse its calendar only. Never construct a synthetic Incident or state.
const INITIAL_SHA3: &str =
    "560862d7e448b4e4de1f8152affaa03ab8ae79f17df2294d9bafecdf9801b4b5e75f0bae87fa1ace5cb2661b35ef5d4bdae4d8eb5d70bf5515e33a507814be66";

#[derive(Clone, Copy)]
struct Release<'a> {
    rule: Hash64,
    activation: u64,
    contract: Hash64,
    descriptor: &'a [u8],
    initial: &'a [u8],
    params: Hash,
    schedule: Hash,
}

// Setting a release requires a separate reviewed distribution. A JSON
// override may request the ID but cannot supply or replace any of its pins.
const DISTRIBUTION: Option<Release<'static>> = None;

pub(crate) fn apply_release(prior: &Params, requested: Hash64) -> io::Result<Params> {
    DISTRIBUTION
        .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "no T12 replacement contract compiled"))?
        .resolve(prior, requested)
}

impl Release<'_> {
    fn resolve(&self, prior: &Params, requested: Hash64) -> io::Result<Params> {
        if prior.palw_t12_enrollment.is_some()
            || !profile(prior)
            || self.contract != requested
            || self.rule != EnrollmentFence::rule_id()
            || self.initial.len() != 1580
            || Hash64::from_bytes(Sha3_512::digest(self.initial).into()).to_string() != INITIAL_SHA3
        {
            return Err(invalid());
        }
        let receipt: CommonRecoveryReceipt = borsh::from_slice(self.initial)?;
        let calendar = proposal::Calendar {
            id: INCIDENT.parse().map_err(|_| invalid())?,
            initial: &receipt.terms,
            generation_rule: prior.palw_tb1_generation.ok_or_else(invalid)?.id(),
        };
        let next = EnrollmentFence::from_calendar(prior, calendar, self.activation, self.contract, self.descriptor)?;
        if next.consensus_params_id() != self.params || next.consensus_schedule_id() != self.schedule {
            return Err(invalid());
        }
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::params::{OverrideParams, palw_t12_shipped_params},
        palw_state_v2::t12_expired::tests::{params, public_rows},
    };

    #[test]
    fn empty_db_config_matches_selected_review_but_grants_no_right() {
        let prior = params();
        let selected_state = public_rows();
        let incident = selected(&prior, &selected_state).unwrap().unwrap();
        let draft = Draft::derive(
            &incident,
            EnrollmentFence::rule_id(),
            40000,
            40001,
            150000,
            proposal::anchor(),
            [1, 2, 3, 4].map(Hash64::from_u64_word),
        )
        .unwrap();
        let id = draft.id().unwrap();
        let bytes = borsh::to_vec(&draft).unwrap();
        let reviewed = EnrollmentFence::candidate(&prior, &selected_state, 40000, id, &bytes).unwrap();
        let initial = borsh::to_vec(&selected_state.tb1_common_initial_recovery().unwrap().unwrap()).unwrap();
        let release = Release {
            rule: EnrollmentFence::rule_id(),
            activation: 40000,
            contract: id,
            descriptor: &bytes,
            initial: &initial,
            params: reviewed.consensus_params_id(),
            schedule: reviewed.consensus_schedule_id(),
        };
        let cold = release.resolve(&prior, id).unwrap();
        assert_eq!(cold.consensus_params_id_at_role_cut(39999), prior.consensus_params_id());
        assert_eq!(cold.consensus_params_id(), reviewed.consensus_params_id());
        assert_eq!(cold.consensus_schedule_id(), reviewed.consensus_schedule_id());
        assert!(selected(&cold, &PalwChainStateV2::genesis()).ok().flatten().is_none());
        assert!(release.resolve(&cold, id).is_err());
        assert!(release.resolve(&palw_t12_shipped_params(), id).is_err());
        assert!(release.resolve(&prior, Hash64::default()).is_err());
        let mut changed = initial.clone();
        changed[0] ^= 1;
        let mut wrong = bytes.clone();
        *wrong.last_mut().unwrap() ^= 1;
        for invalid in [
            Release { rule: Hash64::default(), ..release },
            Release { initial: &changed, ..release },
            Release { activation: 40001, ..release },
            Release { descriptor: &wrong, ..release },
            Release { params: prior.consensus_params_id(), ..release },
            Release { schedule: prior.consensus_schedule_id(), ..release },
        ] {
            assert!(invalid.resolve(&prior, id).is_err());
        }

        let original = OverrideParams::from(prior.clone());
        assert!(serde_json::to_value(&original).unwrap().get("palw_t12_enrollment_id").is_none());
        let overlay = OverrideParams::from(cold);
        let roundtrip: OverrideParams = serde_json::from_slice(&serde_json::to_vec(&overlay).unwrap()).unwrap();
        assert_eq!(roundtrip.palw_t12_enrollment_id, Some(id));
        // Even a valid reviewer-produced descriptor is not an approved release.
        assert!(apply_release(&prior, id).is_err());
        assert!(palw_t12_shipped_params().override_params(roundtrip).is_err());
    }
}
