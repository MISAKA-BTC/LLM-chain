//! Resolve the selected round before opening other committees' bodies.
use super::*;
use crate::palw_state_v2::PalwChainStateV2;
#[derive(Clone, Copy)]
pub(super) enum Read {
    Full,
    Poll,
    Route { sequence: u64, slot: u8, round: Hash64 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    Full,
    Poll,
    Original(u64),
    Review(Hash64),
}
impl Read {
    pub(super) fn resolve(self, state: &PalwChainStateV2, lease: Hash64) -> io::Result<Option<Scope>> {
        let (sequence, slot, round) = match self {
            Self::Full => return Ok(Some(Scope::Full)),
            Self::Poll => return Ok(Some(Scope::Poll)),
            Self::Route { sequence, slot, round } => (sequence, slot, round),
        };
        if slot > 1 {
            return Ok(None);
        }
        // The index re-derives the full ID from the native plan and slot.
        let Some((row, purpose)) = state.fast_vss_round(round)? else { return Ok(None) };
        if row.reclaimed_at.is_some() || row.plan.lease != lease || row.plan.cycle_sequence != sequence || slot != purpose {
            return Ok(None);
        }
        if row.plan.is_execution() {
            Ok(Some(Scope::Original(sequence)))
        } else if row.plan.version == 2 || row.plan.listing_pair().is_some() {
            Ok(Some(Scope::Review(row.id())))
        } else {
            Err(invalid("unknown selected cycle kind"))
        }
    }
}
impl Scope {
    pub(super) fn original(self, n: u64) -> bool {
        match self {
            Self::Full | Self::Poll => true,
            Self::Original(s) => s == n,
            Self::Review(_) => false,
        }
    }
    pub(super) fn review(self, id: Hash64) -> bool {
        match self {
            Self::Full | Self::Poll => true,
            Self::Original(_) => false,
            Self::Review(s) => s == id,
        }
    }
    pub(super) fn live(self, now: u64, start: u64, end: u64, terminal: bool) -> bool {
        self == Self::Full || (!terminal && (start..=end).contains(&now))
    }
    // Only the poll creates public/Ready packets. A peer connection
    // handles private exchange or a signed short-freeze vote.
    fn needs_preparation(self, ready: bool, now: u64, phases: [u64; 6]) -> bool {
        self == Self::Full || (self == Self::Poll && !ready && phases[1] < now && now <= phases[5])
    }
    pub(super) fn rounds(
        self,
        state: &PalwChainStateV2,
        refs: [ExecutionRoundRefV2; 2],
        joint_ready: bool,
        now: u64,
        phases: [u64; 6],
        bytes: &mut usize,
    ) -> io::Result<Vec<RoundSnapshotV1>> {
        let prepare = self.needs_preparation(joint_ready, now, phases);
        let mut rows = Vec::with_capacity(2);
        for round in refs {
            let id = round.id();
            let (public, ready) = if prepare {
                (state.fast_vss_packets(id, false)?, state.fast_vss_packets(id, true)?)
            } else {
                (Vec::new(), Vec::new())
            };
            let short_freeze = state.fast_vss_short_freeze(id)?;
            let releases = state.fast_vss_releases(id)?;
            for payload in
                public.iter().chain(&ready).map(|r| &r.payload).chain(short_freeze.iter().chain(&releases).map(|r| &r.payload))
            {
                charge(bytes, payload.len())?;
            }
            let freeze = state.fast_vss_freeze(id)?;
            let certificate = state.fast_vss_certificate(id)?;
            // A release after Ready still requires the qualified dealer ends.
            let ends = if prepare || (joint_ready && freeze.is_some() && certificate.is_none()) {
                state.fast_vss_dealer_ends(id)?
            } else {
                None
            };
            rows.push(RoundSnapshotV1 { round, public, ready, ends, freeze, short_freeze, releases, certificate });
        }
        Ok(rows)
    }
}
pub(super) fn charge(bytes: &mut usize, extra: usize) -> io::Result<()> {
    *bytes = bytes
        .checked_add(extra)
        .filter(|n| *n <= MAX_SNAPSHOT_BYTES)
        .ok_or_else(|| invalid("cycle snapshot exceeds bounded retained bytes"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_route_does_not_charge_other_reviews_of_the_same_job_sequence() {
        let a = Hash64::from_u64_word(1);
        let b = Hash64::from_u64_word(2);
        for (scope, expected) in [(Scope::Original(9), [true, false, false]), (Scope::Review(b), [false, false, true])] {
            assert!(!scope.original(10));
            let selected = [scope.original(9), scope.review(a), scope.review(b)];
            assert_eq!(selected, expected);
            let mut bytes = 0;
            for take in selected {
                if take {
                    charge(&mut bytes, MAX_SNAPSHOT_BYTES).unwrap();
                }
            }
            assert_eq!(bytes, MAX_SNAPSHOT_BYTES);
            assert!(charge(&mut bytes, 1).is_err());
            assert_eq!(bytes, MAX_SNAPSHOT_BYTES);
        }
    }

    #[test]
    fn peer_traffic_and_joint_ready_never_recreate_preparation_packets() {
        let phases = [1, 2, 3, 4, 5, 6];
        for now in 0..=7 {
            assert!(Scope::Full.needs_preparation(true, now, phases));
            assert!(!Scope::Poll.needs_preparation(true, now, phases));
            assert!(!Scope::Original(1).needs_preparation(false, now, phases));
            assert!(!Scope::Review(Hash64::from_u64_word(2)).needs_preparation(false, now, phases));
            assert_eq!(Scope::Poll.needs_preparation(false, now, phases), (3..=6).contains(&now));
        }
    }

    #[test]
    fn expired_work_leaves_the_resident_poll_but_not_the_full_view() {
        for now in [9, 10, 20, 21] {
            assert!(Scope::Full.live(now, 10, 20, true));
            assert!(!Scope::Poll.live(now, 10, 20, true));
            assert_eq!(Scope::Poll.live(now, 10, 20, false), (10..=20).contains(&now));
        }
    }
}
