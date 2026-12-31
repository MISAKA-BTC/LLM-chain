//! Finite public Court service per winning Claim. The selected contract counts
//! disjoint admissions across all requesters until the original retention ends.
use super::{
    super::{panel_material::material_reply_max_bytes, winner_clock::Policy},
    opening_depth,
};
use crate::palw_qf1::{
    hex64_history::{MAX_PIECES, MAX_TILES, PARAM_FRAGMENT_BYTES},
    hex64_history_bounds::WitnessBounds,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize, serde::Serialize, serde::Deserialize)]
pub struct LocalEvidencePolicy {
    pub from_daa: u64,
    pub concurrent_cases: u32,
    pub openings_per_case: u32,
    pub parameter_pieces_per_case: u32,
    pub parallel_openings: u32,
}

crate::palw_native_resource_v1::native_struct!(LocalEvidencePolicy;from_daa,concurrent_cases,openings_per_case,parameter_pieces_per_case,parallel_openings);
crate::palw_native_resource_v1::wire::wire_struct!(LocalEvidencePolicy;u64,u32,u32,u32,u32);

impl LocalEvidencePolicy {
    pub fn valid(self) -> bool {
        self.from_daa != u64::MAX
            && self.concurrent_cases > 0
            && self.openings_per_case > 0
            && self.concurrent_cases.checked_mul(self.openings_per_case).is_some()
            && self.concurrent_cases.checked_mul(self.parameter_pieces_per_case).is_some()
            && (1..=MAX_PIECES as u32).contains(&self.parameter_pieces_per_case)
            && (1..=self.openings_per_case).contains(&self.parallel_openings)
            && self.parallel_openings as usize <= crate::palw_carriage::PALW_CARRIAGE_MAX_OPENINGS_PER_CALL
    }

    pub(crate) fn stock_bytes(self, clock: Policy, trees: [u64; 4]) -> Result<u64, &'static str> {
        if !self.valid() {
            return Err("invalid local Court evidence policy");
        }
        let mut depth = opening_depth(u64::from(clock.max_position_tiles))?;
        for count in trees {
            depth = depth.max(opening_depth(count)?);
        }
        let opens = u128::from(self.openings_per_case) * material_reply_max_bytes(depth) as u128;
        // Keep one reference, lifetime owner and blob charge per fragment even
        // if no authenticated inventory data are shared between cases.
        let piece_bytes =
            PARAM_FRAGMENT_BYTES as u128 + u128::from(super::super::qf1_terminal_carrier::SHARED_PARAMETER_OVERHEAD_BYTES);
        let pieces = u128::from(self.parameter_pieces_per_case) * piece_bytes;
        let stock = u64::try_from(u128::from(self.concurrent_cases) * (opens + pieces)).map_err(|_| "local Court stock overflows")?;
        if stock > clock.evidence_bytes {
            return Err("insufficient retained stock for local Court service");
        }
        Ok(stock)
    }
}

pub(super) fn discovery_openings(trees: [u64; 4], tile_depth: usize) -> u128 {
    // Scan the four outer trees once. Each readout chunk can open its
    // corresponding Trace tile and each decision can open two logit tiles.
    // The first differing position needs one root-to-leaf descent. A local
    // lane then opens at most MAX_TILES distinct operands plus its output.
    trees.into_iter().map(u128::from).sum::<u128>()
        + u128::from(trees[2])
        + 2 * u128::from(trees[1])
        + tile_depth as u128
        + 1
        + MAX_TILES as u128
        + 1
}

