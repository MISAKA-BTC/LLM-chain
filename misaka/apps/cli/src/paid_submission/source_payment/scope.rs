//! Protect the original unit-only operation against simultaneous use by
//! old and scoped clients. The shared hold is an exclusion, never a grant.
//! The inputs and each one-shot stage remain under the individual operation.
use super::*;

pub(super) fn operation(legacy: Hash64, scope: Option<SourceScopeV2>) -> Result<Hash64, CliError> {
    match scope {
        None => Ok(legacy),
        Some(s) => digest(&("case-source-unit-v1", legacy, s)),
    }
}

pub(super) fn guard(genesis: Hash64, operation: Hash64) -> Result<RequiredHold, CliError> {
    let owner = digest(&("case-scoped-only-v1", genesis, operation))?;
    let mut keys = vec![inventory::client_slot(genesis, "case-payment-v2", operation)?];
    // A surviving old signature or dispatch reservation must also preclude
    // re-enrollment if the old outbox or its input links were lost.
    for name in ["consents", "registration", "send-registration", "payment", "send-payment"] {
        keys.extend(stage_hold(operation, owner, name)?.keys);
    }
    keys.sort_unstable_by_key(|key| key.as_bytes());
    Ok(RequiredHold { owner, keys })
}

fn occupied(root: &Path, hold: &RequiredHold) -> Result<bool, CliError> {
    for key in &hold.keys {
        if misaka_input_reservations::occupied(root, &key.as_bytes()).map_err(error)? {
            return Ok(true);
        }
    }
    Ok(false)
}

// Before freezing a new series member, reject an already signed operation
// even if all its inputs changed. This read never grants the spend. The
// book repeats exclusion under its write lock at actual enrollment.
pub(super) fn preflight(root: &Path, genesis: Hash64, legacy: Hash64, operation: Hash64) -> CliResult {
    if occupied(root, &guard(genesis, operation)?)? {
        return Err(error("Case unit already reserved; reopen its original grant and journal"));
    }
    if legacy != operation {
        let old = guard(genesis, legacy)?;
        if occupied(root, &old)? {
            old.verify(root).map_err(|_| error("Case unit has an earlier unscoped reservation"))?;
        }
    }
    Ok(())
}

pub(super) fn reserve(root: &Path, genesis: Hash64, legacy: Hash64) -> CliResult {
    let hold = guard(genesis, legacy)?;
    if !misaka_input_reservations::occupied(root, &hold.keys[0].as_bytes()).map_err(error)? {
        hold.prepare(root, Mode::Fresh).and_then(|p| p.commit()).map_err(error)?;
    }
    // Never adopt a holder by key alone, even after a restart. A competing
    // old grant must finish on the exact old journal and stage names.
    hold.verify(root).map_err(|_| error("Case unit has a different or incomplete reservation; retain its original journal"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_case_grant_and_any_old_stage_exclude_scoped_reenrollment() {
        let tmp = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let old = inventory::client_hold(h(1), &tmp.path().join("old"), "case-payment-v2", h(2), h(3), [Point::new(h(4), 0)]).unwrap();
        let root = tmp.path().join("book");
        old.prepare(&root, Mode::Fresh).unwrap().commit().unwrap();
        assert!(preflight(&root, h(1), h(2), h(9)).is_err());
        assert!(reserve(&root, h(1), h(2)).is_err());
        old.verify(&root).unwrap();
        for name in ["consents", "registration", "send-registration", "payment", "send-payment"] {
            let stage = stage_hold(h(2), h(3), name).unwrap();
            let isolated = tmp.path().join(name);
            stage.prepare(&isolated, Mode::Fresh).unwrap().commit().unwrap();
            assert!(preflight(&isolated, h(1), h(2), h(9)).is_err());
            assert!(reserve(&isolated, h(1), h(2)).is_err());
            stage.verify(&isolated).unwrap();
        }
    }

    #[test]
    fn typed_case_payments_share_only_the_legacy_exclusion_across_restarts() {
        let tmp = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let root = tmp.path().join("book");
        let hold = |op, n: u64| {
            inventory::client_hold(h(1), &tmp.path().join(n.to_string()), "case-payment-v2", op, h(n), [Point::new(h(n), 0)]).unwrap()
        };
        let a = SourceScopeV2 { kind: SourceScopeKindV2::Input, source: h(5) };
        let b = SourceScopeV2 { kind: SourceScopeKindV2::ArtifactInventory, ..a };
        let left = operation(h(2), Some(a)).unwrap();
        let right = operation(h(2), Some(b)).unwrap();
        reserve(&root, h(1), h(2)).unwrap();
        assert!(hold(h(2), 6).prepare(&root, Mode::Fresh).is_err());
        hold(left, 7).prepare(&root, Mode::Fresh).unwrap().commit().unwrap();
        stage_hold(left, h(7), "send-payment").unwrap().prepare(&root, Mode::Fresh).unwrap().commit().unwrap();
        reserve(&root, h(1), h(2)).unwrap();
        assert!(preflight(&root, h(1), h(2), left).is_err());
        assert!(preflight(&root, h(1), h(2), h(2)).is_err());
        preflight(&root, h(1), h(2), right).unwrap();
        assert!(hold(left, 8).prepare(&root, Mode::Fresh).is_err());
        assert!(hold(right, 7).prepare(&root, Mode::Fresh).is_err());
        hold(right, 8).prepare(&root, Mode::Fresh).unwrap().commit().unwrap();
        stage_hold(right, h(8), "send-payment").unwrap().prepare(&root, Mode::Fresh).unwrap().commit().unwrap();
        hold(left, 7).verify(&root).unwrap();
        hold(right, 8).verify(&root).unwrap();
        assert!(stage_hold(left, h(8), "send-payment").unwrap().prepare(&root, Mode::Fresh).is_err());
    }
}
