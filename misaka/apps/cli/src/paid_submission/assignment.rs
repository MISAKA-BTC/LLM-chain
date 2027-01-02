//! Resolve an explicitly authorized assignment or selected successor path.
pub(super) mod eligible;
use super::{error, write_new_json};
use crate::{CliError, CliResult};
use kaspa_consensus_core::{Hash64, config::params::Params, palw_state_v2::PalwChainStateV2};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::ErrorKind,
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    str::FromStr,
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum Assignment {
    Exact(Hash64),
    Successor { successor_of: Hash64 },
    Eligible { eligible_after: Hash64, accepted: Hash64, max_hops: u8 },
}

impl FromStr for Assignment {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if let Some(fields) = value.strip_prefix("eligible-after:") {
            let invalid = || "invalid eligible successor authorization".to_owned();
            let mut fields = fields.split(':');
            let eligible_after = fields.next().ok_or_else(invalid)?.parse().map_err(|_| invalid())?;
            let accepted = fields.next().ok_or_else(invalid)?.parse().map_err(|_| invalid())?;
            let max_hops = fields.next().ok_or_else(invalid)?.parse().map_err(|_| invalid())?;
            eligible::validate(eligible_after, accepted, max_hops).map_err(|_| invalid())?;
            if value != format!("eligible-after:{eligible_after}:{accepted}:{max_hops}") { return Err(invalid()); }
            return Ok(Self::Eligible { eligible_after, accepted, max_hops });
        }
        if let Some(parent) = value.strip_prefix("successor-of:") {
            return parent
                .parse()
                .map(|successor_of| Self::Successor { successor_of })
                .map_err(|_| "invalid predecessor cohort authority".into());
        }
        value.parse().map(Self::Exact).map_err(|_| "invalid assignment ID".into())
    }
}

#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    genesis: Hash64,
    predecessor: Hash64,
    assignment: Hash64,
    authority: Hash64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    accepted: Option<Hash64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_hops: Option<u8>,
}

pub(super) struct RetainedSuccessor {
    pub(super) assignment: Hash64,
    pub(super) authority: Hash64,
    pub(super) selected: bool,
}

impl Binding {
    fn compare(&self, edge: Option<[Hash64; 3]>, current_authority: Option<Hash64>) -> Result<RetainedSuccessor, CliError> {
        // The inclusion point can move. An assignment with a different
        // authority still cannot stand in for this exact saved successor.
        if edge.is_some_and(|[_, authority, _]| Some(authority) != current_authority) {
            return Err(error("selected successor and assignment authority disagree"));
        }
        Ok(RetainedSuccessor {
            assignment: self.assignment,
            authority: self.authority,
            selected: edge.is_some_and(|[id, authority, _]| (id, authority) == (self.assignment, self.authority)),
        })
    }
}

fn binding_path(output: &Path) -> Result<PathBuf, CliError> {
    let component = output.file_name().ok_or_else(|| error("missing worker output name"))?;
    let digest = blake2b_simd::blake2b(component.as_bytes());
    Ok(output.with_file_name(format!(".palw-successor-{}.json", digest.to_hex())))
}

fn read_binding(path: &Path) -> Result<Option<Binding>, CliError> {
    let file = match File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(error(e)),
    };
    let metadata = file.metadata().map_err(error)?;
    if !metadata.is_file() || metadata.len() > 1024 {
        return Err(error("invalid worker successor binding"));
    }
    serde_json::from_reader(file).map(Some).map_err(error)
}

fn pin(path: &Path, expected: &Binding) -> CliResult {
    let actual = match read_binding(path)? {
        Some(binding) => binding,
        None => {
            if let Err(e) = write_new_json(path, expected) {
                if !path.try_exists().map_err(error)? { return Err(e); }
                let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
                File::open(parent).and_then(|dir| dir.sync_all()).map_err(error)?;
            }
            read_binding(path)?.ok_or_else(|| error("missing worker successor binding after save"))?
        }
    };
    if actual != *expected {
        return Err(error("selected successor differs from the recorded cohort authorization"));
    }
    Ok(())
}

impl Assignment {
    pub(super) fn directory_name(self) -> String {
        match self {
            Self::Exact(id) => id.to_string(),
            Self::Successor { successor_of } => format!("successor-of-{successor_of}"),
            Self::Eligible { eligible_after, max_hops, .. } => format!("eligible-after-{eligible_after}-{max_hops}"),
        }
    }

