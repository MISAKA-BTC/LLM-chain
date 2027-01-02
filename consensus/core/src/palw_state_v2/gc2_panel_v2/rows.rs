//! Exact P2 native row shapes and complete-pool restore checks. The count and
//! digest never authorize a signature; the checked state reader reopens all
//! original signed packets and the actual source-backed lots before selection.
use super::booking::{MemberBookingV2, PoolBookingV2};
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1, wire::wire_struct};
use std::io::Read;

pub(super) const POOL_BYTES: usize = 618;
const MEMBER_BYTES: usize = 296;
const SOURCE_BYTES: usize = 148;
const HELD_LOT_BYTES: usize = 223; // native held lot, liability_until=None
wire_struct!(PanelEnrollmentOriginV2; u16, Hash64, Hash64, PalwBlockContextV2, Hash64, u32, Hash64, Hash64, Hash64, u64, u64);
wire_struct!(PoolBookingV2; u16, Hash64, Hash64, u64, Hash64, Hash64, PalwBlockContextV2, u32, Hash64,
    u32, u64, u64, crate::palw_tb1::winner_capacity::ServiceVector, u64, u64, u64, Hash64, Hash64);
wire_struct!(MemberBookingV2; u16, Hash64, PalwBondKeyV2, Hash64, Hash64, u64, u64, u16, u64, u64);

pub(super) fn member_retained_bytes(terms: &PanelEnrollmentTermsV2) -> io::Result<u64> {
    let evidence = evidence::member_stock(terms.gate_c_positions)?;
    let positions = u64::from(terms.gate_c_positions).checked_add(1).ok_or_else(|| invalid("P2 positions overflow"))?;
    // Price retained packet separately at its exact size. Charge a full Source
    // row conservatively even when another existing duty shares that source.
    let fixed =
        1 + MEMBER.len() + 128 + MEMBER_BYTES + 1 + HELD.len() + 68 + 8 + 1 + G14_CLAIM.len() + 128 + 64 + 1 + 69 + SOURCE_BYTES;
    let per_position = (1 + 77 + HELD_LOT_BYTES + 1 + 134 + 76) as u64;
    positions
        .checked_mul(per_position)
        .and_then(|n| n.checked_add(fixed as u64))
        .and_then(|n| n.checked_add(evidence))
        .ok_or_else(|| invalid("P2 collateral metadata overflow"))
}
fn suffix(key: &[u8], prefix: &[u8], len: usize) -> bool {
    key.strip_prefix(prefix).is_some_and(|rest| rest.len() == len)
}
pub(in crate::palw_state_v2) fn scan<R: Read>(key: &[u8], frame: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    if let Some(result) = evidence::scan(key, frame) {
        return Some(result);
    }
    let result = if key.starts_with(ENROLLMENT) {
        if !suffix(key, ENROLLMENT, 128)
            || frame.remaining()
                > (PanelEnrollmentOriginV2::WIRE_BYTES + 4 + crate::palw_gc2::panel_v2::MAX_ENROLLMENT_BYTES_V2) as u64
        {
            return Some(Err(invalid("invalid P2 native enrollment extent")));
        }
        <(PanelEnrollmentOriginV2, Vec<u8>)>::scan_native_wire_v1(frame)
    } else if key.starts_with(DUE_AT) {
        if !suffix(key, DUE_AT, 64) {
            return Some(Err(invalid("invalid P2 due-time key")));
        }
        u64::scan_native_wire_v1(frame)
    } else if key.starts_with(DUE) {
        if !suffix(key, DUE, 72) || frame.remaining() != 0 {
            return Some(Err(invalid("invalid P2 due index")));
        }
        Ok(NativeWireShapeV1::default())
    } else if key.starts_with(COUNT) {
        if !suffix(key, COUNT, 64) {
            return Some(Err(invalid("invalid P2 count key")));
        }
        u32::scan_native_wire_v1(frame)
    } else if key.starts_with(POOL) {
        if !suffix(key, POOL, 64) {
            return Some(Err(invalid("invalid P2 pool key")));
        }
        PoolBookingV2::scan_native_wire_v1(frame)
    } else if key.starts_with(MEMBER) {
        if !suffix(key, MEMBER, 128) {
            return Some(Err(invalid("invalid P2 member key")));
        }
        MemberBookingV2::scan_native_wire_v1(frame)
    } else if key.starts_with(HELD) {
        if !suffix(key, HELD, 68) {
            return Some(Err(invalid("invalid P2 held balance key")));
        }
        u64::scan_native_wire_v1(frame)
    } else if key.starts_with(G14_CLAIM) {
        if !suffix(key, G14_CLAIM, 128) {
            return Some(Err(invalid("invalid P2 G14 transfer key")));
        }
        Hash64::scan_native_wire_v1(frame)
    } else {
        return None;
    };
    Some(result)
}

