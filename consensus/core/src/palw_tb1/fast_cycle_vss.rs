//! New round-domain BGW public messages and Ready qualification for finite
//! cycle leases. This reuses the existing BGW equations, but never interprets
//! a cycle identifier as a legacy generation or a legacy CommonVssEpoch.
use super::{
    Tb1Field,
    qualification::{Tb1DealerEnd, Tb1Qualification, Tb1Ready, Tb1Roster, Tb1VssEnd},
    signatures,
    vss_public::{PublicTranscript, VssBroadcast},
};
use crate::Hash64;
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_512};
use std::{collections::BTreeSet, io};

pub const PUBLIC_TAG: &[u8; 8] = b"TB1CVS01";
pub const READY_TAG: &[u8; 8] = b"TB1CRD01";
pub const PUBLIC_CONTEXT: &[u8] = b"MISAKA/PALW/FastFinal600/VSS/public/v1";
pub const READY_CONTEXT: &[u8] = b"MISAKA/PALW/FastFinal600/VSS/Ready/v1";
pub const MAX_PUBLIC_RECORDS: usize = 80;
pub const MAX_READY_RECORDS: usize = 16;
pub const PUBLIC_FIXED: usize = 8 + 64 + 64 + 4 + 4 + 1;
pub const READY_MESSAGE_BYTES: usize = 8 + super::ready_carrier::READY_MESSAGE_BYTES;
pub const READY_PACKET_BYTES: usize = READY_MESSAGE_BYTES + crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;
pub const MAX_PUBLIC_PACKET_BYTES: usize = PUBLIC_FIXED + 4 + 4 * 66 + crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// Coordinates stay equal to the owning four-seat roster; each independent
/// cycle uses new private polynomials and a distinct signed RoundRefV2.
pub fn coordinates() -> [Tb1Field; 4] {
    std::array::from_fn(|i| {
        let mut bytes = [0; 66];
        bytes[65] = i as u8 + 1;
        Tb1Field::from_bytes(&bytes).expect("canonical four-seat field coordinate")
    })
}
pub fn broadcast_message(round: Hash64, dealer: u32, sender: u32, preceding_cut: Hash64, body: VssBroadcast<'_>) -> Vec<u8> {
    let mut message = super::vss_public::vss_broadcast_message(&round.as_bytes(), dealer, sender, preceding_cut, body);
    message[..8].copy_from_slice(PUBLIC_TAG);
    message
}

/// The key is canonical and independent of signature randomness. Exactly one
/// packet may occupy each sender/destination cell on the selected history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PublicSlot {
    pub phase: u8,
    pub dealer: u8,
    pub sender: u8,
    pub destination: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicHeader {
    pub round: Hash64,
    pub preceding_cut: Hash64,
    pub slot: PublicSlot,
}
pub fn inspect_public(payload: &[u8]) -> io::Result<PublicHeader> {
    let n = payload
        .len()
        .checked_sub(crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN)
        .ok_or_else(|| invalid("short cycle public packet"))?;
    let message = &payload[..n];
    if !(PUBLIC_FIXED..=MAX_PUBLIC_PACKET_BYTES).contains(&message.len()) || !message.starts_with(PUBLIC_TAG) {
        return Err(invalid("invalid cycle public tag or length"));
    }
    let read32 = |offset| u32::from_be_bytes(message[offset..offset + 4].try_into().expect("checked public frame"));
    let dealer = u8::try_from(read32(136)).ok().filter(|n| *n < 4).ok_or_else(|| invalid("invalid public dealer"))?;
    let sender = u8::try_from(read32(140)).ok().filter(|n| *n < 4).ok_or_else(|| invalid("invalid public sender"))?;
    let phase = message[144];
    let destination = match phase {
        0 | 1 if message.len() >= PUBLIC_FIXED + 4 => {
            u8::try_from(read32(PUBLIC_FIXED)).ok().filter(|n| *n < 4).ok_or_else(|| invalid("invalid public destination"))?
        }
        2 => 4,
        _ => return Err(invalid("invalid cycle public phase")),
    };
    let exact = match phase {
        0 => PUBLIC_FIXED + 4 + 2 * 66,
        1 => PUBLIC_FIXED + 4 + 4 * 66,
        2 => PUBLIC_FIXED,
        _ => unreachable!(),
    };
    if n != exact || phase == 0 && sender == destination || phase == 1 && sender != dealer {
        return Err(invalid("noncanonical cycle public body"));
    }
    if phase < 2 {
        for field in message[PUBLIC_FIXED + 4..].chunks_exact(66) {
            if Tb1Field::from_bytes(field.try_into().expect("exact canonical field")).is_none() {
                return Err(invalid("cycle public field outside finite field"));
            }
        }
    }
    Ok(PublicHeader {
        round: Hash64::from_bytes(message[8..72].try_into().expect("checked round")),
        preceding_cut: Hash64::from_bytes(message[72..136].try_into().expect("checked cut")),
        slot: PublicSlot { phase, dealer, sender, destination },
    })
}

