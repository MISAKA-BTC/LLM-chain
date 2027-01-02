//! New paid Court bookings on the adopted blue-3710 isolated P2 only.
//! The base P2 identifier continues to own prior Originals, reservations and certificates.
use super::profile::Gc2Profile;
use crate::{Hash64, palw_tb1::winner_clock::Policy};
use sha3::{Digest, Sha3_512};
use std::sync::LazyLock;

pub const FROM_DAA: u64 = 1_972;
pub(super) const ORIGINAL_WINDOW_DAA: u64 = 64;
pub const REEXECUTION_DAA: u64 = 3_520;
pub const NETWORK_STOCK_BYTES: u64 = 640 * 1024 * 1024;
const OLD_REEXECUTION_DAA: u64 = 640;
const OLD_REPLAY_RATE: u64 = 27_467_753_185;
const OLD_STOCK_BYTES: u64 = 128 * 1024 * 1024;
const REPLAY_RATE: u64 = (OLD_REEXECUTION_DAA * OLD_REPLAY_RATE).div_ceil(REEXECUTION_DAA);
const GENESIS: [u8; 64] = [
    0x5b, 0xa9, 0x0a, 0x40, 0x8b, 0x1b, 0xfe, 0xcc, 0xe8, 0x6e, 0xe9, 0x07, 0x59, 0xf6, 0x73, 0x39, 0x7d, 0x2f, 0x5d, 0xda, 0xff,
    0xe4, 0x1e, 0x99, 0xd3, 0x8e, 0x42, 0x9e, 0x7a, 0x9f, 0x4d, 0x0a, 0xec, 0xb5, 0x2d, 0x7b, 0x22, 0xb1, 0x7e, 0xe9, 0x54, 0x14,
    0xbc, 0xb5, 0x5c, 0xe4, 0x11, 0xc6, 0x12, 0x7a, 0x27, 0x21, 0xcc, 0xa5, 0x0c, 0xba, 0x95, 0xaa, 0x1e, 0x8a, 0x69, 0x49, 0xd4,
    0x69,
];
const BASE_P2: [u8; 64] = [
    0x1b, 0x43, 0x12, 0x79, 0xb7, 0x2b, 0x71, 0x50, 0x80, 0x5f, 0x84, 0x4f, 0x5a, 0x6e, 0x58, 0x8d, 0x01, 0x07, 0x57, 0xe1, 0x8e,
    0x3c, 0x46, 0x4c, 0xb7, 0x58, 0x51, 0xa5, 0x86, 0x2d, 0x94, 0xa5, 0x63, 0xd2, 0xea, 0x36, 0xb5, 0xde, 0x86, 0x6e, 0xa3, 0x1e,
    0x19, 0x99, 0x03, 0x8c, 0x64, 0x0c, 0xee, 0x7e, 0xba, 0x14, 0xa7, 0x26, 0xec, 0x1b, 0xe1, 0xb0, 0xa1, 0xc0, 0x53, 0x07, 0x0f,
    0x51,
];

pub(super) fn matches(genesis: Hash64, profile: Hash64, daa: u64) -> bool {
    daa >= FROM_DAA && genesis.as_bytes() == GENESIS && profile.as_bytes() == BASE_P2
}

pub fn active(profile: Gc2Profile, daa: u64) -> bool {
    profile.public_activation().is_some_and(|activation| daa >= activation.manifest.activation_daa)
        || (cfg!(feature = "private-integration-config") && matches(profile.manifest().genesis, profile.id(), daa))
}

