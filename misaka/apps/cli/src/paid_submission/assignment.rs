//! Resolve the one native successor of an explicitly authorized predecessor cohort.
use super::{error, write_new_json};
use crate::{CliError, CliResult};
use kaspa_consensus_core::{Hash64, palw_state_v2::PalwChainStateV2};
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
}

impl FromStr for Assignment {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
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
        }
    }

    fn recorded_binding(self, genesis: Hash64, output: &Path) -> Result<Option<Binding>, CliError> {
        let Self::Successor { successor_of } = self else { return Ok(None) };
        let Some(binding) = read_binding(&binding_path(output)?)? else { return Ok(None) };
        if (binding.genesis, binding.predecessor) != (genesis, successor_of)
            || binding.assignment == Hash64::default() || binding.authority == Hash64::default()
        {
            return Err(error("invalid saved successor, genesis or predecessor"));
        }
        Ok(Some(binding))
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
        self, state: &PalwChainStateV2, genesis: Hash64, output: &Path,
    ) -> Result<Option<Hash64>, CliError> {
        if let Self::Exact(id) = self { return Ok(Some(id)); }
        if let Some(saved) = self.retained_successor(state, genesis, output)? {
            return Ok(saved.selected.then_some(saved.assignment));
        }
        super::check_new_miner_output(output)?;
        self.resolve(state, genesis, output)
    }

    pub(super) fn resolve(self, state: &PalwChainStateV2, genesis: Hash64, output: &Path) -> Result<Option<Hash64>, CliError> {
        let predecessor = match self {
            Self::Exact(id) => return Ok(Some(id)),
            Self::Successor { successor_of } => successor_of,
        };
        let Some([assignment, authority, _]) = state.tb1_cohort_successor(predecessor).map_err(error)? else { return Ok(None) };
        if state.tb1_cohort_authority(assignment).map_err(error)? != Some(authority) {
            return Err(error("selected successor and assignment authority disagree"));
        }
        pin(&binding_path(output)?, &Binding { genesis, predecessor, assignment, authority })?;
        Ok(Some(assignment))
    }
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
        assert_eq!(successor.resolve(&state, id, &output).unwrap(), None);
        assert_eq!(exact.resolve(&state, id, &output).unwrap(), Some(id));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn missing_selected_successor_can_locate_only_its_own_saved_registration() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("registration.json");
        let id = Hash64::from_u64_word;
        let selector = Assignment::Successor { successor_of: id(2) };
        assert_eq!(selector.recorded_successor(id(1), &output).unwrap(), None);
        pin(&binding_path(&output).unwrap(), &Binding { genesis: id(1), predecessor: id(2), assignment: id(3), authority: id(4) }).unwrap();
        assert_eq!(selector.recorded_successor(id(1), &output).unwrap(), Some(id(3)));
        assert!(selector.recorded_successor(id(5), &output).is_err());
        assert!((Assignment::Successor { successor_of: id(5) }).recorded_successor(id(1), &output).is_err());
    }

    #[test]
    fn detached_miner_waits_for_both_original_assignment_and_authority() {
        let h = Hash64::from_u64_word;
        let edge = Binding { genesis:h(1), predecessor:h(2), assignment:h(3), authority:h(4) };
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
        assert!(selector.resolve_retained(&state,h(1),&registration).is_err());
        assert!(!path.exists());
        pin(&path,&Binding {genesis:h(1),predecessor:h(2),assignment:h(3),authority:h(4)}).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(selector.resolve_retained(&state,h(1),&registration).unwrap(), None);
        assert!(selector.resolve_retained(&state,h(5),&registration).is_err());
        assert_eq!(selector.recorded_successor(h(1),&registration).unwrap(),Some(h(3)));
        assert_eq!(std::fs::read(&path).unwrap(),bytes);
        assert_eq!(std::fs::read(&registration).unwrap(),b"retained");
    }

    #[test]
    fn restart_and_reorg_cannot_select_a_different_paid_successor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("binding");
        let id = Hash64::from_u64_word;
        let mut edge = Binding { genesis: id(1), predecessor: id(2), assignment: id(3), authority: id(4) };
        pin(&path, &edge).unwrap();
        pin(&path, &edge).unwrap();
        edge.authority = id(5);
        assert!(pin(&path, &edge).is_err());
        edge.assignment = id(6);
        assert!(pin(&path, &edge).is_err());
    }
}