/// Verify a single packet's key and domain before the native path bills its
/// verification work. Admissibility against earlier complaints is checked by
/// project_ends, so a valid signature alone is insufficient.
pub fn verify_public_signature(keys: &[[u8; 2592]; 4], payload: &[u8]) -> io::Result<PublicHeader> {
    let header = inspect_public(payload)?;
    let message_len = payload.len() - crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;
    if !signatures::verify(
        &MLDSA87VerificationKey::new(keys[header.slot.sender as usize]),
        &payload[message_len..],
        &payload[..message_len],
        PUBLIC_CONTEXT,
    ) {
        return Err(invalid("invalid cycle public ML-DSA-87 signature"));
    }
    Ok(header)
}

/// Replay all bounded packets in canonical phase order. A duplicate, a reveal
/// without its complaint or an ignored Consistent body fails closed.
pub fn project_ends(
    keys: &[[u8; 2592]; 4],
    round: Hash64,
    cuts: [Hash64; 4],
    consistent_blue: u64,
    packets: &[&[u8]],
) -> io::Result<[Option<Tb1DealerEnd>; 4]> {
    project(keys, round, cuts, consistent_blue, packets, true)
}
/// Native state already authenticated these immutable packet rows. This path
/// replays the semantic BGW checks without charging the same signature twice.
pub(crate) fn project_ends_retained(
    keys: &[[u8; 2592]; 4],
    round: Hash64,
    cuts: [Hash64; 4],
    consistent_blue: u64,
    packets: &[&[u8]],
) -> io::Result<[Option<Tb1DealerEnd>; 4]> {
    project(keys, round, cuts, consistent_blue, packets, false)
}
fn project(
    keys: &[[u8; 2592]; 4],
    round: Hash64,
    cuts: [Hash64; 4],
    consistent_blue: u64,
    packets: &[&[u8]],
    verify: bool,
) -> io::Result<[Option<Tb1DealerEnd>; 4]> {
    if packets.len() > MAX_PUBLIC_RECORDS {
        return Err(invalid("cycle public packet budget exceeded"));
    }
    let coordinates = coordinates();
    let verification_keys = keys.map(MLDSA87VerificationKey::new);
    let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &verification_keys, f: 1 };
    roster.root().map_err(|_| invalid("invalid selected cycle roster"))?;
    let mut transcripts: [PublicTranscript; 4] = Default::default();
    let mut previous = None;
    for payload in packets {
        let header = inspect_public(payload)?;
        if header.round != round
            || header.preceding_cut != cuts[header.slot.phase as usize]
            || previous.is_some_and(|p| p >= header.slot)
        {
            return Err(invalid("cycle packet order, round or phase cut differs from native projection"));
        }
        previous = Some(header.slot);
        transcripts[header.slot.dealer as usize]
            .apply_fast_cycle(
                keys,
                &round.as_bytes(),
                header.slot.dealer as usize,
                header.slot.phase,
                header.preceding_cut,
                payload,
                verify,
            )
            .ok_or_else(|| invalid("cycle public packet is invalid, duplicate or not justified"))?;
    }
    Ok(std::array::from_fn(|dealer| transcripts[dealer].dealer_end(roster, &round.as_bytes(), dealer, &cuts, consistent_blue)))
}

