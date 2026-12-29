//! Borrowed shapes of existing lifecycle carriers. Never decode an untrusted
//! Borsh collection or infer a signature type from its total byte length.
//! Admission still applies the original fences, roster and exact signer rules.
use super::{Scheme, TX_MAX, Usage, invalid};
use crate::{
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN as KEY, MLDSA87_SIGNATURE_LEN as SIG},
    palw_lifecycle_objects_v2::PALW_LIFECYCLE_TX_VERSION_V2,
    palw_tb1::{panel_reply_carrier as panel, ready_carrier as ready, release_batch_carrier as release},
};
use std::io;

pub(super) mod fast_cycle;
mod assignment;
mod bond;
pub(super) mod chunks;
mod common;
mod court;
mod dealer;
pub(super) mod free_prompt;
mod improvement;
mod mad2;
mod material;
mod panel_objects;
mod reporting;
mod model;
mod registration;
mod role;
pub(super) mod qf1;

fn take<'a>(input: &mut &'a [u8], length: usize) -> io::Result<&'a [u8]> {
    let (bytes, tail) = input.split_at_checked(length).ok_or_else(invalid)?;
    *input = tail;
    Ok(bytes)
}

fn count(input: &mut &[u8], decode: fn([u8; 4]) -> u32) -> io::Result<usize> {
    let field = take(input, 4)?.try_into().map_err(|_| invalid())?;
    usize::try_from(decode(field)).map_err(|_| invalid())
}

fn collection(input: &mut &[u8], stride: usize) -> io::Result<usize> {
    let n = count(input, u32::from_le_bytes)?;
    take(input, n.checked_mul(stride).ok_or_else(invalid)?)?;
    Ok(n)
}

fn seats(n: usize) -> io::Result<Usage> {
    let price = Scheme::MlDsa87.cost().times(u64::try_from(n).map_err(|_| invalid())?)?;
    if n == 0 || !price.fits(TX_MAX) {
        return Err(invalid());
    }
    Ok(price)
}

/// Both PMR formats name an archived protected original. Return only
/// the routing key and one preparation's signature cost. The selected
/// parent, never this transport, supplies the actual accepted origin.
pub fn manifest_request_shape(payload: &[u8]) -> io::Result<(crate::Hash64, Usage)> {
    let (scope, _, _) = crate::palw_positive_contract_v2::tfp1_original::manifest_carrier::decode_manifest_transport_v2(payload)
        .map_err(|_| invalid())?
        .ok_or_else(invalid)?;
    Ok((scope.claim, seats(1 + free_prompt::PROTECTED_ORIGINAL_CHECKS)?))
}

