//! Bounded collection for the inactive proposal. On restart feed each retained
//! packet to a new collector pinned to a new selected parent. No trusted bitmap.
use super::{
    Draft, Incident, PalwChainStateV2, invalid,
    proposal::{OWNER, PACKET, SIG},
    selected,
};
use crate::{
    Hash64,
    config::params::Params,
    palw_state_v2::PalwBlockContextV2,
    palw_tb1::{
        common_keys::{BODY_LEN, CommonDutyKeyBinding, channel_commitment},
        signatures,
    },
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use sha3::{Digest, Sha3_512};
use std::{collections::BTreeSet, io};

/// Only one contract, four fixed-size public packets, canonical seat order.
pub struct Parts<'a> {
    pub(super) parent: Option<PalwBlockContextV2>,
    pub(super) draft: &'a Draft,
    id: Hash64,
    network: Hash64,
    owners: [&'a [u8]; 4],
    used: BTreeSet<Hash64>,
    packets: [Option<Box<[u8]>>; 4],
}

impl<'a> Parts<'a> {
    pub fn open(
        params: &Params,
        state: &'a PalwChainStateV2,
        rule: Hash64,
        draft: &'a Draft,
        at: &PalwBlockContextV2,
    ) -> io::Result<Self> {
        let incident = selected(params, state)?.ok_or_else(invalid)?;
        let parent = state.last_point().ok_or_else(invalid)?;
        if parent.daa_score < draft.fence
            || at.daa_score < parent.daa_score
            || at.blue_score <= parent.blue_score
            || at.block == Hash64::default()
            || at.block == parent.block
        {
            return Err(invalid());
        }
        let id = draft.check(&incident, rule, at)?;
        crate::palw_tb1::common_rebootstrap::review_edge_calendar(&draft.terms, params, at.blue_score).map_err(io::Error::other)?;
        Self::from_parent(state, &incident, draft, id)
    }

    pub(super) fn from_parent(state: &'a PalwChainStateV2, incident: &Incident, draft: &'a Draft, id: Hash64) -> io::Result<Self> {
        let parent = state.last_point().ok_or_else(invalid)?;
        let mut owners: [&[u8]; 4] = [&[]; 4];
        for (i, seat) in draft.terms.seats.iter().enumerate() {
            let bond = state.bond(&seat.bond).ok_or_else(invalid)?;
            if bond.operator_id != seat.operator {
                return Err(invalid());
            }
            owners[i] = &bond.pubkey;
        }
        let mut parts = Self::new(incident, draft, id, owners)?;
        parts.parent = Some(*parent);
        Ok(parts)
    }

    pub(super) fn new(incident: &Incident, draft: &'a Draft, id: Hash64, owners: [&'a [u8]; 4]) -> io::Result<Self> {
        if draft.id()? != id || draft.incident != incident.id {
            return Err(invalid());
        }
        let mut used = incident.old_keys.clone();
        for pk in owners {
            let key: &[u8; 2592] = pk.try_into().map_err(|_| invalid())?;
            if *key == [0; 2592] || !used.insert(channel_commitment(key)) {
                return Err(invalid());
            }
        }
        Ok(Self { parent: None, draft, id, network: incident.network, owners, used, packets: Default::default() })
    }

    /// Return false only for a byte-identical retransmission. A conflicting or
    /// invalid packet never evicts a verified one or poisons the unused slots.
    pub fn insert(&mut self, i: usize, packet: &[u8]) -> io::Result<bool> {
        if packet.len() != PACKET || i >= 4 {
            return Err(invalid());
        }
        if let Some(existing) = &self.packets[i] {
            return if existing.as_ref() == packet { Ok(false) } else { Err(invalid()) };
        }
        let (body, rest) = packet.split_first_chunk::<BODY_LEN>().ok_or_else(invalid)?;
        let (possession, rest) = rest.split_first_chunk::<SIG>().ok_or_else(invalid)?;
        let (signature, channels) = rest.split_at(SIG);
        let used = self.check_binding(i, body)?;
        let owner = MLDSA87VerificationKey::new(self.owners[i].try_into().map_err(|_| invalid())?);
        if !signatures::verify(&owner, signature, body, OWNER) {
            return Err(invalid());
        }
        CommonDutyKeyBinding::verify_possessions(body, possession, channels).map_err(io::Error::other)?;
        self.used = used;
        self.packets[i] = Some(packet.into());
        Ok(true)
    }

    // Seen keys can only restrict this temporary collector. Never install
    // an unsigned packet or count the observed seat as an approval.
    pub(super) fn exclude_selected_keys(&mut self, i: usize, body: &[u8]) -> io::Result<()> {
        self.used = self.check_binding(i, body)?;
        Ok(())
    }

    fn check_binding(&self, i: usize, body: &[u8]) -> io::Result<BTreeSet<Hash64>> {
        let row: CommonDutyKeyBinding = borsh::from_slice(body)?;
        let seat = *self.draft.terms.seats.get(i).ok_or_else(invalid)?;
        let mut used = self.used.clone();
        if row.assignment != self.id
            || row.network != self.network
            || usize::from(row.seat) != i
            || row.operator != seat.operator
            || row.bond != seat.bond
            || row.signing_key == [0; 2592]
            || row.successor_key_commitment() != self.draft.keys[i]
            || !used.insert(channel_commitment(&row.signing_key))
            || row.channels.iter().any(|k| *k == Hash64::default() || !used.insert(*k))
        {
            return Err(invalid());
        }
        Ok(used)
    }

    pub fn received(&self) -> [bool; 4] {
        self.packets.each_ref().map(Option::is_some)
    }

    /// A reference is only evidence of local collection. Recheck every packet
    /// against the current state and funding in review before using any result.
    pub fn packets(&self) -> io::Result<[&[u8]; 4]> {
        let [Some(a), Some(b), Some(c), Some(d)] = self.packets.each_ref().map(|v| v.as_deref()) else { return Err(invalid()) };
        Ok([a, b, c, d])
    }

    /// Contract plus four 64-byte packet IDs. No authority is derived from
    /// this reference and it is not a new transaction on the wire.
    pub fn reference(&self) -> io::Result<[Hash64; 5]> {
        let parts = self.packets()?;
        let mut out = [self.id; 5];
        for (i, packet) in parts.into_iter().enumerate() {
            out[i + 1] = packet_id(self.id, i, packet);
        }
        Ok(out)
    }
}