pub fn ready_message(round: Hash64, dealer: usize, holder: usize, end: Tb1VssEnd) -> io::Result<Vec<u8>> {
    if dealer >= 4 || holder >= 4 {
        return Err(invalid("invalid cycle Ready slot"));
    }
    let round_bytes = round.as_bytes();
    let row = Tb1Ready { round_ref: &round_bytes, dealer_slot: dealer, holder_slot: holder, signature: &[], position: 0, end };
    let mut message = READY_TAG.to_vec();
    message.extend(
        signatures::ready_message(&row, super::ready_carrier::READY_MESSAGE_BYTES)
            .ok_or_else(|| invalid("invalid cycle Ready preimage"))?,
    );
    Ok(message)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadyHeader {
    pub round: Hash64,
    pub dealer: u8,
    pub holder: u8,
    pub end: Tb1VssEnd,
}
pub fn inspect_ready(payload: &[u8]) -> io::Result<ReadyHeader> {
    if payload.len() != READY_PACKET_BYTES || !payload.starts_with(READY_TAG) || payload[8..12] != 64u32.to_be_bytes() {
        return Err(invalid("invalid fixed cycle Ready packet"));
    }
    let dealer = u32::from_be_bytes(payload[76..80].try_into().expect("fixed Ready"));
    let holder = u32::from_be_bytes(payload[80..84].try_into().expect("fixed Ready"));
    if dealer >= 4 || holder >= 4 {
        return Err(invalid("invalid cycle Ready seat"));
    }
    Ok(ReadyHeader {
        round: Hash64::from_bytes(payload[12..76].try_into().expect("fixed Ready")),
        dealer: dealer as u8,
        holder: holder as u8,
        end: Tb1VssEnd {
            transcript_root: payload[84..148].try_into().expect("fixed Ready"),
            end_anchor: payload[148..212].try_into().expect("fixed Ready"),
        },
    })
}
pub fn verify_ready(
    keys: &[[u8; 2592]; 4],
    payload: &[u8],
    round: Hash64,
    ends: &[Option<Tb1DealerEnd>; 4],
    accepted_blue: u64,
) -> io::Result<ReadyHeader> {
    let row = inspect_ready(payload)?;
    let dealer = ends[row.dealer as usize].ok_or_else(|| invalid("Ready names an unsuccessful public dealer"))?;
    if row.round != round
        || row.end != dealer.end
        || accepted_blue <= dealer.position
        || !signatures::verify(
            &MLDSA87VerificationKey::new(keys[row.holder as usize]),
            &payload[READY_MESSAGE_BYTES..],
            &payload[..READY_MESSAGE_BYTES],
            READY_CONTEXT,
        )
    {
        return Err(invalid("cycle Ready differs from its native dealer end, order or key"));
    }
    Ok(row)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct QualifiedRoundV1 {
    pub round: Hash64,
    pub ready_cut: Hash64,
    pub ready_blue: u64,
    pub qual_root: Hash64,
    pub roster_root: Hash64,
    pub dealer_mask: u8,
}
fn selected_dealers(mask: u8) -> io::Result<&'static [usize]> {
    match mask {
        7 => Ok(&[0, 1, 2]),
        11 => Ok(&[0, 1, 3]),
        13 => Ok(&[0, 2, 3]),
        14 => Ok(&[1, 2, 3]),
        15 => Ok(&[0, 1, 2, 3]),
        _ => Err(invalid("cycle qualification lacks three independent dealers")),
    }
}
impl QualifiedRoundV1 {
    pub fn validate(&self) -> io::Result<()> {
        selected_dealers(self.dealer_mask)?;
        if [self.round, self.ready_cut, self.qual_root, self.roster_root].contains(&Hash64::default()) {
            return Err(invalid("empty cycle qualification commitment"));
        }
        Ok(())
    }
    pub fn with_qualification<T>(
        &self,
        keys: &[[u8; 2592]; 4],
        visit: impl FnOnce(&Tb1Qualification<'_>) -> io::Result<T>,
    ) -> io::Result<T> {
        self.validate()?;
        let coordinates = coordinates();
        let keys = keys.map(MLDSA87VerificationKey::new);
        let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &keys, f: 1 };
        if roster.root().map_err(|_| invalid("invalid cycle qualified roster"))? != self.roster_root.as_bytes() {
            return Err(invalid("cycle qualification roster differs from original ROLE keys"));
        }
        let round_bytes = self.round.as_bytes();
        let qualified = Tb1Qualification {
            round_ref: &round_bytes,
            qual_root: self.qual_root.as_bytes(),
            roster,
            preparation_deadline: self.ready_blue,
            dealers: selected_dealers(self.dealer_mask)?,
        };
        visit(&qualified)
    }
}

/// Full cut, not a caller-proposed subset: every dealer with three distinct
/// native accepted holders is included. Native positions and resource scope
/// are fixed by the owning state machine before this projection is invoked.
pub fn qualify(
    keys: &[[u8; 2592]; 4],
    round: Hash64,
    resources: Hash64,
    ready_cut: Hash64,
    ready_blue: u64,
    ends: &[Option<Tb1DealerEnd>; 4],
    ready: &[(u64, &[u8])],
) -> io::Result<Option<QualifiedRoundV1>> {
    qualify_inner(keys, round, resources, ready_cut, ready_blue, ends, ready, true)
}
pub(crate) fn qualify_retained(
    keys: &[[u8; 2592]; 4],
    round: Hash64,
    resources: Hash64,
    ready_cut: Hash64,
    ready_blue: u64,
    ends: &[Option<Tb1DealerEnd>; 4],
    ready: &[(u64, &[u8])],
) -> io::Result<Option<QualifiedRoundV1>> {
    qualify_inner(keys, round, resources, ready_cut, ready_blue, ends, ready, false)
}
fn qualify_inner(
    keys: &[[u8; 2592]; 4],
    round: Hash64,
    resources: Hash64,
    ready_cut: Hash64,
    ready_blue: u64,
    ends: &[Option<Tb1DealerEnd>; 4],
    ready: &[(u64, &[u8])],
    verify: bool,
) -> io::Result<Option<QualifiedRoundV1>> {
    if ready.len() > MAX_READY_RECORDS || ready_cut == Hash64::default() || resources == Hash64::default() {
        return Err(invalid("invalid finite cycle Ready cut"));
    }
    let coordinates = coordinates();
    let verification_keys = keys.map(MLDSA87VerificationKey::new);
    let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &verification_keys, f: 1 };
    let roster_root = roster.root().map_err(|_| invalid("invalid cycle roster"))?;
    let mut supporters = BTreeSet::new();
    let mut counts = [0u8; 4];
    for &(blue, payload) in ready {
        let row = if verify {
            verify_ready(keys, payload, round, ends, blue)?
        } else {
            let row = inspect_ready(payload)?;
            let dealer = ends[row.dealer as usize].ok_or_else(|| invalid("retained Ready names failed dealer"))?;
            if row.round != round || row.end != dealer.end || blue <= dealer.position {
                return Err(invalid("retained Ready changes native end or order"));
            }
            row
        };
        if blue > ready_blue || !supporters.insert((row.dealer, row.holder)) {
            return Err(invalid("cycle Ready outside fixed cut or repeated holder"));
        }
        counts[row.dealer as usize] += 1;
    }
    let mask = counts.iter().enumerate().filter(|(_, n)| **n >= 3).fold(0, |mask, (i, _)| mask | 1 << i);
    if selected_dealers(mask).is_err() {
        return Ok(None);
    }
    let mut digest = Sha3_512::new()
        .chain_update(b"MISAKA/PALW/FastFinal600/VSS/Qualification/v1")
        .chain_update(round.as_byte_slice())
        .chain_update(resources.as_byte_slice())
        .chain_update(ready_cut.as_byte_slice())
        .chain_update(ready_blue.to_be_bytes())
        .chain_update(roster_root);
    for end in ends {
        match end {
            Some(end) if end.position <= ready_blue => {
                digest.update([1]);
                digest.update(end.position.to_be_bytes());
                digest.update(end.end.transcript_root);
                digest.update(end.end.end_anchor);
            }
            Some(_) => return Err(invalid("dealer end occurs after cycle Ready cut")),
            None => digest.update([0]),
        }
    }
    digest.update((supporters.len() as u32).to_be_bytes());
    for (dealer, holder) in supporters {
        digest.update([dealer, holder]);
    }
    digest.update([mask]);
    Ok(Some(QualifiedRoundV1 {
        round,
        ready_cut,
        ready_blue,
        qual_root: Hash64::from_bytes(digest.finalize().into()),
        roster_root: Hash64::from_bytes(roster_root),
        dealer_mask: mask,
    }))
}
crate::palw_native_resource_v1::native_struct!(QualifiedRoundV1;round,ready_cut,ready_blue,qual_root,roster_root,dealer_mask);
crate::palw_native_resource_v1::wire::wire_struct!(QualifiedRoundV1;Hash64,Hash64,u64,Hash64,Hash64,u8);