pub(super) fn price(payload: &[u8]) -> io::Result<Usage> {
    use crate::palw_tb1::exec_close_carrier::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier};
    use crate::palw_fast_final600::offer;
    // Reserve these namespaces before dispatching any generic decoder.
    // PRE01 cannot fit even with an empty VSS complaint history (see
    // activation::bootstrap_capacity). JRD01 and its supporting packets
    // need the unpriced dedicated suite. QC01 only reserves the primary
    // marker in candidate_carriage; mad2_quorum::verify reads QC02.
    if matches!(
        payload.first_chunk::<8>(),
        Some(b"TB1PRE01" | b"TB1RDY02" | b"TB1VSP02"
            | crate::palw_tb1::vss_public::successor_ready::JOINT_READY_TAG
            | crate::palw_tb1::mad2_quorum::LEGACY_TAG)
    ) {
        return Err(invalid());
    }
    if offer::is_payload(payload) {
        // Input owner, reward funder and Original fee payer, even if keys coincide.
        // The transaction input scripts are charged separately by native_static.
        let (body, _, _) = offer::authorization_frame(payload)?;
        return seats(body.signature_domains()?.len());
    }
    if let Some(cost) = dealer::price(payload)? {
        return Ok(cost);
    }
    if payload.starts_with(b"PMR") {
        // Both full and registered-key requests use a real ML-DSA-87
        // key. The same carrier pays for reconstructing its protected
        // original at the archived point (executor, payer, companion
        // at restore_tfp1_pairing and at material preparation).
        return manifest_request_shape(payload).map(|(_, cost)| cost);
    }
    if let Some(cost) = role::price(payload)? {
        return Ok(cost);
    }
    if let Some(cost) = common::price(payload)? {
        return Ok(cost);
    }
    if let Some(cost) = fast_cycle::price(payload)? {
        return Ok(cost);
    }
    if payload.starts_with(EXEC_CLOSE_CARRIER_TAG) {
        let n = ExecCloseCarrier::authorization_count(payload, TX_MAX.checks as usize).map_err(|_| invalid())?;
        return Scheme::MlDsa87.cost().times(n as u64);
    }
    use crate::palw_gc2::panel_v2::{ENROLLMENT_CHECKS_V2, ENROLLMENT_TAG_V2, PanelEnrollmentV2};
    if payload.starts_with(ENROLLMENT_TAG_V2) {
        // The three fixed fields are ML-DSA-87. Structural inspection
        // grants no authority and does not recheck the nested Court roster.
        PanelEnrollmentV2::decode(payload)?;
        return Scheme::MlDsa87.cost().times(ENROLLMENT_CHECKS_V2);
    }
    if let Some(bytes) = payload.strip_prefix(panel::TAG) {
        let n = bytes.len() / (panel::PANEL_REPLY_KEY_BYTES + panel::PANEL_REPLY_SIGNATURE_BYTES);
        panel::decode_panel_replies(payload, n).map_err(|_| invalid())?;
        return seats(n);
    }
    if ready::decode_ready(payload, 0).is_some() {
        return seats(1);
    }
    if let Some(body) = payload.strip_prefix(ready::COMMON_READY_TAG) {
        let mut fields = body;
        if payload.len() != ready::COMMON_READY_PACKET_BYTES || count(&mut fields, u32::from_be_bytes)? != 64 {
            return Err(invalid());
        }
        take(&mut fields, 64)?;
        if count(&mut fields, u32::from_be_bytes)? >= 4 || count(&mut fields, u32::from_be_bytes)? >= 4 {
            return Err(invalid());
        }
        return seats(1);
    }
    if let Some(bytes) = payload.strip_prefix(release::COMMON_BATCH_TAG) {
        return releases(bytes, true);
    }
    if let Some(bytes) = payload.strip_prefix(b"TB1REL01") {
        return releases(bytes, false);
    }
    // Successor-only ML-DSA-65 has no AUTH_LIMITS_V1 price. Do not
    // interpret its widths as either of the ML-DSA-87 contracts above.
    let Some(mut bytes) = payload.strip_prefix(&PALW_LIFECYCLE_TX_VERSION_V2.to_le_bytes()) else {
        let (tag, body) = payload.split_first_chunk::<8>().ok_or_else(invalid)?;
        return mad2::price(tag, body);
    };
    let tag = take(&mut bytes, 1)?[0];
    // The reserved positive-court carrier is a separate finite codec,
    // deliberately outside the PalwConsensusObjectV2 tag registries.
    if tag == misaka_palw_positive_contract::native::LIFECYCLE_OBJECT_TAG {
        return assignment::outer(bytes);
    }
    let pricer = direct_pricer(tag).ok_or_else(invalid)?;
    pricer(tag, bytes)
}

// Keep classification and dispatch together. Tests compare this table
// with both wire registries, including the six non-carriable variants.
type Pricer = fn(u8, &[u8]) -> io::Result<Usage>;
fn direct_pricer(tag: u8) -> Option<Pricer> {
    let pricer: Pricer = match tag {
        // Direct freezes lack transition evidence, bindings are derived,
        // commitments use 0x4a, and 84/85 have uninhabited payload types.
        4 | 5 | 12 | 84 | 85 | 87 => return None,
        15 => |_, bytes| {
            chunks::part(bytes)?;
            Ok(Usage::default())
        },
        6 | 11 | 18 | 41 | 49 | 52 | 55 | 56 | 59 | 60 | 92 | 95 | 100..=103 | 120 => panel_objects::price,
        7..=10 | 17 | 19..=23 | 38 | 42..=45 | 57 | 62 | 64..=67 | 69 | 83 | 88..=91 | 154..=163 | 165..=168 | 178
        | 201..=204 | 230..=233 | 243..=245 | 250 | 255 => court::price,
        46 | 47 | 50 | 93 => bond::price,
        70..=82 | 86 => improvement::price,
        110 => |_, bytes| chunks::route(bytes),
        113 => |_, bytes| chunks::bonded::price(bytes),
        3 | 13 | 14 | 39 | 40 | 48 | 61 | 63 | 68 | 94 | 108 => registration::price,
        104..=107 | 109 | 111 | 169..=171 | 175 => registration::model_service,
        16 | 130 | 131 | 150..=153 | 164 | 240..=242 | 246..=249 => material::price,
        0..=2 | 24..=37 | 51 | 53 | 54 | 58 | 140 => simple_price,
        _ => return None,
    };
    Some(pricer)
}