pub(super) fn packet_id(id: Hash64, i: usize, packet: &[u8]) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/T12/expired-keys/part/v1")
            .chain_update(id.as_byte_slice())
            .chain_update([i as u8])
            .chain_update(packet)
            .finalize()
            .into(),
    )
}

/// Public inputs only, in the original four-seat order. The independent
/// commitment binds the operator, Bond, seat and purpose order from custody.
pub struct PublicSeat<'a> {
    pub commitment: Hash64,
    pub signing: &'a [u8; 2592],
    pub channels: [&'a [u8; 2592]; 3],
}

impl Draft {
    /// Read-only review before freezing a proposed profile. No proof of
    /// possession, owner consent, fee reservation or assignment is produced.
    pub fn preview(
        prior: &Params,
        state: &PalwChainStateV2,
        fence: u64,
        origin: u64,
        blue: u64,
        public: &[PublicSeat<'_>; 4],
    ) -> io::Result<Self> {
        use super::{EnrollmentFence, proposal};
        use crate::{
            palw_mode_v2::PalwConsensusMode,
            palw_state_v2::{PalwConsensusObjectV2, palw_operator_id_v2},
        };
        let PalwConsensusMode::ConsensusV2(bundle) = &prior.palw_consensus_mode else { return Err(invalid()) };
        let incident = selected(prior, state)?.ok_or_else(invalid)?;
        let draft = Self::derive(
            &incident,
            EnrollmentFence::rule_id(),
            fence,
            origin,
            blue,
            proposal::anchor(),
            public.each_ref().map(|p| p.commitment),
        )?;
        let id = draft.id()?;
        let mut audit = Parts::from_parent(state, &incident, &draft, id)?;
        for (i, input) in public.iter().enumerate() {
            let seat = incident.original_owners()[i];
            // All original seats are genesis Bonds. Ownership and the
            // registered operator are distinct fields of the same record.
            let registered = bundle.genesis_objects.iter().any(|event| {
                matches!(event,
                PalwConsensusObjectV2::BondRegistered { bond, pubkey, operator_pubkey, .. }
                if *bond == seat.bond && pubkey.as_slice()==audit.owners[i]
                    && palw_operator_id_v2(operator_pubkey)==seat.operator)
            });
            if !registered || input.channels.iter().any(|k| **k == [0; 2592]) {
                return Err(invalid());
            }
            let binding = CommonDutyKeyBinding {
                network: incident.network,
                assignment: id,
                seat: i as u8,
                operator: seat.operator,
                bond: seat.bond,
                signing_key: *input.signing,
                channels: input.channels.map(|k| channel_commitment(k)),
            };
            audit.exclude_selected_keys(i, &borsh::to_vec(&binding)?)?;
        }
        // Reuse the actual release validation. Discard the candidate Params.
        EnrollmentFence::candidate(prior, state, fence, id, &borsh::to_vec(&draft)?)?;
        Ok(draft)
    }
}
