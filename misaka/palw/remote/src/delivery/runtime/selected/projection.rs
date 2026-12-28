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
        let (_lock, latest) = run.0.read_spent(false)?;
        if latest != data || bounded_file(&holder.join(PIN))? != run.owner()? || now()? < at {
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