fn simple_price(tag: u8, mut bytes: &[u8]) -> io::Result<Usage> {
    const BOND: usize = 64 + 4;
    let checks = match tag {
        // BondRegistered: bond and (past the possession fence) operator.
        // The operator key used to be an opaque nonempty identifier.
        0 => {
            take(&mut bytes, BOND)?;
            let owner = collection(&mut bytes, 1)?;
            let operator = collection(&mut bytes, 1)?;
            take(&mut bytes, 8 + 64)?;
            collection(&mut bytes, 64)?;
            match collection(&mut bytes, 1)? {
                SIG if owner == KEY && operator != 0 => 1,
                n if n == 2 * SIG && owner == KEY && operator == KEY => 2,
                _ => return Err(invalid()),
            }
        }
        // Capability declaration, retirement and capital assignment.
        // Each reads the full signing key from the selected bond table.
        1 | 2 | 140 => {
            take(&mut bytes, BOND)?;
            if tag == 1 {
                collection(&mut bytes, 64)?;
            } else if tag == 140 {
                collection(&mut bytes, 64 + 8)?;
                take(&mut bytes, 8)?;
            }
            if collection(&mut bytes, 1)? != SIG {
                return Err(invalid());
            }
            1
        }
        51 => reporting::checks(&mut bytes)?,
        // ReporterCommitted uses the selected bond key. ReporterRevealed
        // carries a fixed salt instead. Both still pay for native inputs.
        53 => {
            take(&mut bytes, 64 + BOND)?;
            if collection(&mut bytes, 1)? != SIG {
                return Err(invalid());
            }
            1
        }
        54 => {
            take(&mut bytes, 64 + BOND + 32)?;
            0
        }
        26..=37 | 58 => model::checks(tag, &mut bytes)?,
        24 => {
            // ModelBuy has only its native input authorizations.
            take(&mut bytes, 64 * 2 + 8 * 2 + 4)?;
            0
        }
        25 => {
            // ModelSell also needs the holder's authorization.
            take(&mut bytes, 64 * 2 + 8 * 4)?;
            Scheme::MlDsa87.static_cost(collection(&mut bytes, 1)?, collection(&mut bytes, 1)?)?;
            1
        }
        _ => return Err(invalid()),
    };
    if !bytes.is_empty() {
        return Err(invalid());
    }
    Scheme::MlDsa87.cost().times(checks)
}

