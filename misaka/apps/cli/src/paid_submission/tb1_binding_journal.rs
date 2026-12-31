//! Preserve the complete funded KEY before the final selected-tip RPC.
//! Only the normal caller can release the packet after its live check succeeds.
use super::{
    CliError, error,
    signing_journal::{Journal, Step, digest},
};
use serde_json::Value;
use std::path::Path;

const LIMIT: usize = 2 << 20;

pub(super) fn retain(directory: &Path, request: &Value, sign: impl FnOnce() -> Result<Value, CliError>) -> Result<Value, CliError> {
    let journal = Journal::open(directory, digest(request)?)?;
    match journal.begin("binding", request, LIMIT)? {
        Step::Saved(packet) => Ok(packet),
        Step::Fresh(pending) => {
            let packet = sign()?;
            pending.complete(&packet)?;
            journal.inspect("binding", request, LIMIT)?.ok_or_else(|| error("missing completed TB1 binding after durable write"))
        }
    }
}

/// KPF01 is a binary request for the owner, never a funded transaction.
/// Keep its original format and publish no success indication until the
/// caller has separately rechecked the selected parent.
pub(super) fn retain_possessions(output: &Path, sign: impl FnOnce() -> Result<Vec<u8>, CliError>) -> Result<usize, CliError> {
    use std::{fs, io::Write};
    let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let directory = fs::File::open(parent).map_err(error)?;
    misaka_palw_remote::monetary_material::try_exclusive_lease(&directory).map_err(error)?;
    match fs::symlink_metadata(output) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(error(e)),
        Ok(_) => return Err(error("TB1 possession output already exists. Check the original before proceeding")),
    }
    let mut len = 0;
    // Open the temporary output before accessing the duty keys.
    super::persist_new(output, |file| {
        let packet = sign()?;
        len = packet.len();
        file.write_all(&packet).map_err(error)
    })?;
    Ok(len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn possession_packet_survives_interrupted_tip_check() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("seat.kpf");
        let packet = b"TB1KPF01\x00\xff";
        assert_eq!(
            retain_possessions(&path, || {
                assert!(retain_possessions(&path, || panic!("concurrent signing")).is_err());
                Ok(packet.to_vec())
            })
            .unwrap(),
            packet.len()
        );
        // Simulate losing the RPC response and restarting the command.
        assert!(retain_possessions(&path, || panic!("repeated signing")).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), packet);
        let link = home.path().join("broken");
        std::os::unix::fs::symlink("missing", &link).unwrap();
        assert!(retain_possessions(&link, || panic!("symlink target")).is_err());
        assert!(retain_possessions(&home.path().join("missing/out"), || panic!("missing directory")).is_err());
    }

    #[test]
    fn saved_before_post_sign_rpc_and_never_signs_again() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("stage");
        let scope = json!({"seat":0, "block":"original", "fee":652062});
        let signed = json!({"transactions":[{"signatureScript":"010203"}]});
        let first = retain(&path, &scope, || Ok(signed.clone())).unwrap();
        // Drop all in-memory results as if the RPC failed or the tip moved.
        drop(first);
        assert_eq!(retain(&path, &scope, || panic!("second signing")).unwrap(), signed);
        let changed = json!({"seat":0, "block":"next", "fee":652062});
        assert!(retain(&path, &changed, || panic!("other scope")).is_err());
        assert!(retain(&path, &json!({"seat":1}), || panic!("other seat")).is_err());
    }

    #[test]
    fn uncertain_signing_or_lost_result_never_issues_another_intent() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("stage");
        let scope = json!({"input":1});
        assert!(retain(&path, &scope, || Err(error("unknown result"))).is_err());
        assert!(retain(&path, &scope, || panic!("unauthorized retry")).is_err());
        let other = home.path().join("other");
        retain(&other, &scope, || Ok(json!({"data":"original"}))).unwrap();
        std::fs::remove_file(other.join("binding.completed.json")).unwrap();
        assert!(retain(&other, &scope, || panic!("missing result")).is_err());
    }
}
