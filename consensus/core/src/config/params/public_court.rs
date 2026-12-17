//! Precommit future public Court and cycle terms without opening P2 or changing
//! legacy duties. Only the subsequent anchored P2 V2 may use these exact terms.
use super::Params;
use crate::{palw_gc2::public_court_activation_v1::PublicCourtActivationV1, palw_mode_v2::PalwModeV2Error};

impl Params {
    /// Validate the entire installed profile before comparing only its P2
    /// layer with the four-DB bootstrap. Minimal and ROLE have later anchors.
    pub fn verified_public_bootstrap_predecessor(
        &self, profile: crate::palw_gc2::profile::Gc2Profile,
    ) -> Result<&Params, String> {
        if self.palw_public_gc2 != Some(profile) {
            return Err("bootstrap capability differs from the installed public profile".into());
        }
        self.validate_palw_v2().map_err(|e| e.to_string())?;
        let activation = profile.public_activation().ok_or("missing public P2 descriptor")?;
        let prior = self.public_gc2_predecessor().ok_or("missing exact public predecessor")?;
        if activation.adopt(prior).map_err(|e| format!("{e:?}"))? != profile.without_public_minimal_activation() {
            return Err("public P2 differs from its exact predecessor".into());
        }
        Ok(prior)
    }

    pub fn public_court_predecessor(&self) -> Option<&Self> {
        self.palw_public_court_predecessor.as_deref()
    }

    pub fn install_public_court_activation(&mut self, value: PublicCourtActivationV1) -> Result<(), String> {
        if let Some(old) = self.palw_public_court {
            if old != value {
                return Err("cannot replace the installed public Court descriptor".into());
            }
            return self.validate_palw_v2().map_err(|e| e.to_string());
        }
        value.validate_against_params(self)?;
        self.validate_palw_v2().map_err(|e| e.to_string())?;
        let mut next = self.clone();
        next.palw_public_court = Some(value);
        next.palw_public_court_predecessor = Some(Box::new(self.clone()));
        next.validate_palw_v2().map_err(|e| e.to_string())?;
        *self = next;
        Ok(())
    }

    pub(super) fn validate_public_court_predecessor(&self) -> Result<(), PalwModeV2Error> {
        let bad = PalwModeV2Error::Invalid("public Court or cycle diverges from its exact predecessor");
        let (stage, prior) = match (self.palw_public_court, self.public_court_predecessor()) {
            (None, None) => return Ok(()),
            (Some(stage), Some(prior)) => (stage, prior),
            _ => return Err(bad),
        };
        if stage.validate_against_params(prior).is_err() {
            return Err(bad);
        }
        prior.validate_palw_v2()?;
        if let Some(base) = self.public_gc2_predecessor() {
            if base.palw_public_court != Some(stage)
                || self.palw_fast_final600 != Some(stage.profile)
                || self.palw_exec_schedule != Some(stage.schedule)
                || self.palw_public_gc2.is_none()
            {
                return Err(bad);
            }
        } else {
            let mut unchanged = self.clone();
            unchanged.palw_public_court = None;
            unchanged.palw_public_court_predecessor = None;
            if unchanged.consensus_params_id() != prior.consensus_params_id()
                || unchanged.consensus_schedule_id() != prior.consensus_schedule_id()
                || self.consensus_identity_id() != prior.consensus_identity_id()
                || self.palw_public_gc2.is_some()
                || self.palw_fast_final600.is_some()
                || self.palw_exec_schedule.is_some()
            {
                return Err(bad);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::{config::params::OverrideParams, palw_gc2::public_court_activation_v1::fixture};

    #[test]
    fn public_court_is_inert_and_preserves_original_preimage() {
        let (prior, stage) = fixture();
        let mut next = prior.clone();
        next.install_public_court_activation(stage).unwrap();
        let old = prior.consensus_params_id();
        assert_ne!(old, next.consensus_params_id());
        assert_ne!(prior.consensus_schedule_id(), next.consensus_schedule_id());
        assert_eq!(prior.consensus_identity_id(), next.consensus_identity_id());
        assert_eq!(next.consensus_params_id_at_role_cut(stage.activation_daa - 1), old);
        assert_eq!(next.consensus_params_id_at_role_cut(stage.activation_daa), next.consensus_params_id());
        assert_eq!(next.palw_winner_court_clock, prior.palw_winner_court_clock);
        assert!(next.fence_schedule_v1().contains(&stage.activation_daa));
        assert!(next.palw_fast_final600.is_none() && next.palw_exec_schedule.is_none() && next.palw_public_gc2.is_none());
        let wire = serde_json::to_vec(&OverrideParams::from(next.clone())).unwrap();
        let copy = prior.override_params(serde_json::from_slice(&wire).unwrap()).unwrap();
        assert_eq!(copy.consensus_params_id(), next.consensus_params_id());
        let mut forged = next.clone();
        forged.palw_public_court_predecessor = None;
        assert!(forged.validate_palw_v2().is_err());
        next.palw_exec_schedule = Some(stage.schedule);
        assert!(next.validate_palw_v2().is_err());
    }
}