fn releases(mut bytes: &[u8], common: bool) -> io::Result<Usage> {
    let n = count(&mut bytes, u32::from_be_bytes)?;
    let cost = seats(n)?;
    for _ in 0..n {
        let len = count(&mut bytes, u32::from_be_bytes)?;
        let mut message = take(&mut bytes, len)?;
        let round = count(&mut message, u32::from_be_bytes)?;
        if round == 0 || (common && round != 64) {
            return Err(invalid());
        }
        take(&mut message, round)?;
        take(&mut message, 64 * 2)?;
        let holder = count(&mut message, u32::from_be_bytes)?;
        if common && holder >= 4 {
            return Err(invalid());
        }
        let shares = count(&mut message, u32::from_be_bytes)?;
        if (common && !(3..=4).contains(&shares)) || shares.checked_mul(4 + 66) != Some(message.len()) {
            return Err(invalid());
        }
        if common {
            let mut previous = None;
            for _ in 0..shares {
                let slot = count(&mut message, u32::from_be_bytes)?;
                if slot >= 4 || previous.is_some_and(|p| slot <= p) {
                    return Err(invalid());
                }
                previous = Some(slot);
                take(&mut message, 66)?;
            }
        }
        // Shares are fields under one signed message, not extra signers.
        take(&mut bytes, SIG)?;
    }
    if !bytes.is_empty() {
        return Err(invalid());
    }
    Ok(cost)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Hash64,
        palw_lifecycle_objects_v2::PalwLifecycleTxPayloadV2,
        palw_state_v2::{PalwBondKeyV2, PalwConsensusObjectV2 as Object},
        palw_tb1::mad2_admission as admission,
        tx::TransactionOutpoint,
    };

    fn lifecycle(object: Object) -> Vec<u8> {
        borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap()
    }

    #[test]
    fn direct_pricers_match_both_wire_registries_and_exclude_non_carriable_tags() {
        use crate::palw_lifecycle_objects_v2::{PALW_LIFECYCLE_INT12_KINDS_V1, PALW_LIFECYCLE_NEW_KINDS_V1};
        let mut known = [None; 256];
        for (tag, name) in PALW_LIFECYCLE_INT12_KINDS_V1
            .into_iter()
            .chain(PALW_LIFECYCLE_NEW_KINDS_V1.iter().map(|&(tag, name, _)| (tag, name)))
        {
            assert!(known[usize::from(tag)].replace(name).is_none(), "duplicate tag {tag}");
        }
        let positive = misaka_palw_positive_contract::native::LIFECYCLE_OBJECT_TAG;
        assert!(known[usize::from(positive)].is_none());
        let mut priced = 0;
        for tag in 0..=u8::MAX {
            let name = known[usize::from(tag)];
            let direct = name.is_some() && !matches!(tag, 4 | 5 | 12 | 84 | 85 | 87);
            assert_eq!(direct_pricer(tag).is_some(), direct, "{tag}: {name:?}");
            if direct {
                priced += 1;
            } else if tag != positive {
                let mut payload = PALW_LIFECYCLE_TX_VERSION_V2.to_le_bytes().to_vec();
                payload.push(tag);
                payload.extend([0; 512]);
                assert!(price(&payload).is_err(), "{tag}: {name:?}");
            }
        }
        assert_eq!(priced, 151);
        assert_eq!(known.iter().flatten().count(), 157);
    }

    #[test]
    fn bond_owner_operator_and_referenced_capital_key_have_distinct_costs() {
        let id = Hash64::from_u64_word(7);
        let bond = PalwBondKeyV2(TransactionOutpoint::new(id, 0));
        let register = |n| {
            lifecycle(Object::BondRegistered {
                bond: bond.clone(),
                pubkey: vec![0; KEY],
                operator_pubkey: vec![0; KEY],
                collateral: 1,
                payout_payload: id,
                capable_classes: [id].into_iter().collect(),
                signature: vec![0; n],
            })
        };
        let unit = Scheme::MlDsa87.cost();
        assert_eq!(price(&register(SIG)).unwrap(), unit);
        assert_eq!(price(&register(SIG * 2)).unwrap(), unit.times(2).unwrap());
        assert!(price(&register(SIG + 1)).is_err());
        let mut assigned =
            lifecycle(Object::BondCapitalAssignedV1 { bond, assignments: vec![(id, 1)], sequence: 2, signature: vec![0; SIG] });
        assert_eq!(price(&assigned).unwrap(), unit);
        assigned[3 + 68..3 + 72].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(price(&assigned).is_err());
        let mut sale = lifecycle(Object::ModelSell {
            line_id: id,
            holder: id,
            units_in: 1,
            min_msk_out: 1,
            held_units: 2,
            not_after_daa: 4,
            pubkey: vec![0; KEY],
            signature: vec![0; SIG],
        });
        assert_eq!(price(&sale).unwrap(), unit);
        sale.push(0);
        assert!(price(&sale).is_err());
    }

    fn witness(n: u32, yes: bool) -> Vec<u8> {
        roster_witness(1, n, yes)
    }

    fn roster_witness(f: u32, n: u32, yes: bool) -> Vec<u8> {
        let mut bytes = 7u64.to_be_bytes().to_vec();
        bytes.extend(f.to_be_bytes());
        bytes.resize(bytes.len() + (3 * f as usize + 1) * KEY + 64, 0);
        bytes.push(u8::from(yes));
        for slot in 0..n {
            bytes.extend(slot.to_be_bytes());
            bytes.resize(bytes.len() + SIG, 0);
        }
        bytes
    }

    #[test]
    fn physical_ballots_and_opposing_evidence_count_each_signature_once() {
        let majority = witness(3, true);
        let mut packet = admission::QUORUM_TAG.to_vec();
        packet.extend_from_slice(&majority);
        assert_eq!(price(&packet).unwrap(), Scheme::MlDsa87.cost().times(3).unwrap());
        let both = admission::opposing_evidence_payload(&majority, &witness(1, false)).unwrap();
        assert_eq!(price(&both).unwrap(), Scheme::MlDsa87.cost().times(4).unwrap());
        assert!(price(&both[..both.len() - 1]).is_err());
        packet[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(price(&packet).is_err());
    }

    #[test]
    fn reserved_legacy_ballot_cannot_borrow_the_current_quorum_frame() {
        use crate::palw_tb1::{candidate_carriage, mad2_quorum};
        let current = witness(3, true);
        assert!(candidate_carriage::is_primary_transition_tag(mad2_quorum::LEGACY_TAG, true, false, false, false, false));
        assert!(price(&[mad2_quorum::LEGACY_TAG.as_slice(), &current].concat()).is_err());
        assert_eq!(price(&[mad2_quorum::TAG.as_slice(), &current].concat()).unwrap(), seats(3).unwrap());
    }

    #[test]
    fn mad2_preflight_separates_members_quorums_and_ordered_vote_rows() {
        let quote = |tag: &[u8; 8], ballot: &[u8]| price(&[tag.as_slice(), ballot].concat());
        let member = admission::MEMBER_TAG;
        let quorum = admission::QUORUM_TAG;
        for yes in [false, true] {
            assert_eq!(quote(member, &witness(1, yes)).unwrap(), seats(1).unwrap());
            assert!(quote(member, &witness(3, yes)).is_err());
            assert!(quote(quorum, &witness(1, yes)).is_err());
            assert!(quote(quorum, &witness(2, yes)).is_err());
            assert_eq!(quote(quorum, &witness(4, yes)).unwrap(), seats(4).unwrap());
        }
        let mut raw = witness(3, true);
        let start = raw.len() - 3 * (4 + SIG);
        for slots in [[0u32, 1, 1], [0, 2, 1], [0, 1, 4], [0, 1, u32::MAX], [0, 2, 3]] {
            for (row, slot) in raw[start..].chunks_exact_mut(4 + SIG).zip(slots) {
                row[..4].copy_from_slice(&slot.to_be_bytes());
            }
            assert_eq!(quote(quorum, &raw).is_ok(), slots == [0, 2, 3]);
        }
        raw[start - 1] = 2;
        assert!(quote(quorum, &raw).is_err());
    }

    #[test]
    fn opposing_ballots_share_one_ceiling_without_deduplicating_common_seats() {
        let pair = |left: Vec<u8>, right: Vec<u8>| price(&admission::opposing_evidence_payload(&left, &right).unwrap());
        assert!(pair(witness(1, false), witness(1, true)).is_err());
        assert!(pair(witness(1, true), witness(3, true)).is_err());
        assert!(pair(witness(3, true), witness(2, false)).is_err());
        for offset in [0, 12, 12 + 4 * KEY] {
            let mut other = witness(1, false);
            other[offset] ^= 1;
            assert!(pair(witness(1, true), other).is_err());
        }
        assert_eq!(pair(witness(1, true), witness(1, false)).unwrap(), seats(2).unwrap());
        // Each 13-seat quorum needs nine votes. 18 checks fit the byte
        // limit and a tenth vote on either side exceeds it.
        assert_eq!(pair(roster_witness(4, 9, true), roster_witness(4, 9, false)).unwrap(), seats(18).unwrap());
        for (a, b) in [(10, 9), (9, 10)] {
            assert!(pair(roster_witness(4, a, true), roster_witness(4, b, false)).is_err());
        }
    }

    #[test]
    fn mad2_evidence_and_input_use_the_same_byte_limit_on_replay() {
        use crate::{
            pq_accounts::{auth_limits::Block, native},
            subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            tx::{Transaction, TransactionInput},
        };
        let source = |no| {
            let raw = admission::opposing_evidence_payload(&roster_witness(3, 10, true), &roster_witness(3, no, false)).unwrap();
            let mut script = native::MAGIC.to_vec();
            script.resize(script.len() + misaka_pq_auth::account::KEY_PAIR_BYTES + SIG, 0);
            let input = TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(8), 0), script, 0, 1);
            Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, raw)
        };
        let (fits, extra) = (source(7), source(8));
        assert_eq!(price(&extra.payload).unwrap(), seats(18).unwrap());
        for _ in 0..2 {
            let mut meter = Block::default();
            meter.reserve_native(&fits).unwrap();
            assert!(meter.reserve_native(&extra).is_err());
            assert_eq!(meter.used(), seats(18).unwrap());
        }
    }

    #[test]
    fn rotation_prices_outgoing_votes_separately_from_successor_consents() {
        use crate::palw_tb1::{mad2_authority as authority, mad2_rotation::Terms};
        let terms = Terms {
            previous: authority::AdmissionAuthorityReceipt {
                block: Hash64::default(), marker: [1; 64], policy: Hash64::default(), version: 1,
            },
            successor: [2; 64], generation: 8, boundary_daa: 10, service_until_exclusive: 12,
            reason: Hash64::default(), safety: Hash64::default(), resume: Hash64::default(),
        };
        let mut assignment = vec![0; 64 + 8];
        assignment.extend(8u64.to_be_bytes());
        assignment.extend(2u32.to_be_bytes());
        assignment.resize(assignment.len() + 7 * KEY, 0);
        let mut packet = terms.payload(&assignment, &witness(3, true)).unwrap();
        assert_eq!(price(&packet).unwrap(), seats(3).unwrap());
        let mut consents = authority::BOND_CONSENT_TAG.to_vec();
        const RECORD: usize = 64 + 4 + 2 * KEY + SIG;
        consents.resize(8 + 7 * RECORD, 0);
        for (index, record) in consents[8..].chunks_exact_mut(RECORD).enumerate() {
            record[64..68].copy_from_slice(&(index as u32).to_le_bytes());
        }
        assert_eq!(price(&consents).unwrap(), seats(7).unwrap());
        assert!(price(&consents[..8 + 6 * RECORD]).is_err());
        consents[8 + 6 * RECORD + 64] = 0;
        assert!(price(&consents).is_err());
        assert!(price(&packet[..packet.len() - 1]).is_err());
        let offset = 8 + borsh::to_vec(&terms).unwrap().len();
        for length in [0, assignment.len() as u32 - 1, assignment.len() as u32 + 1, u32::MAX] {
            packet[offset..offset + 4].copy_from_slice(&length.to_le_bytes());
            assert!(price(&packet).is_err());
        }
        assignment[80..84].copy_from_slice(&2u32.to_le_bytes());
        assert!(price(&terms.payload(&assignment, &witness(3, true)).unwrap()).is_err());
    }

    #[test]
    fn qualified_dealer_shares_are_not_separate_signatures() {
        let mut packet = release::COMMON_BATCH_TAG.to_vec();
        packet.extend(2u32.to_be_bytes());
        for k in [3u32, 4] {
            packet.extend((4 + 64 + 128 + 8 + k * 70).to_be_bytes());
            packet.extend(64u32.to_be_bytes());
            packet.resize(packet.len() + 64 + 128 + 4, 0);
            packet.extend(k.to_be_bytes());
            for slot in 0..k {
                packet.extend(slot.to_be_bytes());
                packet.resize(packet.len() + 66, 0);
            }
            packet.resize(packet.len() + SIG, 0);
        }
        assert_eq!(price(&packet).unwrap().checks, 2);
        packet.pop();
        assert!(price(&packet).is_err());
        packet[..8].copy_from_slice(release::SUCCESSOR_BATCH_TAG);
        assert!(price(&packet).is_err());
    }
}
