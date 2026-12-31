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
                if !path.try_exists().map_err(error)? {
                    return Err(e);
                }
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

    /// Used only to find an already signed journal when the selected branch loses the successor.
    pub(super) fn recorded_successor(self, genesis: Hash64, output: &Path) -> Result<Option<Hash64>, CliError> {
        let Self::Successor { successor_of } = self else { return Ok(None) };
        let Some(binding) = read_binding(&binding_path(output)?)? else { return Ok(None) };
        if (binding.genesis, binding.predecessor) != (genesis, successor_of) {
            return Err(error("saved successor belongs to another genesis or predecessor"));
        }
        Ok(Some(binding.assignment))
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
        pin(&binding_path(&output).unwrap(), &Binding { genesis: id(1), predecessor: id(2), assignment: id(3), authority: id(4) })
            .unwrap();
        assert_eq!(selector.recorded_successor(id(1), &output).unwrap(), Some(id(3)));
        assert!(selector.recorded_successor(id(5), &output).is_err());
        assert!((Assignment::Successor { successor_of: id(5) }).recorded_successor(id(1), &output).is_err());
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
