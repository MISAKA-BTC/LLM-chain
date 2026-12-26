//! Prospective selected-edge reservations for Original, G14 and Final.
//!
//! Bind the versioned bytes and both services before selection. Only the
//! authenticated CHO and its first accepting child supply timing inputs.
//! This module neither authenticates that pair nor books, signs or permits
//! anything. In particular, a slot cannot extend an original DAA deadline.

use super::super::selected_edges::Clock;
use super::{Error, Service, Slot, check_service_windows, plus};

const TAG: &[u8; 8] = b"TB1FPL01";
const WORDS: usize = 1 + 3 * (3 + 9);
pub const BYTES: usize = TAG.len() + WORDS * 8;

/// Inclusive limits on the relative *start* of a half-open slot.
/// Load is in the exact nine-axis order of book::Slot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Window {
    pub earliest: u64,
    pub latest: u64,
    pub width: u64,
    pub load: [u64; 9],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plan {
    /// A larger observed phase refuses the paid attempt, even if every
    /// start would already be at its earliest edge.
    pub max_phase: u64,
    /// Original, G14, Final. Never sort or infer the purpose from the load.
    pub windows: [Window; 3],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Timing {
    /// Shared absolute ordinal at the first accepting child (local edge 0).
    pub base: u64,
    /// Original service start from the predecessor terms.
    pub service_from: u64,
    pub cho_daa: u64,
    pub accepting_daa: u64,
}

impl Timing {
    /// Arithmetic on two observed DAA lags, independent of Blue and tip age.
    /// The V1 rule consumes this sum as a displacement budget. It is not an
    /// estimate of how many selected edges elapsed or will be available.
    pub fn phase(self) -> Result<u64, Error> {
        if self.accepting_daa < self.cho_daa {
            return Err(Error::Invalid);
        }
        let carrier = self.cho_daa.checked_sub(self.service_from).ok_or(Error::Invalid)?;
        let child = self.accepting_daa.checked_sub(self.service_from).ok_or(Error::Invalid)?;
        plus(carrier, child)
    }
}

impl Window {
    fn at(self, base: u64, phase: u64) -> Result<Slot, Error> {
        if self.earliest == 0 || self.width == 0 || self.load[0] != 1 {
            return Err(Error::Invalid);
        }
        let span = self.latest.checked_sub(self.earliest).ok_or(Error::Invalid)?;
        let start = plus(base, self.latest - phase.min(span))?;
        Ok(Slot { start, end: plus(start, self.width)?, load: self.load })
    }
}

impl Plan {
    fn slots(&self, base: u64, phase: u64) -> Result<[Slot; 3], Error> {
        let [o, g, f] = self.windows;
        let slots = [o.at(base, phase)?, g.at(base, phase)?, f.at(base, phase)?];
        if plus(slots[0].end, 1)? > slots[1].start || plus(slots[1].end, 1)? > slots[2].start {
            return Err(Error::NoObservationRoom);
        }
        Ok(slots)
    }

    /// Each start decreases at the same rate until its own floor. The
    /// difference of two starts is monotone (possibly constant) even for
    /// distinct floors. Both endpoints therefore cover every allowed phase.
    fn endpoints(&self) -> Result<[[Slot; 3]; 2], Error> {
        Ok([self.slots(0, 0)?, self.slots(0, self.max_phase)?])
    }

    /// The tag fixes the V1 formula and wire order. All numeric words are
    /// little-endian u64, first max_phase, then each start pair, width and
    /// nine loads. No branch observations are part of these rule bytes.
    pub fn encode(&self) -> Result<[u8; BYTES], Error> {
        self.endpoints()?;
        let mut bytes = [0; BYTES];
        bytes[..TAG.len()].copy_from_slice(TAG);
        let words = std::iter::once(self.max_phase).chain(
            self.windows.iter().flat_map(|w| [w.earliest, w.latest, w.width].into_iter().chain(w.load)),
        );
        for (dst, n) in bytes[TAG.len()..].chunks_exact_mut(8).zip(words) {
            dst.copy_from_slice(&n.to_le_bytes());
        }
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() != BYTES || !bytes.starts_with(TAG) {
            return Err(Error::Invalid);
        }
        let mut words = [0; WORDS];
        for (dst, src) in words.iter_mut().zip(bytes[TAG.len()..].chunks_exact(8)) {
            *dst = u64::from_le_bytes(src.try_into().map_err(|_| Error::Invalid)?);
        }
        let windows = std::array::from_fn(|i| {
            let k = 1 + 12 * i;
            Window {
                earliest: words[k],
                latest: words[k + 1],
                width: words[k + 2],
                load: std::array::from_fn(|j| words[k + 3 + j]),
            }
        });
        let plan = Self { max_phase: words[0], windows };
        plan.endpoints()?;
        Ok(plan)
    }

    /// Check the whole committed domain before funding. A bad endpoint
    /// cannot be hidden by a particularly convenient accepting header.
    pub fn validate(&self, exec: &Service, panel: &Service) -> Result<(), Error> {
        fn ready(service: &Service) -> Result<u64, Error> {
            let (cuts, insufficient) = Clock::layout(service.lane, service.rates).map_err(Error::Clock)?;
            if insufficient
                || cuts[4] >= service.first_freeze
                || service.first_freeze > service.lane.max_edges
                || service.demand[4][0] != 1
                || service.demand.iter().any(|row| *row == [0; 9] || row[0] > 1)
            {
                return Err(Error::Invalid);
            }
            Ok(cuts[4])
        }
        let (exec_ready, panel_ready) = (ready(exec)?, ready(panel)?);
        for slots in self.endpoints()? {
            check_service_windows(0, exec, panel, slots, exec_ready, panel_ready)?;
        }
        Ok(())
    }

    /// Necessary static check only. Live admission still deducts selected
    /// obligations, loans, retention and the payer's actual duty slots.
    pub fn check_capacity(
        &self, services: &[Service; 3], partition: [u64; 6], max_mass: u64, ceiling: [u64; 9],
    ) -> Result<(), Error> {
        let [exec, panel, role] = services;
        self.validate(exec, panel)?;
        let mut slots = Vec::with_capacity(15);
        for service in [role, exec, panel] {
            super::service_slots(0, service, &mut slots)?;
        }
        let mut dedicated = super::partition_book(partition, max_mass)?;
        dedicated.reserve([1; 64], &slots, &[]).map_err(Error::Booking)?;
        let mut shared = super::Book::new(ceiling).map_err(Error::Booking)?;
        shared.reserve([1; 64], &slots, &[]).map_err(Error::Booking)?;
        let [late, early] = self.endpoints()?;
        // Each window moves one edge per phase until it reaches its floor.
        // Test its union against fixed services, including interior collisions.
        // The three unions can overlap despite the actual slots being disjoint
        // at every phase. Never charge two different phases simultaneously.
        for (first, last) in early.into_iter().zip(late) {
            let envelope = Slot { end: last.end, ..first };
            shared.clone().reserve([2; 64], &[envelope], &[]).map_err(Error::Booking)?;
        }
        Ok(())
    }

    /// Produce the only candidate for Paid::follow_on. Recompute and compare
    /// all three slots on restoration. This deliberately has no occupancy,
    /// fee availability, retries, moving tip or signature as an input.
    pub fn derive(&self, at: Timing, exec: &Service, panel: &Service) -> Result<[Slot; 3], Error> {
        self.validate(exec, panel)?;
        let phase = at.phase()?;
        if phase > self.max_phase || at.accepting_daa >= exec.lane.release_daa {
            return Err(Error::NoObservationRoom);
        }
        self.slots(at.base, phase)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::Lane;

    fn rule() -> Plan {
        let window = |earliest, latest| Window { earliest, latest, width: 2, load: [1, 2, 3, 4, 5, 6, 7, 8, 9] };
        Plan { max_phase: 7, windows: [window(269, 272), window(285, 288), window(288, 291)] }
    }

    fn pair(start: u64) -> (Service, Service) {
        let service = |start_edges, first_freeze, max_edges, floor, release, end| Service {
            lane: Lane {
                start_edges,
                phase_edges: [49, 17, 17, 17],
                min_blue: [1; 6],
                freeze_from_daa: start + floor,
                release_daa: start + release,
                end_daa: start + end,
                max_edges,
            },
            rates: [1; 4],
            first_freeze,
            demand: [[1; 9]; 5],
        };
        (service(125, 259, 261, 131, 134, 141), service(22, 275, 277, 139, 142, 150))
    }

    fn origin(service_from: u64) -> Timing {
        Timing { base: 12_345, service_from, cho_daa: service_from, accepting_daa: service_from }
    }

    #[test]
    fn eight_receipt_phases_keep_both_observation_edges_and_spares() {
        let plan = rule();
        for s in [1405, 1721] {
            let (exec, panel) = pair(s);
            for (j, offset) in [0, 1, 2, 3, 3, 3, 3, 3].into_iter().enumerate() {
                let phase = j as u64;
                let at = Timing { cho_daa: s + phase / 2, accepting_daa: s + phase.div_ceil(2), ..origin(s) };
                assert_eq!(at.phase(), Ok(phase));
                let slots = plan.derive(at, &exec, &panel).unwrap();
                for ((slot, window), first) in slots.into_iter().zip(plan.windows).zip([272, 288, 291]) {
                    assert_eq!(slot.start, at.base + first - offset);
                    assert_eq!(slot.end, slot.start + 2);
                    assert_eq!(slot.load, window.load);
                }
                let [o, g, f] = slots;
                assert!(o.start >= at.base + 261 + 8 && o.end + 1 <= at.base + 275);
                assert!(g.start >= at.base + 277 + 8 && g.end + 1 <= f.start);
            }
        }
    }

    #[test]
    fn canonical_version_and_exact_length_bind_all_load_columns() {
        let plan = rule();
        let encoded = plan.encode().unwrap();
        let mut expected = b"TB1FPL01".to_vec();
        for word in [
            7_u64, 269, 272, 2, 1, 2, 3, 4, 5, 6, 7, 8, 9,
            285, 288, 2, 1, 2, 3, 4, 5, 6, 7, 8, 9,
            288, 291, 2, 1, 2, 3, 4, 5, 6, 7, 8, 9,
        ] {
            expected.extend_from_slice(&word.to_le_bytes());
        }
        assert_eq!(BYTES, 304);
        assert_eq!(encoded.as_slice(), expected.as_slice());
        assert_eq!(Plan::decode(&encoded), Ok(plan));
        for n in 0..BYTES {
            assert!(Plan::decode(&encoded[..n]).is_err());
        }
        expected.push(0);
        assert!(Plan::decode(&expected).is_err());
        let mut changed = encoded;
        changed[7] = b'2';
        assert!(Plan::decode(&changed).is_err());
        changed = encoded;
        changed[BYTES - 1] ^= 1;
        assert_ne!(Plan::decode(&changed).unwrap(), plan);
    }

    #[test]
    fn malformed_windows_fail_on_encode_and_decode() {
        let encoded = rule().encode().unwrap();
        for (word, value) in [(1, 0_u64), (2, 268), (3, 0), (4, 2), (25, 287), (26, u64::MAX)] {
            let mut bytes = encoded;
            let offset = TAG.len() + word * 8;
            bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
            assert!(Plan::decode(&bytes).is_err());
        }
        for fault in 0..6 {
            let mut p = rule();
            match fault {
                0 => p.windows[0].earliest = 0,
                1 => p.windows[0].latest = 268,
                2 => p.windows[0].width = 0,
                3 => p.windows[0].load[0] = 2,
                4 => p.windows[2].earliest = 287,
                _ => p.windows[2].latest = u64::MAX,
            }
            assert!(p.encode().is_err());
        }
    }

    #[test]
    fn a_good_observed_phase_does_not_hide_an_invalid_rule_endpoint() {
        let (exec, panel) = pair(500);
        let at = origin(500);
        let mut p = rule();
        // Invalid only when Original reaches the earliest possible position.
        p.windows[0].earliest -= 1;
        assert_eq!(p.derive(at, &exec, &panel), Err(Error::NoObservationRoom));
        let mut p = rule();
        p.windows[0].latest += 1;
        let late = Timing { cho_daa: 502, accepting_daa: 504, ..at };
        assert_eq!(p.derive(late, &exec, &panel), Err(Error::NoObservationRoom));
        let mut p = rule();
        p.windows[1].earliest -= 1;
        assert_eq!(p.validate(&exec, &panel), Err(Error::NoObservationRoom));
        let mut p = rule();
        p.windows[2].earliest -= 1;
        assert_eq!(p.derive(at, &exec, &panel), Err(Error::NoObservationRoom));
    }

    #[test]
    fn no_late_substitution_or_clock_wrap() {
        let (exec, panel) = pair(100);
        let at = origin(100);
        for bad in [
            Timing { cho_daa: 99, ..at },
            Timing { cho_daa: 101, ..at },
            Timing { cho_daa: 104, accepting_daa: 104, ..at },
            Timing { cho_daa: u64::MAX, accepting_daa: u64::MAX, ..at },
            Timing { base: u64::MAX - 292, ..at },
        ] {
            assert!(rule().derive(bad, &exec, &panel).is_err());
        }
        let mut plan = rule();
        plan.max_phase = u64::MAX;
        let expired = Timing { accepting_daa: exec.lane.release_daa, ..at };
        assert!(plan.derive(expired, &exec, &panel).is_err());
        let edge = Timing { base: u64::MAX - 293, ..at };
        assert_eq!(plan.derive(edge, &exec, &panel).unwrap()[2].end, u64::MAX);
    }

    #[test]
    fn unrelated_widths_flat_daa_and_independent_floors() {
        let (exec, panel) = pair(10);
        let mut plan = rule();
        plan.windows[0].width = 1;
        plan.windows[0].earliest = 271;
        plan.windows[2].width = 4;
        let flat = Timing { cho_daa: 11, accepting_daa: 11, ..origin(10) };
        let jumped = Timing { cho_daa: 10, accepting_daa: 12, ..flat };
        let slots = plan.derive(flat, &exec, &panel).unwrap();
        assert_eq!(plan.derive(jumped, &exec, &panel).unwrap(), slots);
        assert_eq!(slots.map(|s| s.start - flat.base), [271, 286, 289]);
        assert_eq!(slots.map(|s| s.end - s.start), [1, 2, 4]);
        let shifted = Timing { base: flat.base + 19, ..flat };
        let next = plan.derive(shifted, &exec, &panel).unwrap();
        assert_eq!(next.map(|s| s.start), slots.map(|s| s.start + 19));
    }

    #[test]
    fn service_and_ready_checks_still_apply() {
        let (exec, panel) = pair(1405);
        for fault in 0..6 {
            let (mut e, mut p) = (exec, panel);
            match fault {
                0 => e.rates[0] = 0,
                1 => e.lane.phase_edges[0] = 47,
                2 => p.demand[4][0] = 0,
                3 => e.first_freeze = 227,
                4 => e.lane.end_daa = p.lane.release_daa + 1,
                _ => p.lane.max_edges += 1,
            }
            assert!(rule().validate(&e, &p).is_err());
        }
    }
}