pub(in crate::palw_state_v2) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    evidence::validate_snapshot(route)?;
    let bmr = super::super::bmr1::panel_v2::restore_pointer_count(route)?
        .checked_sub(super::super::minimal_review::restored_pointer_count(route)?)
        .ok_or_else(|| invalid("minimal review lots exceed shared native pointer owner"))?;
    // The HELD balance belongs to actual tagged lots from either profile.
    // Minimal roles do not fabricate a legacy P2 enrollment population.
    for ((_, k), raw) in route.aux.range((TABLE, HELD.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(HELD)) {
        let tail = k.strip_prefix(HELD).filter(|s| s.len() == 68).ok_or_else(|| invalid("malformed shared Panel balance"))?;
        let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint {
            transaction_id: Hash64::from_bytes(tail[..64].try_into().unwrap()),
            index: u32::from_be_bytes(tail[64..].try_into().unwrap()),
        });
        super::super::bmr1::panel_v2::restore_balance(route, bond, borsh::from_slice(raw)?)?;
    }
    let any = [ENROLLMENT, COUNT, POOL, MEMBER, G14_CLAIM, DUE, DUE_AT].iter().any(|prefix| {
        route.aux.range((TABLE, prefix.to_vec())..).next().is_some_and(|((table, key), _)| *table == TABLE && key.starts_with(prefix))
    });
    if !any {
        return if bmr == 0 { Ok(()) } else { Err(invalid("P2 pointer without signed pool")) };
    }
    let profile = super::super::gc2_protocol_profile::read(route)?
        .filter(|row| row.manifest.version == 2)
        .ok_or_else(|| invalid("P2 rows require their own profile-2 checkpoint"))?;
    let full = profile.id()?;
    let maximum = profile.manifest.certification.max_population;
    let mut proven_pointers = 0u64;
    let rows = |prefix: &'static [u8]| {
        route.aux.range((TABLE, prefix.to_vec())..).take_while(move |((table, k), _)| *table == TABLE && k.starts_with(prefix))
    };
    for ((_, k), v) in rows(DUE) {
        let tail = k.strip_prefix(DUE).filter(|r| r.len() == 72).ok_or_else(|| invalid("P2 due index malformed"))?;
        let at = u64::from_be_bytes(tail[..8].try_into().unwrap());
        let scope = Hash64::from_bytes(tail[8..].try_into().unwrap());
        if !v.is_empty() || route.aux_row::<u64>(TABLE, &key(DUE_AT, scope)) != Some(at) {
            return Err(invalid("P2 due index has no matching schedule"));
        }
    }
    for ((_, k), v) in rows(DUE_AT) {
        let scope =
            Hash64::from_bytes(k.strip_prefix(DUE_AT).and_then(|r| r.try_into().ok()).ok_or_else(|| invalid("P2 due scope invalid"))?);
        let at = borsh::from_slice::<u64>(v)?;
        if !route.aux.contains_key(&(TABLE, release::due_key(scope, at))) || !route.aux.contains_key(&(TABLE, key(COUNT, scope))) {
            return Err(invalid("P2 schedule has no pending scope"));
        }
    }
    for ((_, k), v) in rows(G14_CLAIM) {
        let suffix = k.strip_prefix(G14_CLAIM).filter(|s| s.len() == 128).ok_or_else(|| invalid("P2 G14 transfer key malformed"))?;
        let scope = Hash64::from_bytes(suffix[..64].try_into().unwrap());
        let id = Hash64::from_bytes(suffix[64..].try_into().unwrap());
        let claim: Hash64 = borsh::from_slice(v)?;
        let source = super::super::gc2_original_receipt::read_source(route, claim)?
            .ok_or_else(|| invalid("P2 claim transfer lacks Original"))?;
        if super::scope(full, source.work.registration_id, source.work.exec_slot)? != scope
            || !route.aux.contains_key(&(TABLE, member_key(MEMBER, scope, id)))
        {
            return Err(invalid("P2 claim transfer has another booking"));
        }
    }
    for ((_, k), v) in rows(HELD) {
        let suffix = k.strip_prefix(HELD).filter(|s| s.len() == 68).ok_or_else(|| invalid("P2 aggregate balance key malformed"))?;
        let bond = PalwBondKeyV2(TransactionOutpoint::new(
            Hash64::from_bytes(suffix[..64].try_into().unwrap()),
            u32::from_be_bytes(suffix[64..].try_into().unwrap()),
        ));
        super::super::bmr1::panel_v2::restore_balance(route, bond, borsh::from_slice(v)?)?;
    }
    for ((_, key), raw) in
        route.aux.range((TABLE, COUNT.to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(COUNT))
    {
        let scope = Hash64::from_bytes(
            key.strip_prefix(COUNT)
                .filter(|s| s.len() == 64)
                .and_then(|s| s.try_into().ok())
                .ok_or_else(|| invalid("P2 count key malformed"))?,
        );
        let expected: u32 = borsh::from_slice(raw)?;
        let due =
            route.aux_row::<u64>(TABLE, &super::key(DUE_AT, scope)).ok_or_else(|| invalid("P2 scope lost its release schedule"))?;
        if expected == 0 || expected > maximum {
            return Err(invalid("P2 count outside adopted population bound"));
        }
        let (actual, _) = super::booking::visit_route(route, scope, maximum, |_, opening, _| {
            if opening.packet.terms.protocol_profile != full || due <= opening.packet.terms.retention_until_daa {
                return Err(invalid("P2 packet has another full profile"));
            }
            Ok(())
        })?;
        if actual != expected {
            return Err(invalid("P2 complete pending population is incomplete"));
        }
    }
    for ((_, key), raw) in
        route.aux.range((TABLE, ENROLLMENT.to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(ENROLLMENT))
    {
        let opening = PanelEnrollmentOpeningV2::decode(raw)?;
        let terms = &opening.packet.terms;
        let scope = super::scope(terms.protocol_profile, terms.registration_id, terms.exec_slot)?;
        if terms.protocol_profile != full
            || key != &member_key(ENROLLMENT, scope, terms.enrollment_id()?)
            || !route.aux.contains_key(&(TABLE, super::key(COUNT, scope)))
        {
            return Err(invalid("P2 enrollment lost its complete population count"));
        }
    }
    for ((_, key), raw) in
        route.aux.range((TABLE, POOL.to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(POOL))
    {
        let book: PoolBookingV2 = borsh::from_slice(raw)?;
        let scope = super::scope(book.protocol_profile, book.registration, book.exec_slot)?;
        let prefix = [b"I".as_slice(), book.close.block.as_byte_slice(), &book.exec_slot.to_be_bytes()].concat();
        let mut matches = route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix));
        let original = matches
            .next()
            .map(|((_, k), _)| {
                k.strip_prefix(prefix.as_slice())
                    .and_then(|s| s.try_into().ok())
                    .map(Hash64::from_bytes)
                    .ok_or_else(|| invalid("P2 intake key malformed"))
            })
            .transpose()?;
        if matches.next().is_some() {
            return Err(invalid("P2 slot has multiple Originals"));
        }
        if let Some(claim) = original {
            evidence::check_booked_union(route, claim, &book)?;
        }
        let mut replays = 0u32;
        let (count, root) = super::booking::visit_route(route, scope, maximum, |id, opening, _| {
            let member_raw =
                route.aux.get(&(TABLE, member_key(MEMBER, scope, id))).ok_or_else(|| invalid("P2 booked population member absent"))?;
            let member: MemberBookingV2 = borsh::from_slice(member_raw)?;
            let terms = &opening.packet.terms;
            proven_pointers = proven_pointers
                .checked_add(super::super::bmr1::panel_v2::restore_member(route, scope, terms, member, original)?)
                .ok_or_else(|| invalid("P2 pointer count overflow"))?;
            replays = replays.checked_add(terms.full_replay_units()?).ok_or_else(|| invalid("P2 replay count overflow"))?;
            if member.version != 2
                || member.panel != id
                || member.bond != terms.bond
                || member.model != terms.model
                || member.gate_c_positions != terms.gate_c_positions
                || member.g14_capital != terms.g14_liability
                || member.gate_c_capital != terms.gate_c_capital
                || member.g14_lot == 0
                || member.g14_lot.checked_add(1) != Some(member.gate_c_first_lot)
            {
                return Err(invalid("P2 booked member differs from its signed retained contract"));
            }
            Ok(())
        })?;
        let mut unhashed = book;
        unhashed.resources_and_cost = Hash64::default();
        if book.version != 2
            || book.protocol_profile != full
            || key != &super::key(POOL, scope)
            || count != book.member_count
            || root != book.openings_root
            || book.member_count == 0
            || book.first_hard > book.last_hard
            || book.last_hard > book.retention_until
            || book.material_bytes == 0
            || book.metadata_bytes == 0
            || book.full_replays != replays
            || digest(b"MISAKA/PALW/GC2/common-panel-resources-and-cost/v2", &unhashed)? != book.resources_and_cost
        {
            return Err(invalid("P2 pool changed original resources or complete population"));
        }
    }
    for ((_, key), _) in
        route.aux.range((TABLE, MEMBER.to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(MEMBER))
    {
        let parts = key.strip_prefix(MEMBER).filter(|s| s.len() == 128).ok_or_else(|| invalid("P2 member key malformed"))?;
        let scope = Hash64::from_bytes(parts[..64].try_into().unwrap());
        let id = Hash64::from_bytes(parts[64..].try_into().unwrap());
        if !route.aux.contains_key(&(TABLE, super::key(POOL, scope)))
            || !route.aux.contains_key(&(TABLE, member_key(ENROLLMENT, scope, id)))
        {
            return Err(invalid("orphan P2 member reservation"));
        }
    }
    if proven_pointers != bmr {
        return Err(invalid("P2 point ownership differs from its complete booked population"));
    }
    Ok(())
}