#[cfg(test)]
mod tests {
    use super::*;
    use libcrux_ml_dsa::ml_dsa_87;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    #[test]
    fn cycle_ready_uses_all_qualified_dealers_and_distinct_native_domain() {
        let actors: [_; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([i as u8 + 101; 32]));
        let keys: [[u8; 2592]; 4] = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
        let round = h(1);
        let cuts = [h(10), h(20), h(30), h(40)];
        let ends = project_ends(&keys, round, cuts, 40, &[]).unwrap();
        assert!(ends.iter().all(Option::is_some));
        let mut packets = Vec::new();
        for dealer in 0..4 {
            for holder in 0..3 {
                let mut message = ready_message(round, dealer, holder, ends[dealer].unwrap().end).unwrap();
                let signature = ml_dsa_87::sign(&actors[holder].signing_key, &message, READY_CONTEXT, [0; 32]).unwrap();
                message.extend_from_slice(signature.as_slice());
                assert_eq!(message.len(), READY_PACKET_BYTES);
                verify_ready(&keys, &message, round, &ends, 41).unwrap();
                packets.push(message);
            }
        }
        let records: Vec<_> = packets.iter().map(|p| (41, p.as_slice())).collect();
        let q = qualify(&keys, round, h(90), h(50), 50, &ends, &records).unwrap().unwrap();
        assert_eq!(q.dealer_mask, 15);
        q.with_qualification(&keys, |q| {
            assert_eq!(q.dealers(), &[0, 1, 2, 3]);
            Ok(())
        })
        .unwrap();
        let three = qualify(&keys, round, h(90), h(50), 50, &ends, &records[..9]).unwrap().unwrap();
        assert_eq!(three.dealer_mask, 7);
        assert_ne!(three.qual_root, q.qual_root);
        assert!(qualify(&keys, round, h(90), h(50), 50, &ends, &records[..6]).unwrap().is_none());
        let mut duplicate = records.clone();
        duplicate.push(records[0]);
        assert!(qualify(&keys, round, h(90), h(50), 50, &ends, &duplicate).is_err());
        assert!(verify_ready(&keys, &packets[0], h(2), &ends, 41).is_err());
        assert!(verify_ready(&keys, &packets[0], round, &ends, 40).is_err());
        let mut old_domain = ready_message(round, 0, 0, ends[0].unwrap().end).unwrap();
        let signature = ml_dsa_87::sign(&actors[0].signing_key, &old_domain, signatures::READY_CONTEXT, [0; 32]).unwrap();
        old_domain.extend_from_slice(signature.as_slice());
        assert!(verify_ready(&keys, &old_domain, round, &ends, 41).is_err());
        let changed_ends = project_ends(&keys, round, [h(11), h(20), h(30), h(40)], 40, &[]).unwrap();
        assert!(verify_ready(&keys, &packets[0], round, &changed_ends, 41).is_err());
    }

