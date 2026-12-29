//! Re-evaluate the remaining wire envelope under the original spent lock.
//! No new rate estimate, credit, expiry, or release is inferred here.
use super::*;

// Keep logical and physical projections separate even if a host uses a
// provider name. Links see the entire bidirectional request exactly once.
type Key = (bool, Axis);
fn axes(t: &Transfer, shared: bool, addresses: Option<&BTreeMap<&str, &Endpoint>>) -> io::Result<Vec<(Key, u128)>> {
    let back = u128::from(t.framing_and_openings);
    let total = u128::from(t.canonical_bytes) + back;
    let mut rows = vec![];
    let mut add = |physical, from: &String, to: &String| {
        rows.push(((physical, Axis::Out(from.clone())), total));
        rows.push(((physical, Axis::In(to.clone())), total));
        // Same framing convention as preflight_inner: a local booking
        // owns the forward envelope, a shared one also bounds the reverse.
        if shared && back != 0 {
            rows.push(((physical, Axis::Out(to.clone())), back));
            rows.push(((physical, Axis::In(from.clone())), back));
        }
    };
    add(false, &t.from, &t.to);
    if let Some(map) = addresses {
        add(true, &map.get(t.from.as_str()).ok_or_else(bad)?.host, &map.get(t.to.as_str()).ok_or_else(bad)?.host);
    }
    for link in &t.links {
        rows.push(((false, Axis::Link(link.clone())), total));
    }
    Ok(rows)
}

fn unavailable() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "remaining work exceeds the original host or shared link window")
}

