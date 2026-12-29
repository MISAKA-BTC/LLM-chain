//! Read the current debit of one parent Job without waiting for the
//! end of every other window. Each owner is an independent snapshot.
//! The result neither grants a retry nor certifies successful acquisition.
use super::*;

impl DeliveryRun {
    pub fn job_usage(paths: &[PathBuf], job: &str) -> io::Result<Value> {
        let (first, rest) = paths.split_first().ok_or_else(bad)?;
        let run = Self::open_meter(first)?;
        let site = run.collection_site()?;
        let mut combined = Combined::default();
        let mut observed_at = BTreeMap::new();
        let mut observe = |current: &DeliveryRun| -> io::Result<()> {
            let local = current.collection_site()?;
            if local.key != site.key || !combined.owners.insert(local.id.clone()) {
                return Err(bad());
            }
            let report = current.collection_usage(Some(job))?;
            let at = report["at_unix_ms"].as_u64().ok_or_else(bad)?;
            observed_at.insert(local.id.clone(), at);
            combined.append_rows(local, report)
        };
        observe(&run)?;
        for other in rest {
            observe(&Self::open_meter(other)?)?;
        }

        Self::project_job(site, job, combined, observed_at)
    }

    pub(in crate::delivery::runtime::sites) fn project_job(
        site: &Site,
        job: &str,
        mut combined: Combined,
        observed_at: BTreeMap<String, u64>,
    ) -> io::Result<Value> {
        let mut attempts = 0u64;
        let mut unused = 0u64;
        let mut reserved = 0u128;
        let mut charged = 0u128;
        let mut missing = 0usize;
        let mut windows_closed = true;
        let mut rows = vec![];
        for (index, route) in site.shared.paths.iter().enumerate() {
            let cold = &site.shared.cold[route.cold];
            if cold.job != job {
                continue;
            }
            let owner = &site.owners[index];
            let at = *observed_at.get(owner).ok_or_else(bad)?;
            let transfer = &site.shared.plan.transfers[index];
            let until = transfer.deadline_ms.checked_sub(transfer.tail_ms).ok_or_else(bad)?;
            windows_closed &= at >= transfer.deadline_ms;
            let wire = u128::from(transfer.canonical_bytes) + u128::from(transfer.framing_and_openings);
            let mut row = if let Some(entry) = combined.rows.remove(&index) {
                if entry["job"].as_str() != Some(cold.material.as_str())
                    || entry["from"].as_str() != Some(transfer.from.as_str())
                    || entry["to"].as_str() != Some(transfer.to.as_str())
                    || entry["links"] != json!(transfer.links)
                {
                    return Err(bad());
                }
                entry
            } else {
                missing += 1;
                json!({"index":index,"job":cold.material,"from":transfer.from,"to":transfer.to,
                    "links":transfer.links,"binding":cold.binding,"charged_attempts":0,
                    "remaining_attempts":transfer.attempts,"successful_calls":0,"failed_attempts":0,
                    "unknown":0,"observed":[],"repeated_attempts":0,"reserved_bytes":"0"})
            };
            let used = row["charged_attempts"].as_u64().ok_or_else(bad)?;
            let remaining = row["remaining_attempts"].as_u64().ok_or_else(bad)?;
            if used.checked_add(remaining) != Some(u64::from(transfer.attempts)) {
                return Err(bad());
            }
            attempts = attempts.checked_add(used).ok_or_else(bad)?;
            unused = unused.checked_add(remaining).ok_or_else(bad)?;
            reserved = reserved.checked_add(wire * u128::from(transfer.attempts)).ok_or_else(bad)?;
            charged = charged.checked_add(wire * u128::from(used)).ok_or_else(bad)?;
            row["duty"] = json!({"site":owner,"job":job,"role":cold.role,"kind":cold.kind,"offset":route.offset,
                "upload":route.upload,"receiver":cold.receiver,"material":cold.material,"cold_bytes":cold.bytes});
            row["reservation"] = json!({"release_ms":transfer.release_ms,"end_ms":until,"deadline_ms":transfer.deadline_ms,
                "tail_ms":transfer.tail_ms,"canonical_bytes":transfer.canonical_bytes,
                "framing_and_openings":transfer.framing_and_openings,"peak":transfer.peak,"attempts":transfer.attempts,
                "wire_allowance_bytes":(wire * u128::from(transfer.attempts)).to_string(),
                "window_open_at_sample":(transfer.release_ms..until).contains(&at)});
            rows.push(row);
        }
        if rows.is_empty() || !combined.rows.is_empty() {
            return Err(bad());
        }
        let physical = combined.physical_axes(site)?;
        let mut axes = vec![];
        for (key, bytes) in combined.axes {
            let retries = combined.repeats.get(&key).ok_or_else(bad)?;
            axes.push(json!({"layer":key.0,"axis":key.1,"bytes":bytes.to_string(),"repeat_bytes":retries.to_string()}));
        }
        let mut report = json!({"scope":site.shared.plan.scope,"inventory_blake2b_256":faster_hex::hex_string(&site.key),
            "job":job,"at_unix_ms_by_site":observed_at,"rows":rows,"axes":axes,
            "windows_closed":windows_closed,"unexercised_rows":missing,
            "attempts_charged":attempts,"attempts_unused":unused,
            "wire_allowance_bytes":reserved.to_string(),"charged_wire_allowance_bytes":charged.to_string(),
            "unknown_attempts":combined.unknown,"failed_attempts":combined.failed,
            "rows_without_successful_calls":combined.without_success + missing,
            "incomplete_samples":combined.incomplete,"above_plan":combined.over_budget,
            "outside_transfer_window":combined.late,"atomic_snapshot":false,
            "availability_confirmed":false,"payment_confirmed":null,"retry_authorized":false});
        if let Some(axes) = physical {
            report["physical_axes"] = Value::Array(axes);
        }
        Ok(report)
    }
}