/// This separate schedule commitment changes at the boundary even on empty blocks.
/// It is never substituted for an Original's signed base P2 profile or SecurityParent.
pub(crate) fn id() -> Hash64 {
    static ID: LazyLock<Hash64> = LazyLock::new(|| {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/isolated/GC2/prospective-Court-schedule/v1")
                .chain_update(GENESIS)
                .chain_update(BASE_P2)
                .chain_update(FROM_DAA.to_le_bytes())
                .chain_update(REEXECUTION_DAA.to_le_bytes())
                .chain_update(REPLAY_RATE.to_le_bytes())
                .chain_update(NETWORK_STOCK_BYTES.to_le_bytes())
                .chain_update(ORIGINAL_WINDOW_DAA.to_le_bytes())
                .finalize()
                .into(),
        )
    });
    *ID
}

pub(crate) fn id_for_profile(profile: Gc2Profile) -> Hash64 {
    profile.public_activation_id().map_or_else(id, |activation_id| {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/testnet-12/GC2/prospective-Court-schedule/v1")
                .chain_update(activation_id.as_byte_slice())
                .finalize()
                .into(),
        )
    })
}

/// The public installer validates every changed clock against its exact
/// predecessor. Runtime uses that explicit, committed policy without choosing
/// a capacity or activation height.
pub(crate) fn revised_for_profile(profile: Gc2Profile, base: Policy) -> Result<Policy, &'static str> {
    match profile.public_activation() {
        Some(activation) => Ok(activation.rules.court),
        None => revised(base),
    }
}

/// The opening, rather than the eventual close, selects a separately adopted
/// capacity contract. Old signed registrations retain the original clock.
pub(crate) fn revised_for_profile_at(profile: Gc2Profile, base: Policy, opening_daa: u64) -> Result<Policy, &'static str> {
    if let Some(capacity) = profile.capacity_at(opening_daa) {
        return Ok(capacity.rules.court);
    }
    revised_for_profile(profile, base)
}

/// Read the adopted clock for a fresh P2 opening. This is only a quote input;
/// the ordinary registration path still checks both exact signed horizons.
pub fn opening_policy(params: &crate::config::params::Params, opening_daa: u64) -> Result<Policy, &'static str> {
    let base = params.palw_winner_court_clock.ok_or("missing winner Court policy")?;
    if !base.valid() || opening_daa < base.from_daa {
        return Err("winner Court policy is inactive or invalid");
    }
    if params.isolated_court_schedule_active_at(opening_daa) {
        let profile = params.isolated_gc2_profile_at(opening_daa).ok_or("missing active GC2 Court profile")?;
        revised_for_profile_at(profile, base, opening_daa)
    } else {
        Ok(base)
    }
}

pub(crate) fn check_profile_horizons(
    profile: Gc2Profile,
    base: Policy,
    updated: Policy,
    open: u64,
    end: u64,
    funded: u64,
) -> Result<(), &'static str> {
    // A new capacity contract funds its own complete horizon. The historical
    // R11 contract continues to use the exact original funded horizon.
    // Public V2 carries the validated prospective clock. Unstaged V2
    // requires identical material/liability, so its horizons remain unchanged.
    let public_v2 = profile.public_activation().is_some_and(|a| a.adoption_v2.is_some() && open >= a.manifest.activation_daa);
    let original = if public_v2 || profile.capacity_at(open).is_some() { updated } else { base };
    check_horizons(original, updated, open, end, funded)
}

pub(crate) fn revised(base: Policy) -> Result<Policy, &'static str> {
    if (base.reexecution, base.replay_units_per_daa, base.network_stock_bytes)
        != (OLD_REEXECUTION_DAA, OLD_REPLAY_RATE, OLD_STOCK_BYTES)
    {
        return Err("isolated Court schedule differs from pinned predecessor terms");
    }
    let delay = REEXECUTION_DAA - OLD_REEXECUTION_DAA;
    let hard = base.hard.checked_add(delay).ok_or("isolated Court deadline overflow")?;
    let policy = Policy {
        from_daa: FROM_DAA,
        reexecution: REEXECUTION_DAA,
        replay_units_per_daa: REPLAY_RATE,
        network_stock_bytes: NETWORK_STOCK_BYTES,
        hard,
        ..base
    };
    policy.valid().then_some(policy).ok_or("invalid prospective isolated Court schedule")
}

