use serde_json::{Value, json};

pub(super) fn timing(blue: u64, daa: u64, ready: u64, release: u64, deadline: u64) -> Value {
    json!({
        "readyParentBlue": ready,
        "preparationCandidateBlue": ready.checked_add(1),
        "execReleaseFromDaa": release,
        "execReleaseDeadlineExclusiveDaa": deadline,
        "selectedTipIsReadyParent": blue == ready,
        "selectedTipBeforePreparationDaaCut": daa < release,
        "execReleaseWindowAtTip": if daa < release { "before" } else if daa < deadline { "open" } else { "expired" },
        "preparationWindowAtTip": if daa >= release || blue > ready { "expired" }
            else if blue < ready { "before" } else { "ready_parent" },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_blue_at_release_start_is_too_late_for_preparation() {
        let view = |blue, daa| timing(blue, daa, 11, 20, 24);
        assert_eq!(view(10, 19)["preparationWindowAtTip"], "before");
        assert_eq!(view(11, 19)["preparationWindowAtTip"], "ready_parent");
        assert_eq!(view(11, 20)["preparationWindowAtTip"], "expired");
        assert_eq!(view(12, 19)["preparationWindowAtTip"], "expired");
        assert_eq!(view(11, 20)["execReleaseWindowAtTip"], "open");
        assert_eq!(view(11, 24)["execReleaseWindowAtTip"], "expired");
    }
}