pub(super) fn check(
    clock: Policy,
    local: LocalEvidencePolicy,
    trees: [u64; 4],
    bounds: WitnessBounds,
    split: Option<super::SplitFilingPolicy>,
) -> Result<(), &'static str> {
    if !local.valid() {
        return Err("invalid local Court evidence policy");
    }
    let tile_depth = opening_depth(u64::from(clock.max_position_tiles))?;
    if discovery_openings(trees, tile_depth) > u128::from(local.openings_per_case)
        || bounds.max_parameter_pieces > u64::from(local.parameter_pieces_per_case)
    {
        return Err("a localized winner refutation exceeds the adopted case bounds");
    }
    local.stock_bytes(clock, trees)?;
    let cases = u128::from(local.concurrent_cases);
    let openings = cases * u128::from(local.openings_per_case);
    let pieces = cases * u128::from(local.parameter_pieces_per_case);
    let (split_parts, split_cases) = if let Some(split) = split {
        // Size comes from the registered relation. A global decoder maximum
        // cannot turn an untransportable relation into an admissible one.
        if !clock.valid() || !split.valid() || bounds.max_inline_bytes > u64::from(split.witness_bytes) {
            return Err("the complete localized witness exceeds dedicated filing capacity");
        }
        (
            u128::from(split.witness_bytes.div_ceil(split.chunk_bytes)) * u128::from(split.cases_per_claim),
            u128::from(split.cases_per_claim),
        )
    } else {
        (0, 0)
    };
    let delay = u128::from(clock.daa_per_service_unit);
    // A request can depend on its previous reply. Even if multiple openings
    // are allowed in flight, require serial request + reply for each coordinate.
    let fits = |turns: u128, window: u64| turns.checked_mul(delay).is_some_and(|n| n <= u128::from(window));
    if !fits(2 * openings, clock.data)
        || !fits(pieces + cases + split_parts, clock.filing)
        || !fits(cases + split_cases, clock.adjudication)
    {
        return Err("local Court transport exceeds the adopted service clocks");
    }
    let budget = u128::from(clock.reexecution) * u128::from(clock.replay_units_per_daa);
    // The observer caches the replay result and one descent's locally opened
    // tiles. Only the initial replay and the depth+1 distinct descent probes
    // can require a complete prefix replay. Other acquisition retries inspect
    // authenticated inputs and may repeat the bounded local Demand evaluation.
    let full = bounds.full_replay.checked_mul(cases * (tile_depth as u128 + 2));
    let eval = &crate::palw_qf1::hex64_history::LIMITS;
    // prepare/retained_filing each evaluate one lane. A coordinate or a split
    // parameter receipt can resume both passes plus a final control check.
    let local_units = (openings + pieces + cases) * 3 * (u128::from(eval.max_elements) + u128::from(eval.max_terms));
    if !full.and_then(|n| n.checked_add(local_units)).is_some_and(|n| n <= budget) {
        return Err("local Court replay exceeds the adopted service clock");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_accounts_for_registered_geometry_and_the_local_codec() {
        assert_eq!(discovery_openings([97, 2, 64, 99], 15), 859);
        assert_eq!(discovery_openings([98, 2, 64, 100], 16), 862);
    }

    #[test]
    fn stock_and_clocks_cover_every_admitted_case_without_parallel_discount() {
        let local = LocalEvidencePolicy {
            from_daa: 1,
            concurrent_cases: 2,
            openings_per_case: 859,
            parameter_pieces_per_case: 16,
            parallel_openings: 1,
        };
        let trees = [97, 2, 64, 99];
        let clock = Policy {
            from_daa: 1,
            notice: 1,
            hard: u64::MAX - 1,
            material: u64::MAX - 1,
            liability: u64::MAX - 1,
            data: 3436,
            reexecution: 1,
            filing: 34,
            adjudication: 2,
            inclusion: 1,
            daa_per_service_unit: 1,
            replay_units_per_daa: 2 * (17 + 688_914_432),
            network_stock_bytes: 20_000_000,
            evidence_bytes: 9_939_228,
            source_body_bytes: 1,
            max_position_tiles: 20_800,
        };
        let run = |clock, local, pieces| {
            check(clock, local, trees, WitnessBounds { full_replay: 1, max_parameter_pieces: pieces, max_inline_bytes: 1 }, None)
        };
        assert_eq!(local.stock_bytes(clock, trees), Ok(9_939_228));
        assert!(run(clock, local, 16).is_ok());
        assert!(run(clock, local, 17).is_err());
        assert!(run(Policy { evidence_bytes: clock.evidence_bytes - 1, ..clock }, local, 16).is_err());
        assert!(run(Policy { data: 3435, ..clock }, LocalEvidencePolicy { parallel_openings: 16, ..local }, 16).is_err());
        assert!(run(Policy { replay_units_per_daa: clock.replay_units_per_daa - 1, ..clock }, local, 16).is_err());
        assert!(run(Policy { filing: 33, ..clock }, local, 16).is_err());
        assert!(run(Policy { adjudication: 1, ..clock }, local, 16).is_err());
        assert!(!LocalEvidencePolicy { concurrent_cases: u32::MAX, ..local }.valid());
        let split = super::super::SplitFilingPolicy {
            from_daa: 1,
            cases_per_claim: 2,
            witness_bytes: 700,
            chunk_bytes: 256,
            min_fee_per_part: 1,
        };
        let split_check = |clock, bytes| {
            check(clock, local, trees, WitnessBounds { full_replay: 1, max_parameter_pieces: 1, max_inline_bytes: bytes }, Some(split))
        };
        // Six additional parts and two independently adjudicated cases.
        let staffed = Policy { filing: 40, adjudication: 4, ..clock };
        // Even an initial notice at the last inclusive notice DAA has the full
        // data, replay, ordinary and split filing, judgement and inclusion tail.
        let tail = staffed.data + staffed.reexecution + staffed.filing + staffed.adjudication + staffed.inclusion;
        let exact = Policy { hard: staffed.notice + tail, ..staffed };
        assert!(split_check(exact, 700).is_ok());
        assert!(split_check(Policy { hard: exact.hard - 1, ..exact }, 700).is_err());
        // Use attainable material/liability offsets for the actual signed horizon.
        let bounded = Policy { material: exact.hard, liability: exact.hard, ..exact };
        let signed_end = 10 + bounded.hard + 1;
        assert!(bounded.deadlines(10, u64::MAX, u64::MAX).is_none());
        let actual = bounded.deadlines(10, signed_end, signed_end).unwrap();
        assert_eq!(actual.hard_until - actual.notice_until, tail);
        let max = crate::palw_qf1::hex64_history::MAX_LOCAL_FILING_BYTES as u32;
        let max_split = super::super::SplitFilingPolicy { witness_bytes: max, ..split };
        let wide = Policy { filing: 34 + 2 * u64::from(max.div_ceil(split.chunk_bytes)), ..staffed };
        let max_check = |bytes| {
            check(
                wide,
                local,
                trees,
                WitnessBounds { full_replay: 1, max_parameter_pieces: 1, max_inline_bytes: bytes },
                Some(max_split),
            )
        };
        assert!(max_check(u64::from(max)).is_ok());
        assert!(max_check(u64::from(max) + 1).is_err());
        assert!(split_check(staffed, 700).is_ok());
        assert!(split_check(staffed, 701).is_err());
        assert!(split_check(Policy { filing: 39, ..staffed }, 700).is_err());
        assert!(split_check(Policy { adjudication: 3, ..staffed }, 700).is_err());
    }
}
