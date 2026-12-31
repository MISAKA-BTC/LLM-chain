//! The immutable boundary is independent of whether a committee ever arrives.
//! The registration row points at the original, permanently retained generation.
use super::{
    PalwBlockContextV2, PalwChainStateV2, PalwDeltaEntryV2, PalwStateDeltaV2, PalwStateV2Error, TransitionBuilder,
    bmr1::model_service,
    qf1_terminal_court::{MAD2_AUTHORITY_KEY, TABLE},
};
use crate::{
    Hash64,
    palw_tb1::{
        mad2_authority::FundedRoster,
        mad2_first::{BOND, EVIDENCE, FirstEnrollmentV1 as Stage, SEATS},
    },
};
use std::io;
pub(super) const CUT: &[u8] = b"MAD2/first-boundary/v1";
pub(super) const REGISTERED: &[u8] = b"MAD2/first-registration/v1";
fn bad() -> PalwStateV2Error {
    PalwStateV2Error::DeltaMismatch("MAD2 first enrollment, selected parent or immutable history mismatch")
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid MAD2 first enrollment history")
}

impl PalwChainStateV2 {
    fn first_raw(&self, key: &[u8]) -> Option<&[u8]> {
        self.kernel_route.as_ref()?.aux.get(&(TABLE, key.to_vec())).map(|v| v.as_slice())
    }
    pub fn mad2_first_boundary(&self) -> io::Result<Option<Stage>> {
        self.first_raw(CUT)
            .map(|raw| {
                let v: Stage = borsh::from_slice(raw)?;
                v.validate()?;
                Ok(v)
            })
            .transpose()
    }
    fn never_enrolled(&self) -> bool {
        self.first_raw(MAD2_AUTHORITY_KEY).is_none()
            && self.first_raw(REGISTERED).is_none()
            && !self.kernel_route.as_ref().is_some_and(|r| {
                r.aux.keys().any(|(t, k)| {
                    *t == TABLE
                        && [
                            model_service::GENERATION,
                            model_service::OPENING,
                            model_service::SEAT,
                            model_service::DUE,
                            model_service::ACTIVITY,
                        ]
                        .iter()
                        .any(|p| k.starts_with(p))
                })
            })
    }
    fn anchored(&self, s: Stage) -> bool {
        let a = s.adoption_anchor;
        self.last_point().is_some_and(|p| (p.block, p.daa_score, p.blue_score) == (a.block, a.daa_score, a.blue_score))
            && self.first_raw(CUT).is_none()
            && self.never_enrolled()
            && self.state_root() == a.palw_state
    }
    pub(crate) fn mad2_first_eligible(&self, s: Stage, daa: u64) -> bool {
        if !s.accepts(daa) || self.last_point().is_none_or(|p| p.daa_score > daa) {
            return false;
        }
        if self.last_point().is_some_and(|p| p.daa_score < s.activation_daa) {
            return self.anchored(s);
        }
        self.mad2_first_boundary().ok() == Some(Some(s)) && self.never_enrolled()
    }
    // The opening is a Borsh Vec<u8>. Check its framing in place on
    // repeated history reads without cloning every key and consent.
    fn has_generation_opening(&self, block: Hash64) -> bool {
        let key = [model_service::OPENING, block.as_byte_slice()].concat();
        self.first_raw(&key)
            .and_then(|raw| raw.split_first_chunk::<4>())
            .is_some_and(|(len, bytes)| !bytes.is_empty() && u32::from_le_bytes(*len) as usize == bytes.len())
    }

