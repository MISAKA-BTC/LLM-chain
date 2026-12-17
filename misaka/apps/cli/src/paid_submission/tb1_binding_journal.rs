//! Preserve the complete funded KEY before the final selected-tip RPC.
//! Only the normal caller can release the packet after its live check succeeds.
use super::{CliError, error, signing_journal::{Journal, Step, digest}};
use serde_json::Value;
use std::path::Path;

const LIMIT: usize = 2 << 20;

pub(super) fn retain(
    directory: &Path,
    request: &Value,
    sign: impl FnOnce() -> Result<Value, CliError>,
) -> Result<Value, CliError> {
    let journal = Journal::open(directory, digest(request)?)?;
    match journal.begin("binding", request, LIMIT)? {
        Step::Saved(packet) => Ok(packet),
        Step::Fresh(pending) => {
            let packet = sign()?;
            pending.complete(&packet)?;
            journal.inspect("binding", request, LIMIT)?
                .ok_or_else(|| error("missing completed TB1 binding after durable write"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