/// Preserve the funded registration interval of the pinned predecessor. An
/// Original at any offset from 0 through 64 gets exactly the original material
/// and liability horizons. The offer also retains its complete +64 opportunity.
pub(crate) fn check_horizons(base: Policy, updated: Policy, open: u64, end: u64, funded: u64) -> Result<(), &'static str> {
    let mismatch = "isolated Court opening changes original opportunity or funded liability horizon";
    let latest = open.checked_add(ORIGINAL_WINDOW_DAA).ok_or(mismatch)?;
    let min_end = latest.checked_add(updated.hard).and_then(|n| n.checked_add(1)).ok_or(mismatch)?;
    let max_end = open.checked_add(base.material.min(base.liability)).ok_or(mismatch)?;
    let original_funding = latest.checked_add(base.material.max(base.liability)).ok_or(mismatch)?;
    if !(min_end..=max_end).contains(&end) || funded != original_funding {
        return Err(mismatch);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_court_schedule_preserves_replay_budget_and_original_clocks() {
        let base = Policy {
            from_daa: 40,
            notice: 320,
            hard: 165898,
            material: 168900,
            liability: 168900,
            data: 140926,
            reexecution: 640,
            filing: 23502,
            adjudication: 214,
            inclusion: 40,
            daa_per_service_unit: 41,
            replay_units_per_daa: OLD_REPLAY_RATE,
            network_stock_bytes: OLD_STOCK_BYTES,
            evidence_bytes: 9939228,
            source_body_bytes: 500000,
            max_position_tiles: 20800,
        };
        let updated = revised(base).unwrap();
        assert_eq!((updated.reexecution, updated.replay_units_per_daa, updated.network_stock_bytes), (3520, 4994136943, 671088640));
        assert_eq!((updated.hard, updated.material, updated.liability), (168778, 168900, 168900));
        assert!(updated.reexecution * updated.replay_units_per_daa >= base.reexecution * base.replay_units_per_daa);
        assert_eq!(updated.material, base.material);
        assert_eq!(updated.liability, base.liability);
        assert_eq!(updated.unallocated_service_daa(), base.unallocated_service_daa());
        let open = 1972;
        let end = open + updated.hard + ORIGINAL_WINDOW_DAA + 1;
        let funded = open + base.liability + ORIGINAL_WINDOW_DAA;
        let old_end = open + base.hard + ORIGINAL_WINDOW_DAA + 1;
        for accepted in open..=open + ORIGINAL_WINDOW_DAA {
            let old = base.deadlines(accepted, old_end, funded).unwrap();
            for end in [end, open + base.material] {
                assert!(check_horizons(base, updated, open, end, funded).is_ok());
                let new = updated.deadlines(accepted, end, funded).unwrap();
                assert_eq!(
                    (old.material_until, old.liability_until, old.notice_until),
                    (new.material_until, new.liability_until, new.notice_until)
                );
            }
        }
        assert!(base.deadlines(open + 65, old_end, funded).is_none());
        assert!(updated.deadlines(open + 65, end, funded).is_none());
        for (end, funded) in [(end - 1, funded), (open + base.material + 1, funded), (end, funded - 1), (end, funded + 1)] {
            assert!(check_horizons(base, updated, open, end, funded).is_err());
        }
        assert_eq!(base.reexecution, 640);
        assert!(revised(Policy { hard: u64::MAX, ..base }).is_err());
        assert!(revised(Policy { network_stock_bytes: 1, ..base }).is_err());
        let (genesis, p2) = (Hash64::from_bytes(GENESIS), Hash64::from_bytes(BASE_P2));
        assert!(!matches(genesis, p2, FROM_DAA - 1));
        assert!(matches(genesis, p2, FROM_DAA));
        assert!(!matches(Hash64::default(), p2, FROM_DAA));
        assert!(!matches(genesis, Hash64::default(), FROM_DAA));
    }

    #[test]
    fn capacity_opening_keeps_old_policy_and_funds_every_new_offset() {
        let (profile, capacity) = super::super::capacity_v1::fixture();
        let profile = profile.with_capacity(capacity).unwrap();
        let base = Policy {
            from_daa: 40,
            notice: 320,
            hard: 165898,
            material: 168900,
            liability: 168900,
            data: 140926,
            reexecution: 640,
            filing: 23502,
            adjudication: 214,
            inclusion: 40,
            daa_per_service_unit: 41,
            replay_units_per_daa: OLD_REPLAY_RATE,
            network_stock_bytes: OLD_STOCK_BYTES,
            evidence_bytes: 9939228,
            source_body_bytes: 500000,
            max_position_tiles: 20800,
        };
        let before = revised_for_profile_at(profile, base, capacity.activation_daa - 1).unwrap();
        assert_eq!(before, revised(base).unwrap());
        let clock = revised_for_profile_at(profile, base, capacity.activation_daa).unwrap();
        assert_eq!(clock, capacity.rules.court);
        let open = capacity.activation_daa;
        let first = open + ORIGINAL_WINDOW_DAA + clock.hard + 1;
        let last = open + clock.material.min(clock.liability);
        let funded = open + ORIGINAL_WINDOW_DAA + clock.material.max(clock.liability);
        for end in first..=last {
            check_profile_horizons(profile, base, clock, open, end, funded).unwrap();
            for accepted in open..=open + ORIGINAL_WINDOW_DAA {
                let terms = clock.deadlines(accepted, end, funded).unwrap();
                assert_eq!(terms.material_until, accepted + clock.material);
                assert_eq!(terms.liability_until, accepted + clock.liability);
            }
        }
        assert!(check_profile_horizons(profile, base, clock, open, first - 1, funded).is_err());
        assert!(check_profile_horizons(profile, base, clock, open, last + 1, funded).is_err());
        assert!(check_profile_horizons(profile, base, clock, open, first, funded - 1).is_err());
        assert!(check_profile_horizons(profile, base, clock, open, first, funded + 1).is_err());
        assert!(clock.deadlines(open + ORIGINAL_WINDOW_DAA + 1, first, funded).is_none());
        assert!(
            check_profile_horizons(profile, base, clock, open, first, open + ORIGINAL_WINDOW_DAA + base.material.max(base.liability))
                .is_err()
        );
    }

    #[test]
    fn observed_2781_quote_keeps_all_58_expiries_and_exact_original_funding() {
        let base = Policy {
            from_daa: 40,
            notice: 320,
            hard: 165898,
            material: 168900,
            liability: 168900,
            data: 140926,
            reexecution: 640,
            filing: 23502,
            adjudication: 214,
            inclusion: 40,
            daa_per_service_unit: 41,
            replay_units_per_daa: OLD_REPLAY_RATE,
            network_stock_bytes: OLD_STOCK_BYTES,
            evidence_bytes: 9939228,
            source_body_bytes: 500000,
            max_position_tiles: 20800,
        };
        let updated = revised(base).unwrap();
        let open = 2781;
        let first = open + ORIGINAL_WINDOW_DAA + updated.hard + 1;
        let last = open + base.material.min(base.liability);
        let funded = open + ORIGINAL_WINDOW_DAA + base.material.max(base.liability);
        assert_eq!((first, last, funded), (171624, 171681, 171745));
        assert_eq!(last - first + 1, 58);
        for end in first..=last {
            assert!(check_horizons(base, updated, open, end, funded).is_ok());
            assert!(check_horizons(base, updated, open, end, funded - 1).is_err());
            assert!(check_horizons(base, updated, open, end, funded + 1).is_err());
        }
        assert!(check_horizons(base, updated, open, first - 1, funded).is_err());
        assert!(check_horizons(base, updated, open, last + 1, funded).is_err());
    }
}