    /// The first registration is never recreated by the model authority
    /// cut. A later or missing generation cannot replace its original record.
    pub(super) fn check_migrated_registration(&self, cut: u64) -> io::Result<()> {
        if let Some(raw) = self.first_raw(REGISTERED) {
            let (_, _, daa): (Hash64, Hash64, u64) = borsh::from_slice(raw)?;
            let current = self.mad2_admission_authority().ok_or_else(invalid)?;
            if daa >= cut || self.mad2_generation(current.block).is_none() || !self.has_generation_opening(current.block) {
                return Err(invalid());
            }
        }
        Ok(())
    }
    pub fn check_mad2_first(&self, configured: Option<Stage>) -> io::Result<()> {
        let expected = configured.filter(|s| self.last_point().is_some_and(|p| p.daa_score >= s.activation_daa));
        if self.mad2_first_boundary()? != expected {
            return Err(invalid());
        }
        let Some(s) = expected else { return if self.first_raw(REGISTERED).is_none() { Ok(()) } else { Err(invalid()) } };
        let Some(raw) = self.first_raw(REGISTERED) else { return if self.never_enrolled() { Ok(()) } else { Err(invalid()) } };
        let (id, block, daa): (Hash64, Hash64, u64) = borsh::from_slice(raw)?;
        if id != s.id()?
            || !s.accepts(daa)
            || block == Hash64::default()
            || self.last_point().is_none_or(|p| daa > p.daa_score)
            || self.mad2_admission_authority().is_none()
            || self.mad2_generation(block).map(|g| g.3) != s.end()
            || !self.has_generation_opening(block)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

pub(super) fn fold(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    configured: Option<Stage>,
) -> Result<(), PalwStateV2Error> {
    let old = parent.mad2_first_boundary().map_err(|_| bad())?;
    if old != configured.filter(|s| parent.last_point().is_some_and(|p| p.daa_score >= s.activation_daa))
        || old != builder.state.mad2_first_boundary().map_err(|_| bad())?
    {
        return Err(bad());
    }
    let next = configured.filter(|s| point.daa_score >= s.activation_daa);
    if old == next {
        return Ok(());
    }
    let s = next.ok_or_else(bad)?;
    if s.validate().is_err()
        || !s.accepts(point.daa_score)
        || point.block == s.adoption_anchor.block
        || point.blue_score <= s.adoption_anchor.blue_score
        || !parent.anchored(s)
    {
        return Err(bad());
    }
    if parent.kernel_route.is_none() {
        return Err(bad());
    }
    builder.write_kernel_row_encoded_v1(TABLE, CUT, Some(&s))
}

pub(super) fn record(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    funded: Option<&FundedRoster>,
) -> Result<(), PalwStateV2Error> {
    let Some(s) = builder.state.mad2_first_boundary().map_err(|_| bad())? else { return Ok(()) };
    let r = funded.ok_or_else(bad)?;
    if !s.accepts(point.daa_score)
        || !builder.state.never_enrolled()
        || r.seats.len() != SEATS
        || r.exposure != BOND
        || Some(r.generation.3) != s.end()
        || Some(r.release_daa) != s.end().and_then(|x| x.checked_add(EVIDENCE))
    {
        return Err(bad());
    }
    builder.write_kernel_row_encoded_v1(TABLE, REGISTERED, Some(&(s.id().map_err(|_| bad())?, point.block, point.daa_score)))
}

pub(super) fn replay(state: &PalwChainStateV2, delta: &PalwStateDeltaV2, child: bool) -> Result<(), PalwStateV2Error> {
    let mut cut = None;
    let mut registration = None;
    for row in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new } = row else { continue };
        if *table != TABLE || ![CUT, REGISTERED].contains(&key.as_slice()) {
            continue;
        }
        if old.is_some() {
            return Err(bad());
        }
        let raw = new.as_deref().ok_or_else(bad)?;
        if key.as_slice() == CUT {
            let s: Stage = borsh::from_slice(raw).map_err(|_| bad())?;
            let a = s.adoption_anchor;
            if cut.replace(s).is_some()
                || s.validate().is_err()
                || !s.accepts(delta.point.daa_score)
                || delta.point.block == a.block
                || delta.point.blue_score <= a.blue_score
            {
                return Err(bad());
            }
            let mut pts = delta.entries.iter().filter_map(|e| match e {
                PalwDeltaEntryV2::LastPoint { old, new } => Some((old, new)),
                _ => None,
            });
            let Some((Some(prev), Some(next))) = pts.next() else { return Err(bad()) };
            if pts.next().is_some()
                || *next != delta.point
                || (prev.block, prev.daa_score, prev.blue_score) != (a.block, a.daa_score, a.blue_score)
            {
                return Err(bad());
            }
        } else {
            let r: (Hash64, Hash64, u64) = borsh::from_slice(raw).map_err(|_| bad())?;
            if registration.replace(r).is_some() || (r.1, r.2) != (delta.point.block, delta.point.daa_score) {
                return Err(bad());
            }
        }
    }
    if cut.is_none() && registration.is_none() {
        return Ok(());
    }
    let s = cut.or(state.mad2_first_boundary().map_err(|_| bad())?).ok_or_else(bad)?;
    if let Some((id, _, daa)) = registration {
        if s.id().map_err(|_| bad())? != id || !s.accepts(daa) {
            return Err(bad());
        }
    }
    if child {
        if state.last_point() != Some(&delta.point) || state.first_raw(REGISTERED).is_some() != registration.is_some() {
            return Err(bad());
        }
        state.check_mad2_first(Some(s)).map_err(|_| bad())?;
    } else if !state.mad2_first_eligible(s, delta.point.daa_score) || cut.is_some() != state.first_raw(CUT).is_none() {
        return Err(bad());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
        palw_mode_v2::PalwConsensusMode,
        palw_state_v2::{PalwTransitionExtrasV1, apply_delta_v2, revert_delta_v2},
        palw_tb1::{mad2_authority::bond_consent_message, mad2_first},
    };

