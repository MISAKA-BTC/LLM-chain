//! The one-time public T12 MAD2 boundary preserves the complete legacy preimage.
use super::Params;
use crate::{palw_mode_v2::PalwModeV2Error, palw_tb1::mad2_first::FirstEnrollmentV1};

impl Params {
    pub fn mad2_first_predecessor(&self) -> Option<&Self> {
        self.palw_mad2_first_predecessor.as_deref()
    }

    pub fn install_mad2_first_activation(&mut self, value: FirstEnrollmentV1) -> Result<(), String> {
        if let Some(installed) = self.palw_mad2_first {
            if installed != value {
                return Err("an installed MAD2 first enrollment cannot be replaced".into());
            }
            return self.validate_palw_v2().map_err(|err| err.to_string());
        }
        if self.palw_public_court.is_some() || self.palw_public_gc2.is_some() || self.palw_common_role_release_v2.is_some() {
            return Err("MAD2 first enrollment must be installed before public Court, GC2 and ROLE release successors".into());
        }
        value.validate_against_params(self)?;
        self.validate_palw_v2().map_err(|err| err.to_string())?;
        let mut next = self.clone();
        next.palw_mad2_first = Some(value);
        next.palw_mad2_first_predecessor = Some(Box::new(self.clone()));
        next.validate_palw_v2().map_err(|err| err.to_string())?;
        *self = next;
        Ok(())
    }

    pub(super) fn validate_mad2_first_predecessor(&self) -> Result<(), PalwModeV2Error> {
        use PalwModeV2Error::Invalid;
        let bad = Invalid("MAD2 first enrollment differs from its exact predecessor");
        let (stage, prior) = match (self.palw_mad2_first, self.mad2_first_predecessor()) {
            (None, None) => return Ok(()),
            (Some(stage), Some(prior)) => (stage, prior),
            _ => return Err(bad),
        };
        if prior.palw_mad2_first.is_some()
            || prior.mad2_first_predecessor().is_some()
            || prior.palw_public_court.is_some()
            || prior.palw_public_gc2.is_some()
            || prior.palw_common_role_release_v2.is_some()
            || stage.validate_against_params(prior).is_err()
        {
            return Err(bad);
        }
        prior.validate_palw_v2()?;

        let at = stage.activation_daa;
        let without_stage = |params: &Self| {
            let mut result = params.clone();
            result.palw_mad2_first = None;
            result.palw_mad2_first_predecessor = None;
            result
        };
        let current = without_stage(self);
        if at == 0
            || at == u64::MAX
            || current.fence_schedule_v1().contains(&at)
            || current.palw_annual_catalog_activations_v1().contains(&at)
            || current.palw_fences_v1().iter().any(|(_, fence)| fence.is_some_and(|f| f.daa_score() == at))
        {
            return Err(Invalid("MAD2 first enrollment requires a distinct finite activation DAA"));
        }
        if self.palw_public_court.is_some_and(|court| court.activation_daa <= at)
            || self.palw_public_gc2.is_some_and(|profile| profile.manifest().activation_daa <= at)
        {
            return Err(Invalid("public Court and GC2 must succeed the MAD2 first enrollment boundary"));
        }

        let first = self.public_court_predecessor().or_else(|| self.public_gc2_predecessor()).unwrap_or(self);
        let legacy = without_stage(first);
        if first.palw_mad2_first != Some(stage)
            || legacy.consensus_params_id() != prior.consensus_params_id()
            || legacy.consensus_schedule_id() != prior.consensus_schedule_id()
            || first.consensus_identity_id() != prior.consensus_identity_id()
        {
            return Err(bad);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        config::params::{ForkActivation, OverrideParams, palw_t12_shipped_params},
        fork_id_v1::{fork_id_gate_fences_v1, fork_id_v1},
        palw_mode_v2::PalwModeV2Error,
        palw_tb1::mad2_first::fixture,
    };

    #[test]
    fn first_enrollment_pins_the_predecessor_without_changing_its_identity() {
        let shipped = palw_t12_shipped_params();
        assert!(shipped.palw_mad2_first.is_none());
        assert!(serde_json::to_value(OverrideParams::from(shipped)).unwrap().get("palw_mad2_first").is_none());
        let (prior, stage) = fixture();
        let at = stage.activation_daa;
        let mut next = prior.clone();
        next.install_mad2_first_activation(stage).unwrap();
        assert_ne!(next.consensus_params_id(), prior.consensus_params_id());
        assert_ne!(next.consensus_schedule_id(), prior.consensus_schedule_id());
        assert_eq!(next.consensus_identity_id(), prior.consensus_identity_id());
        assert_eq!(next.consensus_params_id_at_role_cut(at - 1), prior.consensus_params_id());
        assert_eq!(next.consensus_params_id_at_role_cut(at), next.consensus_params_id());
        assert!(fork_id_gate_fences_v1(&next).contains(&at));
        assert_eq!(fork_id_v1(&next, at - 1).fired, fork_id_v1(&prior, at - 1).fired);
        assert_ne!(fork_id_v1(&next, at).fired, fork_id_v1(&prior, at).fired);

        let wire = serde_json::to_vec(&OverrideParams::from(next.clone())).unwrap();
        let restored = prior.override_params(serde_json::from_slice(&wire).unwrap()).unwrap();
        assert_eq!(restored.palw_mad2_first, Some(stage));
        assert_eq!(restored.consensus_params_id(), next.consensus_params_id());
        assert_eq!(restored.consensus_params_id_at_role_cut(at - 1), next.consensus_params_id_at_role_cut(at - 1));

        let mut replacement = stage;
        replacement.activation_daa += 1;
        assert!(next.install_mad2_first_activation(replacement).is_err());
        assert_eq!(next.palw_mad2_first, Some(stage));
        next.palw_mad2_first_predecessor = None;
        assert!(next.validate_palw_v2().is_err());
    }

    #[test]
    fn first_enrollment_cannot_share_another_fence() {
        let (mut params, stage) = fixture();
        params.install_mad2_first_activation(stage).unwrap();
        params.palw_staged_public_court_v1 = Some(ForkActivation::new(stage.activation_daa));
        assert!(matches!(
            params.validate_mad2_first_predecessor(),
            Err(PalwModeV2Error::Invalid("MAD2 first enrollment requires a distinct finite activation DAA"))
        ));
    }
}
