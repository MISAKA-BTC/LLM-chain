//! Both earlier cuts and today's balances come from one selected walk.
//! No new fee can accrue after the first lock. Payouts can still drain.
use super::*;

pub const LOCK_VIEW: &str = "gc2-court-service-lock-v3";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Locked {
    current: Envelope,
    lock: Snapshot,
    // Required array. Zero entries means economic publication succeeded.
    missed: Vec<Snapshot>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LockObservation {
    pub current: LedgerObservation,
    pub lock: CourtServiceCutV3,
    pub missed: Option<CourtServiceCutV3>,
}

impl LockObservation {
    pub fn encode(
        genesis: Hash64,
        query: Query,
        generation: u64,
        epoch: u64,
        ledger: CourtServiceLedgerV3,
    ) -> io::Result<GetPalwFenceScheduleResponse> {
        let line = |r: CourtSourcePaymentV3| Line { source: r.source, paid: r.paid.to_string(), queued: r.queued.to_string() };
        let cut = |c: CourtServiceCutV3| -> io::Result<Snapshot> {
            if c.visible.len() > DISPLAYED_FILINGS {
                return Err(bad());
            }
            Ok(Snapshot {
                block: c.block,
                sources: c.sources.to_string(),
                paid: c.paid.to_string(),
                queued: c.queued.to_string(),
                visible: c.visible.into_iter().map(line).collect(),
            })
        };
        if ledger.visible.len() > DISPLAYED_FILINGS {
            return Err(bad());
        }
        let w = Locked {
            current: Envelope {
                totals: Wire::new(LOCK_VIEW, genesis, query, generation, epoch, ledger.totals),
                visible: ledger.visible.into_iter().map(line).collect(),
            },
            lock: cut(ledger.at_lock.ok_or_else(bad)?)?,
            missed: ledger.at_miss.into_iter().map(cut).collect::<io::Result<_>>()?,
        };
        let view_json = serde_json::to_string(&w).map_err(|_| bad())?;
        let reply = GetPalwFenceScheduleResponse { available: true, found: true, now_daa: ledger.totals.parent_daa, view_json };
        Self::decode(&reply, genesis, query, ledger.totals.committed_root)?;
        Ok(reply)
    }

    pub fn decode(reply: &GetPalwFenceScheduleResponse, genesis: Hash64, query: Query, root: Hash64) -> io::Result<Self> {
        query.key()?;
        if !reply.available || !reply.found || reply.view_json.len() > 3 * SOURCE_BYTES || [genesis, root].contains(&Hash64::default())
        {
            return Err(bad());
        }
        let w: Locked = serde_json::from_str(&reply.view_json).map_err(|_| bad())?;
        let current = LedgerObservation::checked(w.current, LOCK_VIEW, reply.now_daa, genesis, query, root)?;
        Self::check(current, w.lock, w.missed)
    }

    pub(super) fn check(current: LedgerObservation, lock: Snapshot, cuts: Vec<Snapshot>) -> io::Result<Self> {
        let lock = lock.against(&current)?;
        let totals = current.totals;
        if cuts.len() > 1
            || lock.sources != totals.sources
            || lock.visible.len() != current.visible.len()
            || lock.paid.checked_add(lock.queued) != totals.paid.checked_add(totals.queued)
            || lock
                .visible
                .iter()
                .zip(&current.visible)
                .any(|(a, b)| a.source != b.source || a.paid.checked_add(a.queued) != b.paid.checked_add(b.queued))
        {
            return Err(bad());
        }
        let missed = if let Some(snapshot) = cuts.into_iter().next() {
            let at_lock = LedgerObservation {
                totals: Observation { paid: lock.paid, queued: lock.queued, ..totals },
                visible: lock.visible.clone(),
            };
            let missed = snapshot.against(&at_lock)?;
            if missed.block == lock.block && missed != lock {
                return Err(bad());
            }
            Some(missed)
        } else {
            None
        };
        Ok(Self { current, lock, missed })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_and_lock_observations_must_agree_on_a_single_crossing_and_never_move_paid_backwards() {
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(1), parent: h(2), claim: h(3) };
        let totals = CourtServicePaymentsV3 { committed_root: h(4), parent_daa: 12, sources: 1, paid: 15, queued: 0 };
        let line = |paid, queued| CourtSourcePaymentV3 { source: h(5), paid, queued };
        let cut =
            |id, p, u| CourtServiceCutV3 { block: h(id), sources: 1, paid: p as u128, queued: u as u128, visible: vec![line(p, u)] };
        let encode = |miss, lock| {
            LockObservation::encode(
                h(6),
                q,
                4,
                5,
                CourtServiceLedgerV3 { booked_services: None, failure_batch: None, reporter: None, inventory: None, credits: None, totals, visible: vec![line(15, 0)], at_miss: miss, at_lock: Some(lock) },
            )
        };
        let l = cut(9, 5, 10);
        let reply = encode(Some(cut(8, 0, 5)), l.clone()).unwrap();
        let view = LockObservation::decode(&reply, h(6), q, h(4)).unwrap();
        assert_eq!(view.lock, l);
        assert_eq!(view.missed.unwrap().paid, 0);
        assert!(CutObservation::decode(&reply, h(6), q, h(4)).is_err());
        assert!(encode(None, l.clone()).is_ok());
        assert!(encode(Some(l.clone()), l.clone()).is_ok());
        assert!(encode(Some(cut(9, 0, 5)), l.clone()).is_err());
        assert!(encode(Some(cut(8, 6, 0)), l).is_err());
        assert!(encode(None, cut(9, 5, 9)).is_err());
    }
}
