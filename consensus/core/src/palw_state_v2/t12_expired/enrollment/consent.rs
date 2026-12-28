//! Off-chain consent for the one reviewed exception. Nothing is installed
//! in the ledger here. The fee carrier and start still have separate checks.
use super::super::{
    EnrollmentFence, PublicSeat,
    proposal::{OWNER, SIG},
};
use super::*;
use crate::palw_state_v2::PalwBondStatusV2;

pub const ROSTER_LEN: usize = 4 * (64 + 4 * 2592);
pub const POSSESSIONS_LEN: usize = PACKET - SIG;

/// The four commitments were computed independently at custody. Keys are
/// public ML-DSA-87 bytes in signing, EXEC, PANEL, ROLE order.
pub fn public_roster(data: &[u8]) -> io::Result<[PublicSeat<'_>; 4]> {
    if data.len() != ROSTER_LEN {
        return Err(invalid());
    }
    Ok(std::array::from_fn(|i| {
        let row = &data[i * (ROSTER_LEN / 4)..];
        let key = |j: usize| row[64 + 2592 * j..64 + 2592 * (j + 1)].try_into().expect("bounded seat field");
        PublicSeat {
            commitment: Hash64::from_bytes(row[..64].try_into().expect("bounded commitment")),
            signing: key(0),
            channels: std::array::from_fn(|j| key(1 + j)),
        }
    }))
}

/// Request for one seat. Construct only from the local fence, the explicit
/// contract ID and a root-verified parent of the chosen tip. No peer draft.
pub struct SeatReview<'a> {
    parts: Parts<'a>,
    body: [u8; BODY_LEN],
    seat: usize,
    owner: &'a [u8],
}

impl<'a> SeatReview<'a> {
    pub fn open(
        params: &'a Params,
        state: &'a PalwChainStateV2,
        at: &PalwBlockContextV2,
        id: Hash64,
        seat: u8,
        roster: &[u8],
    ) -> io::Result<Self> {
        let f = params.palw_t12_enrollment.as_ref().filter(|f| f.id() == id).ok_or_else(invalid)?;
        let draft = &f.terms().draft;
        let parent = state.last_point().ok_or_else(invalid)?;
        if native::native_enrollment(params, parent.daa_score).is_none()
            || native::native_enrollment(params, at.daa_score).is_none()
            || parent.daa_score < draft.terms.valid_from_daa
            || seat >= 4
        {
            return Err(invalid());
        }
        let public = public_roster(roster)?;
        let mut prior = params.clone();
        prior.palw_t12_enrollment = None;
        let blue = draft.terms.plan.rounds[0].vss_and_freeze_blue[0].checked_sub(135).ok_or_else(invalid)?;
        let checked = Draft::preview(&prior, state, draft.fence, draft.terms.valid_from_daa, blue, &public)?;
        if checked.id()? != id {
            return Err(invalid());
        }
        let parts = Parts::open(params, state, EnrollmentFence::rule_id(), draft, at)?;
        let collection = Enrollment::restore(state, parts)?;
        // All four consents precede the first carrier. An existing slot
        // requires resuming the original outbox, never a second request.
        if collection.parts.received() != [false; 4] {
            return Err(invalid());
        }
        let incident = super::super::selected(params, state)?.ok_or_else(invalid)?;
        for s in &draft.terms.seats {
            let b = state.bond(&s.bond).ok_or_else(invalid)?;
            if !matches!(b.status, PalwBondStatusV2::Active) {
                return Err(invalid());
            }
        }
        let i = seat as usize;
        let slot = draft.terms.seats[i];
        let owner = &state.bond(&slot.bond).ok_or_else(invalid)?.pubkey;
        let binding = CommonDutyKeyBinding {
            network: incident.network,
            assignment: id,
            seat,
            operator: slot.operator,
            bond: slot.bond,
            signing_key: *public[i].signing,
            channels: public[i].channels.map(super::super::channel_commitment),
        };
        Ok(Self { parts: collection.parts, body: borsh::to_vec(&binding)?.try_into().map_err(|_| invalid())?, seat: i, owner })
    }

    pub fn anchor() -> Hash64 {
        super::super::proposal::anchor()
    }
    pub fn incident(&self) -> Hash64 {
        self.parts.draft.incident
    }
    pub fn deadline_exclusive(&self) -> u64 {
        self.parts.draft.enrollment_end
    }
    pub fn owner(&self) -> &[u8] {
        self.owner
    }
    pub fn body(&self) -> &[u8; BODY_LEN] {
        &self.body
    }
    pub fn owner_domain(&self) -> &'static [u8] {
        OWNER
    }

    pub fn check_possessions(&self, proof: &[u8]) -> io::Result<()> {
        if proof.len() != POSSESSIONS_LEN || !proof.starts_with(&self.body) {
            return Err(invalid());
        }
        let (sig, channels) = proof[BODY_LEN..].split_first_chunk::<SIG>().ok_or_else(invalid)?;
        CommonDutyKeyBinding::verify_possessions(&self.body, sig, channels).map_err(io::Error::other)?;
        Ok(())
    }
    /// Return the exact unfunded registration payload, never a transaction.
    pub fn complete(mut self, proof: &[u8], signature: &[u8]) -> io::Result<Vec<u8>> {
        if signature.len() != SIG {
            return Err(invalid());
        }
        self.check_possessions(proof)?;
        let (head, channels) = proof.split_at(BODY_LEN + SIG);
        let packet = [head, signature, channels].concat();
        if !self.parts.insert(self.seat, &packet)? {
            return Err(invalid());
        }
        Ok([PART.as_slice(), &packet].concat())
    }
}

#[test]
fn split_proofs_must_match_the_exact_original_packet() {
    use super::super::tests::{params, public_rows, signed_test_material};
    let incident = super::super::selected(&params(), &public_rows()).unwrap().unwrap();
    let (draft, owners, packets) = signed_test_material(&incident);
    let owners = owners.each_ref().map(Vec::as_slice);
    for (i, packet) in packets.iter().enumerate() {
        let review = || SeatReview {
            parts: Parts::new(&incident, &draft, draft.id().unwrap(), owners).unwrap(),
            body: packet[..BODY_LEN].try_into().unwrap(),
            owner: owners[i],
            seat: i,
        };
        let (head, tail) = packet.split_at(BODY_LEN + SIG);
        let (auth, channels) = tail.split_at(SIG);
        let proof = [head, channels].concat();
        assert_eq!(proof.len(), POSSESSIONS_LEN);
        assert_eq!(review().complete(&proof, auth).unwrap(), [PART.as_slice(), packet].concat());
        let other = &packets[(i + 1) % 4];
        assert!(review().complete(&proof, &other[BODY_LEN + SIG..BODY_LEN + 2 * SIG]).is_err());
        for offset in [0, BODY_LEN, BODY_LEN + SIG, proof.len() - 1] {
            let mut changed = proof.clone();
            changed[offset] ^= 1;
            assert!(review().check_possessions(&changed).is_err());
        }
    }
}
