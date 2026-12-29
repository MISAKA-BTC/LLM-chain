//! Read the same pinned inventory as the current unsigned Job. There is
//! no new signing authority, grant, meter initialization or selected receipt.
use super::*;

const MAX_LATER: usize = 16;

impl DeliveryRun {
    /// Return the later ordinals whose local transfer rows remain wholly
    /// unused and fit together with today's Job. The caller checks the
    /// consensus-time review turns against the exact same booking bytes.
    /// None means there is no configured wall-clock meter.
    pub fn resident_delivery_room(
        holder: &Path,
        booking_bytes: &[u8],
        template: Hash64,
        current: u64,
        later: &[u64],
    ) -> io::Result<Option<Vec<u64>>> {
        Self::project_resident(holder, booking_bytes, template, current, later, None)
    }

    /// All future ordinals are from the same frozen template. Bind the
    /// shared material to the offered asset, before any future Job exists.
    pub fn resident_trial_delivery_room(
        holder: &Path,
        booking_bytes: &[u8],
        trial: &ResidentJobTrialV1,
        later: &[u64],
    ) -> io::Result<Option<Vec<u64>>> {
        let offer = &trial.offer;
        let asset = (offer.network, offer.job.class_id, offer.job.model_root);
        Self::project_resident(holder, booking_bytes, trial.template, trial.ordinal, later, Some(asset))
    }

    fn project_resident(
        holder: &Path,
        booking_bytes: &[u8],
        template: Hash64,
        current: u64,
        later: &[u64],
        asset: Option<(Hash64, Hash64, Hash64)>,
    ) -> io::Result<Option<Vec<u64>>> {
        if later.len() > MAX_LATER || later.first().is_some_and(|n| *n <= current) || later.windows(2).any(|w| w[0] >= w[1]) {
            return Err(invalid());
        }
        let Some(run) = Self::resident(holder, false)? else { return Ok(None) };
        let (plan, expected, _) = booking::load(&run.0.plan, booking_bytes)?;
        if expected != run.0.hash || plan.transfers != run.0.transfers {
            return Err(invalid());
        }
        // Avoid holding the meter while computing concurrent demand. Any
        // intervening debit invalidates this estimate, including on retries.
        let (lock, data) = run.0.read_spent(false)?;
        let at = now()?;
        drop(lock);
        let available = project(plan, &data, at, template, current, later)?;
        let jobs: Vec<_> = std::iter::once(current).chain(available.iter().copied()).map(|n| format!("{template}/{n}")).collect();
        let keys = jobs.iter().map(String::as_str).collect::<Vec<_>>();
        if let Some(common) = &run.0.common {
            let (network, class, root) = asset.ok_or(io::ErrorKind::WouldBlock)?;
            for job in &jobs {
                common.check_asset(job, network, class, root)?;
            }
            common.preflight_jobs(&keys, at)?;
        }
        let (_lock, latest) = run.0.read_spent(false)?;
        if latest != data || bounded_file(&holder.join(PIN))? != run.owner()? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if let Some(common) = &run.0.common {
            common.site.review(&run.0.plan)?;
        }
        // A charged retry can still be in flight. Inspect actual usage
        // under the same spent lock and charge unseen sites at full cost.
        let physical = run.remaining_jobs_until(&latest, at, &keys, None)?;
        let last = run
            .0
            .transfers
            .iter()
            .filter(|t| jobs.contains(&t.job))
            .try_fold(physical, |last, t| Some(last.min(t.deadline_ms.checked_sub(t.tail_ms)?.checked_sub(1)?)))
            .ok_or_else(invalid)?;
        if !(at..=last).contains(&now()?) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(Some(available))
    }
}

pub(super) fn project(mut plan: Plan, data: &[u8], at: u64, template: Hash64, current: u64, later: &[u64]) -> io::Result<Vec<u64>> {
    if data.len() != PREFIX + plan.transfers.len() * SLOT || at < u64::from_le_bytes(data[32..PREFIX].try_into().unwrap()) {
        return Err(invalid());
    }
    let mut available = Vec::new();
    for ordinal in std::iter::once(current).chain(later.iter().copied()) {
        let job = format!("{template}/{ordinal}");
        // Includes the normalized producer and owner rows as well as all
        // mandatory reviewer turns. A partial prior spend is never free.
        let mut found = false;
        let fresh = plan.transfers.iter().enumerate().filter(|(_, t)| t.job == job).all(|(i, t)| {
            found = true;
            let off = PREFIX + i * SLOT;
            data[off..off + 4] == [0; 4] && t.deadline_ms.checked_sub(t.tail_ms).is_some_and(|end| at < end)
        });
        if !found || !fresh {
            if ordinal == current {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            continue;
        }
        for transfer in plan.transfers.iter_mut().filter(|t| t.job == job) {
            transfer.release_ms = transfer.release_ms.max(at);
        }
        if ordinal != current {
            available.push(ordinal);
        }
    }
    // Preserve all other traffic at its original cost. Never count elapsed
    // wall time toward a fresh transfer, nor grant consensus time from it.
    let report = preflight(plan).map_err(io::Error::other)?;
    if report.insufficient || report.missing_limits {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(available)
}