    fn scope(self) -> Result<Option<(Hash64, Option<Hash64>, Option<u8>)>, CliError> {
        match self {
            Self::Exact(_) => Ok(None),
            Self::Successor { successor_of } => Ok(Some((successor_of, None, None))),
            Self::Eligible { eligible_after, accepted, max_hops } => {
                eligible::validate(eligible_after, accepted, max_hops)?;
                Ok(Some((eligible_after, Some(accepted), Some(max_hops))))
            }
        }
    }

    fn recorded_binding(self, genesis: Hash64, output: &Path) -> Result<Option<Binding>, CliError> {
        let Some(scope) = self.scope()? else { return Ok(None) };
        let Some(binding) = read_binding(&binding_path(output)?)? else { return Ok(None) };
        if binding.genesis != genesis || (binding.predecessor, binding.accepted, binding.max_hops) != scope
            || binding.assignment == Hash64::default() || binding.authority == Hash64::default()
        {
            return Err(error("invalid saved successor, genesis or predecessor"));
        }
        Ok(Some(binding))
    }

    /// Followers never elect an eligible cohort from their own observation
    /// time. Verify the miner's saved identity against this selected branch.
    pub(super) fn follow_eligible(
        self, state: &PalwChainStateV2, genesis: Hash64, registration: &Path, output: &Path,
    ) -> Result<Option<Hash64>, CliError> {
        self.follow_binding(genesis, registration, output, |parent, limit, pair| {
            eligible::retained(state, parent, limit, pair)
        })
    }

    fn follow_binding(
        self, genesis: Hash64, registration: &Path, output: &Path,
        selected: impl FnOnce(Hash64, u8, (Hash64, Hash64)) -> Result<bool, CliError>,
    ) -> Result<Option<Hash64>, CliError> {
        let Self::Eligible { max_hops, .. } = self else { return Err(error("expected an eligible miner binding")) };
        let Some(miner) = self.recorded_binding(genesis, registration)? else { return Ok(None) };
        let saved = self.recorded_binding(genesis, output)?;
        if saved.as_ref().is_some_and(|old| old != &miner) {
            return Err(error("follower and miner selected different cohorts"));
        }
        if !selected(miner.predecessor, max_hops, (miner.assignment, miner.authority))? { return Ok(None); }
        if saved.is_none() {
            super::check_new_miner_output(output)?;
            pin(&binding_path(output)?, &miner)?;
        }
        Ok(Some(miner.assignment))
    }

    // A PANEL authority is an existing input, never a new output packet.
    // Check the requested assignment before committing its distinct sidecar.
    pub(super) fn panel_matches(
        self, state: &PalwChainStateV2, params: &Params, input: &Path, requested: Hash64,
    ) -> Result<bool, CliError> {
        let genesis = params.genesis.hash;
        if let Self::Exact(id) = self { return Ok(id == requested); }
        if let Some(saved) = self.retained_successor(state, genesis, input)? {
            return Ok(saved.selected && saved.assignment == requested);
        }
        let Some((predecessor, accepted, max_hops)) = self.scope()? else { return Ok(false) };
        let pair = match self {
            Self::Eligible { eligible_after, accepted, max_hops } =>
                eligible::current(state, params, eligible_after, accepted, max_hops)?,
            Self::Successor { .. } => state.tb1_cohort_successor(predecessor).map_err(error)?
                .map(|[assignment, authority, _]| (assignment, authority)),
            Self::Exact(_) => unreachable!(),
        };
        let Some((assignment, authority)) = pair else { return Ok(false) };
        if requested != assignment || state.tb1_cohort_authority(assignment).map_err(error)? != Some(authority) {
            return Ok(false);
        }
        pin(&binding_path(input)?, &Binding { genesis, predecessor, assignment, authority, accepted, max_hops })?;
        Ok(true)
    }

    /// Used only to find an already signed journal when the selected branch loses the successor.
    pub(super) fn recorded_successor(self, genesis: Hash64, output: &Path) -> Result<Option<Hash64>, CliError> {
        Ok(self.recorded_identity(genesis, output)?.map(|(id, _)| id))
    }

    /// The series lease can repair public links before network selection
    /// is available. Both local bindings must still name the same authority.
    pub(super) fn recorded_identity(self, genesis: Hash64, output: &Path) -> Result<Option<(Hash64, Hash64)>, CliError> {
        Ok(self.recorded_binding(genesis, output)?.map(|binding| (binding.assignment, binding.authority)))
    }

