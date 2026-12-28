//! Cross-check the selected aggregate. Supply, release and owner diversity
//! are evaluated by the native market, never reconstructed from this view.
use super::*;

pub(super) fn check_draw(m: &Value) -> Check<()> {
    let c = &m["auctionControl"];
    let elapsed = number(&m["elapsedMs"])?;
    let offset = elapsed % ROUND_MS;
    let status = c["outcome"].as_str().ok_or(())?;
    let assigned = c["assigned"].as_bool().ok_or(())?;
    let pending = status == "pending";
    check(c["waiting"] == pending && m["waitingForDraw"] == pending)?;
    if elapsed >= SWITCH_MS || status == "open" {
        check(["boundary", "frozenAtMs", "decidedAtMs"].iter().all(|&k| c.get(k) == Some(&Value::Null)))?;
        return check(if elapsed >= SWITCH_MS {
            status == "continuous" && !assigned
        } else {
            offset < RANDOM_MS && m.get("cutoffElapsedMs") == Some(&Value::Null)
        });
    }
    let i = number(&c["boundary"])?;
    check(i < 10)?;
    let boundary = RANDOM_MS + i * SLOT_MS;
    let frozen = number(&c["frozenAtMs"])?;
    check(offset >= boundary && (assigned || (i == 0 && status == "unassigned")))?;
    check(match status {
        "last" => i == 9,
        "unassigned" => !assigned,
        "timeout" | "skipped" => i < 9 && offset >= boundary + SLOT_MS,
        "pending" | "continue" => i < 9 && offset < boundary + SLOT_MS,
        "draw" | "conflict" | "rejected" => i < 9,
        _ => false,
    })?;
    if status == "continue" {
        check(m.get("cutoffElapsedMs") == Some(&Value::Null))?;
    } else {
        check(number(&m["cutoffElapsedMs"])? == elapsed - offset + boundary)?;
    }
    // The frozen and decided timestamps use the rate clock. Compare them
    // to each other, not directly to the relative listing elapsed time.
    if pending {
        check(c.get("decidedAtMs") == Some(&Value::Null))
    } else {
        let decided = number(&c["decidedAtMs"])?;
        check(decided >= frozen && (!matches!(status, "unassigned" | "last" | "skipped") || decided == frozen))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draw_reopens_only_during_its_original_interval_and_a_timeout_keeps_the_cutoff() {
        let mut m = json!({"elapsedMs":"750000","waitingForDraw":true,"cutoffElapsedMs":"750000",
            "auctionControl":{"boundary":"0","frozenAtMs":"9007199254740993","decidedAtMs":null,
                "outcome":"pending","assigned":true,"waiting":true}});
        assert!(check_draw(&m).is_ok());
        m["auctionControl"]["decidedAtMs"] = json!("9007199254740994");
        assert!(check_draw(&m).is_err());
        m["waitingForDraw"] = json!(false);
        m["auctionControl"]["waiting"] = json!(false);
        m["auctionControl"]["outcome"] = json!("continue");
        assert!(check_draw(&m).is_err());
        m["cutoffElapsedMs"] = Value::Null;
        assert!(check_draw(&m).is_ok());
        m["elapsedMs"] = json!("765000");
        assert!(check_draw(&m).is_err());
        m["auctionControl"]["outcome"] = json!("timeout");
        m["cutoffElapsedMs"] = json!("750000");
        assert!(check_draw(&m).is_ok());
        m["auctionControl"]["decidedAtMs"] = json!("9007199254740992");
        assert!(check_draw(&m).is_err());
    }
}