    #[test]
    fn cycle_public_checks_native_cut_and_real_bgw_complaint_reveal_consistency() {
        let actors: [_; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([i as u8 + 111; 32]));
        let keys: [[u8; 2592]; 4] = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
        let round = h(3);
        let cuts = [h(10), h(20), h(30), h(40)];
        let fields = coordinates();
        let sign = |sender: usize, mut message: Vec<u8>| {
            let signature = ml_dsa_87::sign(&actors[sender].signing_key, &message, PUBLIC_CONTEXT, [0; 32]).unwrap();
            message.extend_from_slice(signature.as_slice());
            message
        };
        let complaint = sign(
            0,
            broadcast_message(
                round,
                0,
                0,
                cuts[0],
                VssBroadcast::Complaint { peer: 1, row_at_peer: fields[0], column_at_peer: fields[1] },
            ),
        );
        let pending = project_ends(&keys, round, cuts, 40, &[&complaint]).unwrap();
        assert!(pending[0].is_none());
        let reveal = sign(
            0,
            broadcast_message(round, 0, 0, cuts[1], VssBroadcast::Reveal { holder: 0, row: &fields[..2], column: &fields[2..] }),
        );
        let consistent: Vec<_> =
            (1..4).map(|seat| sign(seat, broadcast_message(round, 0, seat as u32, cuts[2], VssBroadcast::Consistent))).collect();
        let mut packets: Vec<&[u8]> = vec![&complaint, &reveal];
        packets.extend(consistent.iter().map(Vec::as_slice));
        assert!(project_ends(&keys, round, cuts, 40, &packets).unwrap()[0].is_some());
        assert!(project_ends(&keys, round, cuts, 40, &packets[1..]).is_err());
        let wrong_cut = sign(
            0,
            broadcast_message(
                round,
                0,
                0,
                h(999),
                VssBroadcast::Complaint { peer: 1, row_at_peer: fields[0], column_at_peer: fields[1] },
            ),
        );
        assert!(project_ends(&keys, round, cuts, 40, &[&wrong_cut]).is_err());
        let mut duplicate = packets.clone();
        duplicate.insert(1, &complaint);
        assert!(project_ends(&keys, round, cuts, 40, &duplicate).is_err());
        let mut corrupt = complaint.clone();
        let last = corrupt.len() - 1;
        corrupt[last] ^= 1;
        assert!(verify_public_signature(&keys, &corrupt).is_err());
        assert!(project_ends(&keys, round, cuts, 40, &[&corrupt]).is_err());
    }
}