impl DeliveryRun {
    fn local_remaining(&self, index: usize, chosen: Option<usize>, data: &[u8], at: u64) -> io::Result<u32> {
        let t = &self.0.transfers[index];
        let off = PREFIX + index * SLOT;
        let uses = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
        let binding: [u8; 32] = data[off + 4..off + SLOT].try_into().unwrap();
        if let Some(site) = &self.0.site {
            site.validate_used(index, uses, &binding)?;
        } else if (uses == 0) != (binding == [0; 32]) {
            return Err(bad());
        }
        let remaining = t.attempts.checked_sub(uses).ok_or_else(bad)?;
        // The chosen lease has already been acquired by this request and
        // its previous totals checked. Its debit is still in remaining.
        if uses == 0 || chosen == Some(index) {
            return Ok(remaining);
        }
        let path = self.directory().join(index.to_string());
        if !fs::symlink_metadata(&path)?.is_file() {
            return Err(bad());
        }
        let mut file = File::options().read(true).write(true).open(path)?;
        match file.try_lock() {
            Ok(()) => {
                let totals = usage::Totals::load(&mut file, self.0.hash, index, binding, uses)?;
                totals.check_shared_clock(t.release_ms, at)?;
                if totals.above_plan() && at < t.deadline_ms - t.tail_ms {
                    return Err(unavailable());
                }
                Ok(remaining)
            }
            Err(TryLockError::WouldBlock) => {
                // A charged but still live request occupies the shared path.
                if at >= t.deadline_ms - t.tail_ms {
                    return Err(unavailable());
                }
                remaining.checked_add(1).ok_or_else(bad)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// The caller holds the spent ledger. Job compares the complete unsigned
    /// demand. A transfer compares the axes it will actually use, so a slow
    /// unrelated connection cannot strand independent work.
    pub(in crate::delivery::runtime) fn check_remaining(
        &self,
        data: &[u8],
        at: u64,
        job: Option<&str>,
        chosen: Option<usize>,
    ) -> io::Result<()> {
        self.remaining_until(data, at, job, chosen).map(drop)
    }

    // Latest *inclusive* local start under these immutable rates and
    // debits. A caller holding several spent locks can recheck the whole
    // set at the final clock without caching every site's full inventory.
    pub(in crate::delivery::runtime) fn remaining_until(
        &self,
        data: &[u8],
        at: u64,
        job: Option<&str>,
        chosen: Option<usize>,
    ) -> io::Result<u64> {
        self.remaining_jobs_until(data, at, job.as_slice(), chosen)
    }

    // A future Job may share physical axes with any other obligation.
    // Read each local debit once and take the union of affected axes.
    pub(in crate::delivery::runtime) fn remaining_jobs_until(
        &self,
        data: &[u8],
        at: u64,
        jobs: &[&str],
        chosen: Option<usize>,
    ) -> io::Result<u64> {
        // Preserve the existing transport contract for obligations already
        // accepted without placement. New admission must check the original
        // logical limits even without a separate physical host declaration.
        let mut until = u64::MAX;
        if chosen.is_none()
            && let Some(rates) = &self.0.resident_rates
        {
            until = self.plan_until(data, at, jobs, chosen, None, rates)?;
        }
        let Some(site) = self.0.site.as_ref().or_else(|| self.0.common.as_ref().map(|r| &r.site)) else { return Ok(until) };
        if chosen.is_some() && site.shared.placement.is_none() {
            return Ok(until);
        }
        Ok(until.min(self.plan_until(data, at, jobs, chosen, Some(site), &site.shared.plan.rates)?))
    }

    fn plan_until(
        &self,
        data: &[u8],
        at: u64,
        jobs: &[&str],
        chosen: Option<usize>,
        site: Option<&Site>,
        rates: &[Rate],
    ) -> io::Result<u64> {
        let mut last_start = u64::MAX;
        let addresses = site.and_then(|s| s.shared.placement.as_ref()).map(Placement::addresses).transpose()?;
        let mut local = BTreeMap::new();
        let transfers = if let Some(site) = site {
            let shared = &site.shared;
            if self.0.common.is_some() {
                let mapping = shared.residents.iter().find(|m| m.owner == site.id).ok_or_else(bad)?;
                for (index, &row) in mapping.rows.iter().enumerate() {
                    local.insert(row, index);
                }
            } else {
                for (i, owner) in site.owners.iter().enumerate() {
                    if owner == &site.id {
                        local.insert(i, i);
                    }
                }
            }
            &shared.plan.transfers
        } else {
            local.extend((0..self.0.transfers.len()).map(|i| (i, i)));
            &self.0.transfers
        };
        let mut loads = BTreeMap::<Key, Vec<(u64, u128)>>::new();
        let mut unseen = jobs.iter().copied().collect::<BTreeSet<_>>();
        for (i, t) in transfers.iter().enumerate() {
            let job = site.map_or(t.job.as_str(), |s| s.shared.cold[s.shared.paths[i].cold].job.as_str());
            if chosen.is_some_and(|n| local.get(&i) == Some(&n)) || jobs.contains(&job) {
                unseen.remove(job);
                if at >= t.deadline_ms - t.tail_ms {
                    return Err(unavailable());
                }
                last_start = last_start.min(t.deadline_ms - t.tail_ms - 1);
                for (key, _) in axes(t, site.is_some(), addresses.as_ref())? {
                    loads.entry(key).or_default();
                }
            }
        }
        if loads.is_empty() || !unseen.is_empty() {
            return Err(bad());
        }
        for (i, t) in transfers.iter().enumerate() {
            let end = t.deadline_ms - t.tail_ms;
            let charged = axes(t, site.is_some(), addresses.as_ref())?;
            if !charged.iter().any(|(key, _)| loads.contains_key(key)) {
                continue;
            }
            let remaining = if let Some(&n) = local.get(&i) {
                self.local_remaining(n, chosen, data, at)?
            } else {
                // No observation about another machine can mint headroom.
                t.attempts
            };
            if end <= at || remaining == 0 {
                continue;
            }
            for (key, unit) in charged {
                if let Some(flow) = loads.get_mut(&key) {
                    flow.push((end, unit.checked_mul(u128::from(remaining)).ok_or_else(bad)?));
                }
            }
        }
        // All later starts already passed the full static interval test.
        // Only intervals whose left edge moved to 'at' can now get tighter.
        let rates: BTreeMap<_, _> = rates.iter().map(|r| (r.axis.clone(), r.cap_bps)).collect();
        for ((_, axis), mut flow) in loads {
            let cap = rates.get(&axis).copied().flatten().filter(|&n| n > 0).ok_or_else(bad)?;
            flow.sort_unstable_by_key(|&(end, _)| end);
            let mut work = 0u128;
            for (end, bytes) in flow {
                work = work.checked_add(bytes.checked_mul(8000).ok_or_else(bad)?).ok_or_else(bad)?;
                let needed = u64::try_from(work.div_ceil(u128::from(cap))).map_err(|_| unavailable())?;
                last_start = last_start.min(end.checked_sub(needed).ok_or_else(unavailable)?);
                if at > last_start {
                    return Err(unavailable());
                }
            }
        }
        Ok(last_start)
    }
}
