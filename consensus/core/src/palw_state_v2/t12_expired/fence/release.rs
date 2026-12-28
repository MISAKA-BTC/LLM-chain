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

// Only the public Testnet12 incident at DAA 36536. The ID is opt-in.
// Keep reviewed IDs independent of the local implementation of the rule.
const CONTRACT: &str =
    "bd5392178c9a3f04b59397452c053f684bcaee9549a70b2557760d22f4f4d6573cef0b207006d77ad3ed267545d26da0fa9c1a96c8470f60c959b6c64e78c642";
const RULE: &str =
    "3cbbfece8640ad433b0ef3d5d9905be4edcb57fcb60aa6e7d24c2a6785c5e893c043917b059d7b32ac52dd9c12b45e20b03d181fb5b494c84afdd19d68e5808f";
const PARAMS: &str = "c69f677de8debded4b28046ae6a22ff37be64a6c676987ff46a030378f37ef46";
const SCHEDULE: &str = "f2c2eb2d48a0fce68d5d21739b723247dc9218183fcd51a5018655682899fb70";

pub(crate) fn apply_release(prior: &Params, requested: Hash64) -> io::Result<Params> {
    Release {
        rule: RULE.parse().map_err(|_| invalid())?,
        activation: 37500,
        contract: CONTRACT.parse().map_err(|_| invalid())?,
        descriptor: include_bytes!("enrollment-37500.borsh"),
        initial: include_bytes!("initial-36536-incident.borsh"),
        params: PARAMS.parse().map_err(|_| invalid())?,
        schedule: SCHEDULE.parse().map_err(|_| invalid())?,
    }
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
    fn incident_37500_is_opt_in_and_matches_the_selected_public_receipt() {
        let prior = params();
        let id = CONTRACT.parse().unwrap();
        let rows = public_rows();
        let initial = rows.tb1_common_initial_recovery().unwrap().unwrap();
        assert_eq!(borsh::to_vec(&initial).unwrap(), include_bytes!("initial-36536-incident.borsh").as_slice());
        let bytes = include_bytes!("enrollment-37500.borsh");
        let draft: Draft = borsh::from_slice(bytes).unwrap();
        assert_eq!(draft.id().unwrap(), id);
        assert_eq!((draft.fence, draft.terms.valid_from_daa, draft.enrollment_end), (37500, 37500, 37516));
        assert_eq!(draft.terms.plan.rounds[0].vss_and_freeze_blue[0], 141909 + 135);
        let selected = EnrollmentFence::candidate(&prior, &rows, 37500, id, bytes).unwrap();
        let mut overlay = OverrideParams::from(prior.clone());
        assert!(overlay.palw_t12_enrollment_id.is_none());
        overlay.palw_t12_enrollment_id = Some(id);
        let cold = palw_t12_shipped_params().override_params(overlay).unwrap();
        assert_eq!(cold.consensus_params_id(), selected.consensus_params_id());
        assert_eq!(cold.consensus_schedule_id(), selected.consensus_schedule_id());
        assert_eq!(cold.consensus_params_id_at_role_cut(37499), prior.consensus_params_id());
        assert_eq!(cold.consensus_params_id_at_role_cut(37500), selected.consensus_params_id());
        assert!(apply_release(&cold, id).is_err());
        assert!(apply_release(&prior, Hash64::default()).is_err());
        assert!(apply_release(&palw_t12_shipped_params(), id).is_err());
        // An empty DB has no selected point. No release may turn this
        // into a successful incident lookup or an enrollment right.
        assert!(matches!(
            super::selected(&cold, &PalwChainStateV2::genesis()),
            Err(error) if error.kind() == io::ErrorKind::InvalidData
        ));
        assert!(super::selected(&cold, &rows).unwrap().is_some());
        let expired: Hash64 =
            "01ee52e108044d2ad57e0368d8e20d79c2bef16afa336295b84fe5aa8bcc8c8963ec671f56fb0d5774fe52eeeadb8c80a4828346ba2c2760aebc5aa1c98348ad".parse().unwrap();
        assert!(apply_release(&prior, expired).is_err());
    }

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
        assert!(matches!(
            selected(&cold, &PalwChainStateV2::genesis()),
            Err(error) if error.kind() == io::ErrorKind::InvalidData
        ));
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