    /// Read-only: a competing, internally consistent edge suspends the old
    /// operation. Wrong genesis, predecessor or conflicting indexes are errors.
    pub(super) fn retained_successor(
        self, state: &PalwChainStateV2, genesis: Hash64, output: &Path,
    ) -> Result<Option<RetainedSuccessor>, CliError> {
        let Some(binding) = self.recorded_binding(genesis, output)? else { return Ok(None) };
        if let Some(limit) = binding.max_hops {
            let selected = eligible::retained(state, binding.predecessor, limit, (binding.assignment, binding.authority))?;
            return Ok(Some(RetainedSuccessor { assignment: binding.assignment, authority: binding.authority, selected }));
        }
        let edge = state.tb1_cohort_successor(binding.predecessor).map_err(error)?;
        let authority = match edge {
            Some([id, _, _]) => state.tb1_cohort_authority(id).map_err(error)?,
            None => None,
        };
        binding.compare(edge, authority).map(Some)
    }

    /// Only an unbound, unsigned worker may choose its first successor.
    /// A detached worker waits in its existing deadline loop. It never
    /// passes a different assignment to the old signing journal.
    pub(super) fn resolve_retained(
        self, state: &PalwChainStateV2, params: &Params, output: &Path,
    ) -> Result<Option<Hash64>, CliError> {
        let genesis = params.genesis.hash;
        if let Self::Exact(id) = self { return Ok(Some(id)); }
        if let Some(saved) = self.retained_successor(state, genesis, output)? {
            return Ok(saved.selected.then_some(saved.assignment));
        }
        super::check_new_miner_output(output)?;
        self.resolve(state, params, output)
    }

    pub(super) fn quote_eligible(self, state: &PalwChainStateV2, params: &Params) -> Result<Option<Hash64>, CliError> {
        let Self::Eligible { eligible_after, accepted, max_hops } = self else {
            return Err(error("not an allocation-dependent selector"));
        };
        Ok(eligible::current(state, params, eligible_after, accepted, max_hops)?.map(|pair| pair.0))
    }

    pub(super) fn resolve(self, state: &PalwChainStateV2, params: &Params, output: &Path) -> Result<Option<Hash64>, CliError> {
        let genesis = params.genesis.hash;
        if let Self::Eligible { eligible_after, accepted, max_hops } = self {
            if let Some(saved) = self.retained_successor(state, genesis, output)? {
                return Ok(saved.selected.then_some(saved.assignment));
            }
            super::check_new_miner_output(output)?;
            let Some((assignment, authority)) = eligible::current(state, params, eligible_after, accepted, max_hops)? else {
                return Ok(None);
            };
            pin(&binding_path(output)?, &Binding { genesis, predecessor: eligible_after, assignment, authority,
                accepted: Some(accepted), max_hops: Some(max_hops) })?;
            return Ok(Some(assignment));
        }
        let predecessor = match self {
            Self::Exact(id) => return Ok(Some(id)),
            Self::Successor { successor_of } => successor_of,
            Self::Eligible { .. } => unreachable!(),
        };
        let Some([assignment, authority, _]) = state.tb1_cohort_successor(predecessor).map_err(error)? else { return Ok(None) };
        if state.tb1_cohort_authority(assignment).map_err(error)? != Some(authority) {
            return Err(error("selected successor and assignment authority disagree"));
        }
        pin(&binding_path(output)?, &Binding { genesis, predecessor, assignment, authority, accepted: None, max_hops: None })?;
        Ok(Some(assignment))
    }
}