    #[test]
    fn first_enrollment_exact_boundary_cold_replay_undo_and_wrong_history() {
        let (mut params, mut stage) = mad2_first::fixture();
        let h = Hash64::from_u64_word;
        let mut parent = PalwChainStateV2::genesis();
        let a = stage.adoption_anchor;
        parent.last_point = Some(PalwBlockContextV2 { block: a.block, daa_score: a.daa_score, blue_score: a.blue_score, subsidy: 0 });
        parent.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default()));
        stage.adoption_anchor.palw_state = parent.state_root();
        let point = PalwBlockContextV2 { block: h(75), daa_score: stage.activation_daa, blue_score: a.blue_score + 1, subsidy: 0 };
        params.install_mad2_first_activation(stage).unwrap();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("native T12") };
        let extras = PalwTransitionExtrasV1::default();
        let mut b = TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
        fold(&mut b, &parent, &point, Some(stage)).unwrap();
        assert!(record(&mut b, &point, None).is_err());
        b.entries.push(PalwDeltaEntryV2::LastPoint { old: b.state.last_point, new: Some(point) });
        b.state.last_point = Some(point);
        let delta = PalwStateDeltaV2 { point, entries: b.entries };
        let raw = borsh::to_vec(&delta).unwrap();
        let restored: PalwStateDeltaV2 = borsh::from_slice(&raw).unwrap();
        let child = apply_delta_v2(&parent, &restored, &bundle.state).unwrap();
        assert_eq!(child.state_root(), b.state.state_root());
        child.check_mad2_first(Some(stage)).unwrap();
        // An adopted boundary alone is insufficient for an operator to
        // prepare a cut. A branch with no registration still replays.
        let selected = crate::palw_gc2::capacity_v1::CapacityAnchorV1 {
            block: point.block,
            daa_score: point.daa_score,
            blue_score: point.blue_score,
            palw_state: child.state_root(),
        };
        let at = point.daa_score + 100;
        use crate::palw_tb1::{mad2_authority::AdmissionAuthorityReceipt, mad2_profile::t12::Fence};
        assert!(Fence::for_selected(&params, &child, selected, at).is_err());
        child.check_migrated_registration(at).unwrap();
        // Exercise the persisted-row checks independently of vote collection.
        let mut enrolled = child.clone();
        let rows = &mut enrolled.kernel_route.as_mut().unwrap().aux;
        let authority = AdmissionAuthorityReceipt {
            block: point.block,
            marker: [1; 64],
            policy: params.public_model_profile_at(at).unwrap().policy_id,
            version: 1,
        };
        let opening = [model_service::OPENING, point.block.as_byte_slice()].concat();
        let generation = [model_service::GENERATION, point.block.as_byte_slice()].concat();
        rows.insert((TABLE, REGISTERED.to_vec()), borsh::to_vec(&(stage.id().unwrap(), point.block, point.daa_score)).unwrap());
        rows.insert((TABLE, MAD2_AUTHORITY_KEY.to_vec()), borsh::to_vec(&authority).unwrap());
        rows.insert((TABLE, generation), borsh::to_vec(&(1u64, h(5), h(6), stage.end().unwrap())).unwrap());
        rows.insert((TABLE, opening.clone()), borsh::to_vec(&vec![1u8]).unwrap());
        enrolled.check_mad2_first(Some(stage)).unwrap();
        enrolled.check_migrated_registration(at).unwrap();
        let anchor = crate::palw_gc2::capacity_v1::CapacityAnchorV1 { palw_state: enrolled.state_root(), ..selected };
        assert_eq!(Fence::for_selected(&params, &enrolled, anchor, at).unwrap().activation_daa, at);
        let mut wrong = anchor;
        wrong.palw_state = h(101);
        assert!(Fence::for_selected(&params, &enrolled, wrong, at).is_err());
        assert!(enrolled.check_migrated_registration(point.daa_score).is_err());
        for raw in [vec![], vec![0; 4], vec![2, 0, 0, 0, 1], vec![1, 0, 0, 0, 1, 2]] {
            enrolled.kernel_route.as_mut().unwrap().aux.insert((TABLE, opening.clone()), raw);
            assert!(enrolled.check_mad2_first(Some(stage)).is_err());
            assert!(enrolled.check_migrated_registration(at).is_err());
        }
        assert!(child.check_mad2_first(None).is_err());
        assert_eq!(revert_delta_v2(&child, &restored, &bundle.state).unwrap().state_root(), parent.state_root());
        assert!(apply_delta_v2(&child, &restored, &bundle.state).is_err());
        let mut wrong = parent.clone();
        wrong.last_point.as_mut().unwrap().block = h(99);
        assert!(!wrong.mad2_first_eligible(stage, point.daa_score));
        assert!(apply_delta_v2(&wrong, &restored, &bundle.state).is_err());
        let mut wrong_root = stage;
        wrong_root.adoption_anchor.palw_state = h(1);
        assert!(!parent.mad2_first_eligible(wrong_root, point.daa_score));
        for key in [MAD2_AUTHORITY_KEY, model_service::GENERATION, model_service::OPENING, REGISTERED] {
            let mut used = child.clone();
            used.kernel_route.as_mut().unwrap().aux.insert((TABLE, key.to_vec()), vec![1]);
            assert!(mad2_first::enrollment_profile(&params, &used, point.daa_score + 1).is_err());
            assert!(used.check_mad2_first(Some(stage)).is_err());
        }
        let mut missing = child.clone();
        missing.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, CUT.to_vec()));
        assert!(missing.check_mad2_first(Some(stage)).is_err());
        assert!(mad2_first::enrollment_profile(&params, &missing, point.daa_score + 1).is_err());
        let end = stage.end().unwrap();
        let old = mad2_first::enrollment_profile(&params, &parent, point.daa_score - 1).unwrap().unwrap();
        let new = mad2_first::enrollment_profile(&params, &child, end - 1).unwrap().unwrap();
        assert!(old.service_until_exclusive < point.daa_score);
        assert_eq!(new.service_until_exclusive, point.daa_score + 4096);
        assert_eq!(new.service_until_exclusive + new.evidence_window_daa, point.daa_score + 4160);
        assert!(mad2_first::enrollment_profile(&params, &child, end).is_err());
        let k = [42; crate::palw_tb1::panel_reply_carrier::PANEL_REPLY_KEY_BYTES];
        let bond = crate::palw_state_v2::PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(22), 0));
        let message = |p| bond_consent_message(p, stage.network.as_bytes(), [0; 64], 0, &bond, &k, &k, &k).unwrap();
        assert_ne!(message(old), message(new));
    }
}
