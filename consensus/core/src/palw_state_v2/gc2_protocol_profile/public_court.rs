//! One immutable insertion at the audited public Court cut. A checkpoint
//! contains the terms, never the authority to activate them on a different fork.
use super::*;
use crate::palw_gc2::public_court_activation_v1::PublicCourtActivationV1 as Stage;

pub(super) fn read_stage(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1) -> io::Result<Option<Stage>> {
    route.aux.get(&(TABLE, PUBLIC_COURT_KEY.to_vec())).map(|raw| Stage::from_native_bytes(raw)).transpose()
}

impl PalwChainStateV2 {
    pub fn gc2_public_court(&self) -> io::Result<Option<Stage>> {
        self.kernel_route.as_ref().map_or(Ok(None), read_stage)
    }

    pub fn check_public_court(&self, configured: Option<Stage>) -> io::Result<()> {
        let expected = configured.filter(|stage| self.last_point().is_some_and(|p| p.daa_score >= stage.activation_daa));
        if self.gc2_public_court()? != expected {
            return Err(invalid());
        }
        if let Some(stage) = expected {
            stage.check_recovery(self)?;
        }
        Ok(())
    }

    pub fn check_gc2_configured_state(&self, params: &crate::config::params::Params) -> io::Result<()> {
        self.check_control_checkpoint(params)?;
        self.check_mad2_first(params.palw_mad2_first)?;
        if let Some(fence) = params.palw_t12_model_authority
            && self.last_point().is_some_and(|p| p.daa_score >= fence.activation_daa)
        {
            self.check_migrated_registration(fence.activation_daa)?;
        }
        self.check_public_court(params.palw_public_court)?;
        self.check_gc2_protocol_profile(params.isolated_gc2_profile())
    }
}

fn bad() -> PalwStateV2Error {
    PalwStateV2Error::DeltaMismatch("public Court stage differs from the selected parent, immutable opening or activation child")
}

fn child(stage: &Stage, point: &PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    stage.check_child_daa(point.daa_score).map_err(|_| bad())?;
    if point.blue_score <= stage.adoption_anchor.blue_score
        || point.block == stage.adoption_anchor.block
        || point.daa_score >= stage.profile.activation_daa
    {
        return Err(bad());
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn fold_stage(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    configured: Option<Stage>,
) -> Result<(), PalwStateV2Error> {
    // The complete authorization is reopened at adoption and cold restore.
    // Ordinary blocks carry the previous immutable row through unchanged.
    let old = parent.gc2_public_court().map_err(|_| bad())?;
    if old != configured.filter(|s| parent.last_point().is_some_and(|p| p.daa_score >= s.activation_daa)) {
        return Err(bad());
    }
    if builder.state.gc2_public_court().map_err(|_| bad())? != old {
        return Err(bad());
    }
    match (old, configured.filter(|s| point.daa_score >= s.activation_daa)) {
        (None, Some(stage)) => {
            child(&stage, point)?;
            stage.check_adoption_parent(parent).map_err(|_| bad())?;
            builder.write_kernel_row_encoded_v1(TABLE, PUBLIC_COURT_KEY, Some(&stage))?;
        }
        (old, now) if old == now => (),
        _ => return Err(bad()),
    }
    Ok(())
}

pub(super) fn decode_insertion(old: &Option<Vec<u8>>, new: &Option<Vec<u8>>) -> Result<Stage, PalwStateV2Error> {
    if old.is_some() {
        return Err(bad());
    }
    Stage::from_native_bytes(new.as_deref().ok_or_else(bad)?).map_err(|_| bad())
}

pub(super) fn check_boundary(
    stage: Stage,
    state: &PalwChainStateV2,
    delta: &PalwStateDeltaV2,
    expect_child: bool,
) -> Result<(), PalwStateV2Error> {
    child(&stage, &delta.point)?;
    let a = stage.adoption_anchor;
    let mut points = delta.entries.iter().filter_map(|entry| match entry {
        PalwDeltaEntryV2::LastPoint { old, new } => Some((old, new)),
        _ => None,
    });
    let Some((Some(prior), Some(next))) = points.next() else { return Err(bad()) };
    if points.next().is_some()
        || *next != delta.point
        || (prior.block, prior.daa_score, prior.blue_score) != (a.block, a.daa_score, a.blue_score)
    {
        return Err(bad());
    }
    if expect_child {
        if state.last_point() != Some(&delta.point) || state.check_public_court(Some(stage)).is_err() {
            return Err(bad());
        }
    } else {
        if state.gc2_public_court().map_err(|_| bad())?.is_some() {
            return Err(bad());
        }
        stage.check_adoption_parent(state).map_err(|_| bad())?;
    }
    Ok(())
}