#[cfg(test)]
pub(super) fn test_params(genesis: Hash64) -> Params {
    let mut params = kaspa_consensus_core::config::params::DEVNET_PARAMS;
    params.genesis.hash = genesis;
    params
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_and_successor_selectors_keep_their_authority() {
        let id = Hash64::from_u64_word(7);
        let exact = Assignment::Exact(id);
        let successor = Assignment::Successor { successor_of: id };
        assert_eq!(id.to_string().parse::<Assignment>().unwrap(), exact);
        assert_eq!(format!("successor-of:{id}").parse::<Assignment>().unwrap(), successor);
        assert_eq!(serde_json::from_value::<Assignment>(serde_json::json!(id)).unwrap(), exact);
        assert_eq!(serde_json::from_value::<Assignment>(serde_json::json!({"successor_of":id})).unwrap(), successor);
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("unused");
        let state = PalwChainStateV2::genesis();
        assert_eq!(successor.resolve(&state, &test_params(id), &output).unwrap(), None);
        assert_eq!(exact.resolve(&state, &test_params(id), &output).unwrap(), Some(id));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn eligible_grant_is_bounded_and_never_rebinds_after_detachment() {
        let h = Hash64::from_u64_word;
        let raw = format!("eligible-after:{}:{}:", h(2), h(5));
        for invalid in ["0", "65", "01", "6:7", "-1", ""] {
            assert!(format!("{raw}{invalid}").parse::<Assignment>().is_err());
        }
        let selector = format!("{raw}6").parse::<Assignment>().unwrap();
        let json = serde_json::json!({"eligible_after":h(2),"accepted":h(5),"max_hops":6});
        assert_eq!(serde_json::from_value::<Assignment>(json.clone()).unwrap(), selector);
        assert_eq!(serde_json::to_value(selector).unwrap(), json);
        let root = tempfile::tempdir().unwrap();
        let output = root.path().join("registration.json");
        let path = binding_path(&output).unwrap();
        let state = PalwChainStateV2::genesis();
        assert_eq!(selector.resolve_retained(&state,&test_params(h(1)),&output).unwrap(), None);
        assert!(!path.exists());
        let binding = Binding { genesis:h(1), predecessor:h(2), assignment:h(3), authority:h(4),
            accepted:Some(h(5)),max_hops:Some(6) };
        pin(&path, &binding).unwrap();
        let raw = std::fs::read(&path).unwrap();
        assert_eq!(selector.resolve_retained(&state,&test_params(h(1)),&output).unwrap(), None);
        assert_eq!(selector.recorded_identity(h(1),&output).unwrap(),Some((h(3),h(4))));
        for changed in [
            Assignment::Successor { successor_of:h(2) },
            Assignment::Eligible { eligible_after:h(2),accepted:h(5),max_hops:5 },
            Assignment::Eligible { eligible_after:h(2),accepted:h(6),max_hops:6 },
        ] {
            assert!(changed.recorded_identity(h(1),&output).is_err());
        }
        assert_eq!(std::fs::read(&path).unwrap(), raw);
    }

    #[test]
    fn follower_waits_for_miner_and_never_retargets_a_signed_packet() {
        let h = Hash64::from_u64_word;
        let root = tempfile::tempdir().unwrap();
        let reg = root.path().join("registration.json");
        let out = root.path().join("replay.json");
        let path = binding_path(&out).unwrap();
        let selector = Assignment::Eligible { eligible_after: h(2), accepted: h(5), max_hops: 6 };
        let state = PalwChainStateV2::genesis();
        assert_eq!(selector.follow_eligible(&state, h(1), &reg, &out).unwrap(), None);
        let miner = Binding { genesis: h(1), predecessor: h(2), assignment: h(3), authority: h(4),
            accepted: Some(h(5)), max_hops: Some(6) };
        pin(&binding_path(&reg).unwrap(), &miner).unwrap();
        assert_eq!(selector.follow_eligible(&state, h(1), &reg, &out).unwrap(), None);
        assert!(!path.exists());
        let follow = |file: &Path| selector.follow_binding(h(1), &reg, file, |prev, limit, pair| {
            assert_eq!((prev, limit, pair), (h(2), 6, (h(3), h(4))));
            Ok(true)
        });
        let orphan = root.path().join("signed.json");
        std::fs::write(&orphan, b"existing").unwrap();
        assert!(follow(&orphan).is_err());
        assert!(!binding_path(&orphan).unwrap().exists());
        assert_eq!(follow(&out).unwrap(), Some(h(3)));
        assert_eq!(read_binding(&path).unwrap().as_ref(), Some(&miner));
        std::fs::write(&out, b"retained").unwrap();
        assert_eq!(selector.follow_eligible(&state, h(1), &reg, &out).unwrap(), None);
        assert_eq!(follow(&out).unwrap(), Some(h(3)));
        let conflict = root.path().join("conflict.json");
        pin(&binding_path(&conflict).unwrap(), &Binding { authority: h(7), ..miner }).unwrap();
        assert!(follow(&conflict).is_err());
        assert_eq!(std::fs::read(&out).unwrap(), b"retained");
    }

    #[test]
    fn panel_checks_existing_input_without_claiming_an_unselected_cohort() {
        let h = Hash64::from_u64_word;
        let root = tempfile::tempdir().unwrap();
        let input = root.path().join("authority.json");
        std::fs::write(&input, b"existing").unwrap();
        let state = PalwChainStateV2::genesis();
        for selector in [Assignment::Exact(h(4)), Assignment::Successor { successor_of: h(2) },
            Assignment::Eligible { eligible_after: h(2), accepted: h(5), max_hops: 6 }]
        {
            assert!(!selector.panel_matches(&state, &test_params(h(1)), &input, h(3)).unwrap());
        }
        assert!(!binding_path(&input).unwrap().exists());
        assert_eq!(std::fs::read(&input).unwrap(), b"existing");
    }

    #[test]
    fn missing_selected_successor_can_locate_only_its_own_saved_registration() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("registration.json");
        let id = Hash64::from_u64_word;
        let selector = Assignment::Successor { successor_of: id(2) };
        assert_eq!(selector.recorded_successor(id(1), &output).unwrap(), None);
        pin(&binding_path(&output).unwrap(), &Binding { accepted: None, max_hops: None, genesis: id(1), predecessor: id(2), assignment: id(3), authority: id(4) }).unwrap();
        assert_eq!(selector.recorded_successor(id(1), &output).unwrap(), Some(id(3)));
        assert!(selector.recorded_successor(id(5), &output).is_err());
        assert!((Assignment::Successor { successor_of: id(5) }).recorded_successor(id(1), &output).is_err());
    }

    #[test]
    fn detached_miner_waits_for_both_original_assignment_and_authority() {
        let h = Hash64::from_u64_word;
        let edge = Binding { accepted: None, max_hops: None, genesis:h(1), predecessor:h(2), assignment:h(3), authority:h(4) };
        for (selected, authority, expected) in [
            (Some([h(3),h(4),h(5)]), Some(h(4)), true),
            (None, None, false),
            (Some([h(6),h(7),h(8)]), Some(h(7)), false),
            (Some([h(3),h(7),h(9)]), Some(h(7)), false),
            (Some([h(3),h(4),h(10)]), Some(h(4)), true),
        ] {
            let observed = edge.compare(selected,authority).unwrap();
            assert_eq!((observed.assignment,observed.authority,observed.selected),(h(3),h(4),expected));
        }
        assert!(edge.compare(Some([h(3),h(4),h(5)]),Some(h(9))).is_err());
        assert!(edge.compare(Some([h(3),h(4),h(5)]),None).is_err());
    }

    #[test]
    fn signed_successor_never_recreates_a_missing_or_different_binding() {
        let dir = tempfile::tempdir().unwrap();
        let registration = dir.path().join("registration.json");
        let path = binding_path(&registration).unwrap();
        let h = Hash64::from_u64_word;
        let state = PalwChainStateV2::genesis();
        let selector = Assignment::Successor {successor_of:h(2)};
        std::fs::write(&registration,b"retained").unwrap();
        assert!(selector.resolve_retained(&state,&test_params(h(1)),&registration).is_err());
        assert!(!path.exists());
        pin(&path,&Binding {accepted:None,max_hops:None,genesis:h(1),predecessor:h(2),assignment:h(3),authority:h(4)}).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(selector.resolve_retained(&state,&test_params(h(1)),&registration).unwrap(), None);
        assert!(selector.resolve_retained(&state,&test_params(h(5)),&registration).is_err());
        assert_eq!(selector.recorded_successor(h(1),&registration).unwrap(),Some(h(3)));
        assert_eq!(std::fs::read(&path).unwrap(),bytes);
        assert_eq!(std::fs::read(&registration).unwrap(),b"retained");
    }

    #[test]
    fn restart_and_reorg_cannot_select_a_different_paid_successor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("binding");
        let id = Hash64::from_u64_word;
        let mut edge = Binding { accepted: None, max_hops: None, genesis: id(1), predecessor: id(2), assignment: id(3), authority: id(4) };
        pin(&path, &edge).unwrap();
        pin(&path, &edge).unwrap();
        edge.authority = id(5);
        assert!(pin(&path, &edge).is_err());
        edge.assignment = id(6);
        assert!(pin(&path, &edge).is_err());
    }
}
