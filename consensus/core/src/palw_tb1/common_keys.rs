//! A selected operator delegates only the VSS duty identified by the frozen assignment.
use crate::{
    Hash64,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2},
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87;
use crate::config::params::Params;
use super::split_contract::default_schedule::{DefaultScheduleProposal, PROPOSAL_BYTES};
use std::{borrow::Cow, io};
use sha3::{Digest, Sha3_512};

pub const TAG: &[u8; 8] = b"TB1KEY02";
pub const EVENT_TAG: &[u8; 8] = b"TB1KEY05";
pub const SCHEDULE_TAG: &[u8; 8] = b"TB1KEY06";
pub const SPLIT_TAG: &[u8; 8] = b"TB1KEY03";
pub const OWNER_DOMAIN: &[u8] = b"MISAKA/TB1/common-role/owner-binding/v2";
pub const POSSESSION_DOMAIN: &[u8] = b"MISAKA/TB1/common-role/operational-key-possession/v2";
pub const CHANNEL_DOMAINS: [&[u8]; 3] =
    [b"MISAKA/TB1/common-role/exec-channel/v2", b"MISAKA/TB1/common-role/panel-channel/v2", b"MISAKA/TB1/common-role/role-channel/v2"];
pub const CHANNEL_ROW: usize = 2592 + 4627;
pub const BODY_LEN: usize = 64 * 3 + 68 + 1 + 2592 + 3 * 64;

pub const PAYLOAD_LEN: usize = TAG.len() + BODY_LEN + 2 * 4627 + 3 * CHANNEL_ROW;
pub const SCHEDULE_PAYLOAD_LEN: usize = PAYLOAD_LEN + PROPOSAL_BYTES;

/// Which transaction and off-chain signatures the selected Bond owner and worker authorize.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingConsent {
    Original,
    Split(Hash64),
    Event(Hash64),
    Schedule(Hash64),
}

impl BindingConsent {
    pub fn requested(params: &Params, state: &PalwChainStateV2, assignment: Hash64,
        daa: u64, expected: Option<Hash64>) -> io::Result<Self> {
        if super::split_contract::default_schedule::required_for_assignment(params, state, assignment, daa)? {
            return Err(io::Error::other("this adopted successor requires its authenticated default proposal"));
        }
        let Some(expected) = expected else {
            if state.tb1_has_event_consent(assignment)? {return Err(io::Error::other("review the enrolled event contract for this successor"));}
            return Ok(Self::Original)
        };
        let actual = super::split_contract::signing_terms(params, state, assignment, daa)?;
        if expected != actual && super::split_contract::event_signing_terms(params, state, assignment, daa).ok() == Some(expected) {
            return Ok(Self::Event(expected));
        }
        if expected != actual {
            return Err(io::Error::other("reviewed TB1 subwindows differ from the selected successor contract"));
        }
        if state.tb1_has_event_consent(assignment)? {return Err(io::Error::other("successor enrolled with different event terms"));}
        Ok(Self::Split(actual))
    }

    pub fn requested_with_proposal(
        params: &Params, state: &PalwChainStateV2, assignment: Hash64, daa: u64,
        expected: Option<Hash64>, proposal: Option<&DefaultScheduleProposal>,
        source: Option<&PalwChainStateV2>,
    ) -> io::Result<Self> {
        let Some(proposal) = proposal else {
            return Self::requested(params, state, assignment, daa, expected);
        };
        let expected = expected.ok_or_else(|| io::Error::other("review the exact TB1KEY06 default proposal before signing"))?;
        let actual = super::split_contract::proposal_signing_terms(params, state, assignment, daa, proposal, source)?;
        if expected != actual {
            return Err(io::Error::other("reviewed TB1KEY06 schedule differs from the selected successor"));
        }
        Ok(Self::Schedule(actual))
    }

    pub fn tag(self) -> &'static [u8; 8] {
        match self { Self::Original => TAG, Self::Split(_) => SPLIT_TAG, Self::Event(_) => EVENT_TAG, Self::Schedule(_) => SCHEDULE_TAG }
    }

    pub fn owner_domain(self) -> &'static [u8] {
        match self {
            Self::Original => OWNER_DOMAIN,
            Self::Event(_) => b"MISAKA/TB1/common-role/event-owner-binding/v5",
            Self::Schedule(_) => b"MISAKA/TB1/common-role/schedule-owner-binding/v6",
            Self::Split(_) => b"MISAKA/TB1/common-role/split-window-owner-binding/v3",
        }
    }

    pub fn worker_domain(self) -> &'static [u8] {
        match self {
            Self::Original => POSSESSION_DOMAIN,
            Self::Event(_) => b"MISAKA/TB1/common-role/event-worker-binding/v5",
            Self::Schedule(_) => b"MISAKA/TB1/common-role/schedule-worker-binding/v6",
            Self::Split(_) => b"MISAKA/TB1/common-role/split-window-worker-binding/v3",
        }
    }

    pub fn message(self, body: &[u8; BODY_LEN]) -> Cow<'_, [u8]> {
        match self {
            Self::Original => Cow::Borrowed(body.as_slice()),
            Self::Split(terms) | Self::Event(terms) | Self::Schedule(terms) => Cow::Owned([body.as_slice(), terms.as_byte_slice()].concat()),
        }
    }
}

pub fn is_binding(payload: &[u8]) -> bool {
    payload.starts_with(TAG) || payload.starts_with(SPLIT_TAG) || payload.starts_with(EVENT_TAG) || payload.starts_with(SCHEDULE_TAG)
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct CommonDutyKeyBinding {
    pub network: Hash64,
    pub assignment: Hash64,
    pub operator: Hash64,
    pub bond: PalwBondKeyV2,
    pub seat: u8,
    pub signing_key: [u8; 2592],
    /// Commitments to the EXEC, PANEL and ROLE communication keys, in that order.
    pub channels: [Hash64; 3],
}

#[derive(Clone)]
pub struct VerifiedCommonDutyKeys(CommonDutyKeyBinding, BindingConsent, Option<DefaultScheduleProposal>);

impl VerifiedCommonDutyKeys {
    pub fn binding(&self) -> &CommonDutyKeyBinding {
        &self.0
    }

    pub fn event_binding(&self) -> bool { matches!(self.1, BindingConsent::Event(_) | BindingConsent::Schedule(_)) }

    pub fn schedule(&self) -> Option<&super::common_role::handover::ScheduleOpening> { self.2.as_ref().map(|proposal| &proposal.opening) }

    pub fn proposal(&self) -> Option<&DefaultScheduleProposal> { self.2.as_ref() }

    pub fn split_terms_id(&self) -> Option<Hash64> {
        match self.1 { BindingConsent::Original => None, BindingConsent::Split(terms) | BindingConsent::Event(terms) | BindingConsent::Schedule(terms) => Some(terms) }
    }
}

pub fn channel_commitment(key: &[u8; 2592]) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/TB1/common-role/channel-key/v2").chain_update(key).finalize().into())
}

impl CommonDutyKeyBinding {
    /// Commit before the assignment opens. The assignment itself is bound by the
    /// outer authorization, so pre-generating these public keys is non-circular.
    pub fn successor_key_commitment(&self) -> Hash64 {
        let seat = borsh::to_vec(&(self.network, self.seat, self.operator, self.bond))
            .expect("fixed successor seat");
        let mut hash = Sha3_512::new().chain_update(b"MISAKA/TB1/successor-duty-keys/v1")
            .chain_update(seat).chain_update(self.signing_key);
        for channel in &self.channels { hash.update(channel.as_byte_slice()); }
        Hash64::from_bytes(hash.finalize().into())
    }

    /// Recheck the actual selected seat at inclusion and inside the fold.
    pub fn check_selection(&self, state: &PalwChainStateV2, network: Hash64, daa: u64) -> Result<(), &'static str> {
        let duty =
            state.tb1_common_service_duty(self.assignment).map_err(|_| "invalid common duty state")?.ok_or("missing selected duty")?;
        if let Some(locked) = state.tb1_role_key_lock(self.assignment).map_err(|_| "invalid ROLE key commitments")?
            && !super::common_role::intent::matches(self, &locked) {
            return Err("selected keys differ from pre-draw ROLE consent");
        }
        if let Some(committed) = state.tb1_initial_successor_keys(self.assignment).map_err(|_| "invalid recovered key commitments")? {
            if committed.get(usize::from(self.seat)) != Some(&self.successor_key_commitment()) {
                return Err("successor key material differs from the authorized recovery");
            }
        }
        if network != self.network
            || daa >= duty.service_until_exclusive
            || duty.seats.get(usize::from(self.seat)) != Some(&(self.operator, self.bond))
            || self.signing_key == [0; 2592]
            || self.channels.contains(&Hash64::default())
            || self.channels[0] == self.channels[1]
            || self.channels[0] == self.channels[2]
            || self.channels[1] == self.channels[2]
            || self.channels.contains(&channel_commitment(&self.signing_key))
        {
            return Err("invalid TB1 duty identity, keys or window");
        }
        for seat in 0..4 {
            if let Some(other) = state.tb1_common_duty_keys(self.assignment, seat).map_err(|_| "invalid selected key state")? {
                if seat == self.seat
                    || other.signing_key == self.signing_key
                    || other.channels.contains(&channel_commitment(&self.signing_key))
                    || self.channels.contains(&channel_commitment(&other.signing_key))
                    || self.channels.iter().any(|channel| other.channels.contains(channel))
                {
                    return Err("duplicate TB1 seat binding or key reuse");
                }
            }
        }
        Ok(())
    }

    fn verify_key_signatures(
        &self,
        body: &[u8; BODY_LEN],
        consent: BindingConsent,
        owner_key: &[u8],
        owner_sig: &[u8],
        possession: &[u8; 4627],
    ) -> Result<(), &'static str> {
        let owner = ml_dsa_87::MLDSA87VerificationKey::new(owner_key.try_into().map_err(|_| "invalid owner key")?);
        if !super::signatures::verify(&owner, owner_sig, &consent.message(body), consent.owner_domain()) {
            return Err("invalid TB1 operator authorization");
        }
        self.verify_operational_possession(body, consent, possession)
    }

    fn verify_operational_possession(&self, body: &[u8; BODY_LEN], consent: BindingConsent, possession: &[u8; 4627]) -> Result<(), &'static str> {
        misaka_pq_auth::ml87::verify_portable(
            &ml_dsa_87::MLDSA87VerificationKey::new(self.signing_key),
            &consent.message(body),
            consent.worker_domain(),
            &ml_dsa_87::MLDSA87Signature::new(*possession),
        )
        .map_err(|_| "invalid TB1 operational key possession")
    }

    fn verify_channels(&self, body: &[u8; BODY_LEN], rows: &[u8]) -> Result<(), &'static str> {
        if rows.len() != CHANNEL_ROW * 3 {
            return Err("invalid TB1 channel proof length");
        }
        for (purpose, row) in rows.chunks_exact(CHANNEL_ROW).enumerate() {
            let (key, proof) = row.split_first_chunk::<2592>().ok_or("invalid TB1 channel key length")?;
            if channel_commitment(key) != self.channels[purpose] {
                return Err("TB1 channel differs from owner binding");
            }
            let signature = ml_dsa_87::MLDSA87Signature::new(proof.try_into().map_err(|_| "invalid TB1 channel proof length")?);
            misaka_pq_auth::ml87::verify_portable(&ml_dsa_87::MLDSA87VerificationKey::new(*key), body, CHANNEL_DOMAINS[purpose], &signature)
                .map_err(|_| "invalid TB1 channel possession")?;
        }
        Ok(())
    }

    /// Authenticate all four operational keys before the Bond owner signs this exact body.
    pub fn verify_possessions(
        body: &[u8; BODY_LEN], possession: &[u8; 4627], channels: &[u8],
    ) -> Result<Self, &'static str> {
        Self::verify_possessions_for(body, possession, channels, BindingConsent::Original)
    }

    pub fn verify_possessions_for(body: &[u8; BODY_LEN], possession: &[u8; 4627], channels: &[u8],
        consent: BindingConsent) -> Result<Self, &'static str> {
        let binding: Self = borsh::from_slice(body).map_err(|_| "invalid TB1 duty key fields")?;
        binding.verify_operational_possession(body, consent, possession)?;
        binding.verify_channels(body, channels)?;
        Ok(binding)
    }

    /// Open a public channel from a previously accepted binding. The holder
    /// checks it against the selected epoch, including the channel commitment.
    pub fn open_selected_channel(payload: &[u8], assignment: Hash64, seat: u8, purpose: super::rebootstrap::RecoveryPurpose,
        expected: Hash64) -> Option<[u8; 2592]> {
        Self::open_matching_channel(payload, assignment, seat, purpose, expected, |_| true)
    }

    /// Cold holder path after checking the selected key block. A cycle lease
    /// exposes EXEC/PANEL only, while a full epoch also binds ROLE. This opens
    /// public bytes and does not validate a new registration or grant authority.
    pub fn open_role_channel(
        payload: &[u8], assignment: Hash64, seat: u8, purpose: super::rebootstrap::RecoveryPurpose,
        signer: &[u8; 2592], channels: &[Hash64],
    ) -> Option<[u8; 2592]> {
        if seat >= 4 || !matches!(channels.len(), 2 | 3) { return None; }
        let expected = *channels.get(purpose.ordinal() as usize)?;
        Self::open_matching_channel(payload, assignment, seat, purpose, expected, |binding| {
            &binding.signing_key == signer && binding.channels.starts_with(channels)
        })
    }

    fn open_matching_channel(
        payload: &[u8], assignment: Hash64, seat: u8, purpose: super::rebootstrap::RecoveryPurpose,
        expected: Hash64, matches: impl FnOnce(&Self) -> bool,
    ) -> Option<[u8; 2592]> {
        if !is_binding(payload) { return None; }
        let (body, rest) = payload.get(TAG.len()..)?.split_first_chunk::<BODY_LEN>()?;
        let binding: Self = borsh::from_slice(body).ok()?;
        let rest = if payload.starts_with(SCHEDULE_TAG) {
            rest.get(PROPOSAL_BYTES..)?
        } else { rest };
        let index = purpose.ordinal() as usize;
        if binding.assignment != assignment || binding.seat != seat || binding.channels[index] != expected
            || rest.len() != 4627 + 4627 + 3 * CHANNEL_ROW || !matches(&binding) {
            return None;
        }
        let start = 4627 + 4627 + index * CHANNEL_ROW;
        let key: [u8; 2592] = rest.get(start..start + 2592)?.try_into().ok()?;
        (channel_commitment(&key) == expected).then_some(key)
    }

    /// Decode only the bounded proposal extent. Authentication and canonical
    /// derivation are performed before a KEY06 binding can be accepted.
    pub fn schedule_proposal(payload: &[u8]) -> Result<Option<DefaultScheduleProposal>, &'static str> {
        if !payload.starts_with(SCHEDULE_TAG) { return Ok(None); }
        if payload.len() != SCHEDULE_PAYLOAD_LEN { return Err("invalid default schedule TB1 binding length"); }
        let start = SCHEDULE_TAG.len() + BODY_LEN;
        borsh::from_slice(&payload[start..start + PROPOSAL_BYTES])
            .map(Some).map_err(|_| "invalid default successor proposal")
    }

    /// A local signer uses its authenticated source state. Native inclusion can
    /// supply the historical source after checking its selected ancestry.
    pub fn verify_at(params: &Params, payload: &[u8], state: &PalwChainStateV2, network: Hash64,
        daa: u64) -> Result<VerifiedCommonDutyKeys, &'static str> {
        Self::verify_at_with_source(params, payload, state, network, daa, Some(state))
    }

    pub fn verify_at_with_source(params: &Params, payload: &[u8], state: &PalwChainStateV2, network: Hash64,
        daa: u64, source: Option<&PalwChainStateV2>) -> Result<VerifiedCommonDutyKeys, &'static str> {
        if let Some(proposal) = Self::schedule_proposal(payload)? {
            let binding: Self = borsh::from_slice(&payload[8..8 + BODY_LEN]).map_err(|_| "invalid default schedule duty keys")?;
            binding.check_selection(state, network, daa)?;
            let terms = super::split_contract::proposal_signing_terms(params, state, binding.assignment, daa, &proposal, source)
                .map_err(|_| "TB1KEY06 requires its authenticated default derivation and feasible current capacity")?;
            return Self::verify_contract(payload, state, network, daa, BindingConsent::Schedule(terms));
        }
        if is_binding(payload) {
            if payload.len() != PAYLOAD_LEN { return Err("invalid legacy TB1 binding length"); }
            let binding: Self = borsh::from_slice(&payload[8..8 + BODY_LEN]).map_err(|_| "invalid legacy duty keys")?;
            if super::split_contract::default_schedule::required_for_assignment(params, state, binding.assignment, daa)
                .map_err(|_| "invalid adopted successor history")? {
                return Err("adopted successor cannot downgrade its default schedule consent");
            }
        }
        if payload.starts_with(EVENT_TAG) {
            if payload.len() != PAYLOAD_LEN { return Err("invalid event TB1 binding length"); }
            let body: Self = borsh::from_slice(&payload[8..8+BODY_LEN]).map_err(|_| "invalid event duty keys")?;
            let terms = super::split_contract::event_signing_terms(params,state,body.assignment,daa)
                .map_err(|_| "new TB1 event binding requires an unsigned isolated successor")?;
            return Self::verify_contract(payload,state,network,daa,BindingConsent::Event(terms));
        }
        if !payload.starts_with(SPLIT_TAG) {
            return Self::verify_payload(payload, state, network, daa);
        }
        if payload.len() != PAYLOAD_LEN { return Err("invalid split TB1 binding length"); }
        let body = &payload[SPLIT_TAG.len()..SPLIT_TAG.len()+BODY_LEN];
        let binding: Self = borsh::from_slice(body).map_err(|_| "invalid TB1 duty key fields")?;
        let terms = super::split_contract::signing_terms(params, state, binding.assignment, daa)
            .map_err(|_| "no eligible new selected TB1 split contract")?;
        Self::verify_contract(payload, state, network, daa, BindingConsent::Split(terms))
    }

    pub fn verify_payload(
        payload: &[u8],
        state: &PalwChainStateV2,
        network: Hash64,
        daa: u64,
    ) -> Result<VerifiedCommonDutyKeys, &'static str> {
        Self::verify_contract(payload, state, network, daa, BindingConsent::Original)
    }

    fn verify_contract(payload: &[u8], state: &PalwChainStateV2, network: Hash64, daa: u64,
        consent: BindingConsent) -> Result<VerifiedCommonDutyKeys, &'static str> {
        let (body, rest) = payload.strip_prefix(consent.tag()).and_then(|p| p.split_first_chunk::<BODY_LEN>()).ok_or("short TB1 key binding")?;
        let (opening, rest) = if matches!(consent, BindingConsent::Schedule(_)) {
            let (encoded, rest) = rest.split_first_chunk::<PROPOSAL_BYTES>()
                .ok_or("short selected successor opening")?;
            (Some(borsh::from_slice(encoded).map_err(|_| "invalid selected successor opening")?), rest)
        } else { (None, rest) };
        let (possession, rest) = rest.split_first_chunk::<4627>().ok_or("short TB1 key possession")?;
        let (owner_sig, channels) = rest.split_first_chunk::<4627>().ok_or("invalid TB1 owner signature length")?;
        if channels.len() != 3 * CHANNEL_ROW {
            return Err("invalid TB1 channel proofs length");
        }
        let binding: Self = borsh::from_slice(body).map_err(|_| "invalid TB1 duty key fields")?;
        binding.check_selection(state, network, daa)?;
        if !matches!(consent,BindingConsent::Event(_) | BindingConsent::Schedule(_)) && state.tb1_has_event_consent(binding.assignment)
            .map_err(|_|"invalid selected TB1 consent history")? {return Err("original binding conflicts with event enrollment");}
        let bond = state.bond(&binding.bond).ok_or("missing selected common bond")?;
        if bond.operator_id != binding.operator {
            return Err("TB1 operator differs from selected bond");
        }
        binding.verify_key_signatures(body, consent, &bond.pubkey, owner_sig, possession)?;
        binding.verify_channels(body, channels)?;
        Ok(VerifiedCommonDutyKeys(binding, consent, opening))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::TransactionOutpoint;
    #[test]
    fn cold_channel_openings_bind_all_four_holders_and_only_their_selected_purposes() {
        use crate::palw_tb1::rebootstrap::RecoveryPurpose;
        let id = Hash64::from_u64_word;
        for seat in 0u8..4 {
            let keys = [1, 2, 3].map(|n| [seat * 3 + n; 2592]);
            let binding = CommonDutyKeyBinding {
                network: id(1), assignment: id(2), operator: id(3),
                bond: PalwBondKeyV2(TransactionOutpoint::new(id(4), seat.into())),
                seat, signing_key: [seat + 1; 2592], channels: keys.each_ref().map(channel_commitment),
            };
            for tag in [TAG, SPLIT_TAG, EVENT_TAG, SCHEDULE_TAG] {
                let mut payload = tag.to_vec();
                payload.extend(borsh::to_vec(&binding).unwrap());
                if tag == SCHEDULE_TAG { payload.resize(payload.len() + PROPOSAL_BYTES, 0); }
                payload.resize(payload.len() + 2 * 4627, 0);
                for key in &keys {
                    payload.extend_from_slice(key);
                    payload.resize(payload.len() + CHANNEL_ROW - key.len(), 0);
                }
                for purpose in RecoveryPurpose::ORDERED {
                    let index = purpose.ordinal() as usize;
                    let open = |data: &[u8], key: &[u8; 2592], channels: &[Hash64]| {
                        CommonDutyKeyBinding::open_role_channel(data, binding.assignment, seat, purpose, key, channels)
                    };
                    let signer = &binding.signing_key;
                    assert_eq!(open(&payload, signer, &binding.channels), Some(keys[index]));
                    assert_eq!(open(&payload, signer, &binding.channels[..2]), (index < 2).then_some(keys[index]));
                    assert_eq!(open(&payload, &[99; 2592], &binding.channels), None);
                    let mut changed = binding.channels;
                    changed[(index + 1) % 3] = id(999);
                    assert_eq!(open(&payload, signer, &changed), None);
                    assert_eq!(open(&payload[1..], signer, &binding.channels), None);
                }
                // A Testnet12 incident packet is not a T13 KEY registration.
                payload[..TAG.len()].copy_from_slice(b"T12XKP01");
                assert!(CommonDutyKeyBinding::open_role_channel(&payload, binding.assignment, seat,
                    RecoveryPurpose::ORDERED[0], &binding.signing_key, &binding.channels).is_none());
            }
        }
    }

    #[test]
    fn owner_and_operational_signatures_cover_assignment_and_all_purposes() {
        let id = Hash64::from_u64_word;
        let owner = ml_dsa_87::generate_key_pair([1; 32]);
        let operational = ml_dsa_87::generate_key_pair([2; 32]);
        let binding = CommonDutyKeyBinding {
            network: id(1),
            assignment: id(2),
            operator: id(3),
            seat: 1,
            bond: PalwBondKeyV2(TransactionOutpoint::new(id(4), 0)),
            signing_key: operational.verification_key.as_slice().try_into().unwrap(),
            channels: [id(5), id(6), id(7)],
        };
        let body: [u8; BODY_LEN] = borsh::to_vec(&binding).unwrap().try_into().unwrap();
        let authorization = ml_dsa_87::sign(&owner.signing_key, &body, OWNER_DOMAIN, [0; 32]).unwrap();
        let possession = ml_dsa_87::sign(&operational.signing_key, &body, POSSESSION_DOMAIN, [0; 32]).unwrap();
        let validate = |body: &[u8; BODY_LEN], sig: &[u8]| {
            binding.verify_key_signatures(body, BindingConsent::Original, owner.verification_key.as_slice(), sig, possession.as_slice().try_into().unwrap())
        };
        assert!(validate(&body, authorization.as_slice()).is_ok());
        for offset in [0, 64, 128, 192, 260, 261, BODY_LEN - 192, BODY_LEN - 128, BODY_LEN - 64] {
            let mut changed = body;
            changed[offset] ^= 1;
            let owner_only = ml_dsa_87::sign(&owner.signing_key, &changed, OWNER_DOMAIN, [0; 32]).unwrap();
            assert!(validate(&changed, authorization.as_slice()).is_err());
            assert!(validate(&changed, owner_only.as_slice()).is_err());
        }
        let split = BindingConsent::Split(id(8));
        let split_body = split.message(&body);
        let split_owner = ml_dsa_87::sign(&owner.signing_key, &split_body, split.owner_domain(), [0; 32]).unwrap();
        let split_worker = ml_dsa_87::sign(&operational.signing_key, &split_body, split.worker_domain(), [0; 32]).unwrap();
        let verify = |consent, owner_sig: &[u8], worker_sig: &[u8]| {
            binding.verify_key_signatures(&body, consent, owner.verification_key.as_slice(), owner_sig, worker_sig.try_into().unwrap())
        };
        assert!(verify(split, split_owner.as_slice(), split_worker.as_slice()).is_ok());
        assert!(verify(BindingConsent::Split(id(9)), split_owner.as_slice(), split_worker.as_slice()).is_err());
        assert!(verify(split, authorization.as_slice(), split_worker.as_slice()).is_err());
        assert!(verify(split, split_owner.as_slice(), possession.as_slice()).is_err());
        assert!(verify(BindingConsent::Original, split_owner.as_slice(), split_worker.as_slice()).is_err());
        let selected = BindingConsent::Schedule(id(8));
        let schedule_body = selected.message(&body);
        let schedule_owner = ml_dsa_87::sign(&owner.signing_key, &schedule_body, selected.owner_domain(), [0; 32]).unwrap();
        let schedule_worker = ml_dsa_87::sign(&operational.signing_key, &schedule_body, selected.worker_domain(), [0; 32]).unwrap();
        assert!(verify(selected, schedule_owner.as_slice(), schedule_worker.as_slice()).is_ok());
        assert!(verify(BindingConsent::Schedule(id(9)), schedule_owner.as_slice(), schedule_worker.as_slice()).is_err());
        for prior in [BindingConsent::Original, split, BindingConsent::Event(id(8))] {
            assert!(verify(prior, schedule_owner.as_slice(), schedule_worker.as_slice()).is_err());
        }
        assert!(verify(selected, split_owner.as_slice(), split_worker.as_slice()).is_err());
        let keys = [11, 12, 13].map(|s| ml_dsa_87::generate_key_pair([s; 32]));
        let binding = CommonDutyKeyBinding {
            channels: keys.each_ref().map(|kp| channel_commitment(kp.verification_key.as_slice().try_into().unwrap())),
            ..binding
        };
        let body: [u8; BODY_LEN] = borsh::to_vec(&binding).unwrap().try_into().unwrap();
        let mut rows = Vec::new();
        for (key, context) in keys.iter().zip(CHANNEL_DOMAINS) {
            rows.extend(key.verification_key.as_slice());
            rows.extend(ml_dsa_87::sign(&key.signing_key, &body, context, [0; 32]).unwrap().as_slice());
        }
        assert!(binding.verify_channels(&body, &rows).is_ok());
        let operational_proof = ml_dsa_87::sign(&operational.signing_key, &body, POSSESSION_DOMAIN, [0; 32]).unwrap();
        let operational_proof = operational_proof.as_slice().try_into().unwrap();
        assert_eq!(CommonDutyKeyBinding::verify_possessions(&body, operational_proof, &rows).unwrap(), binding);
        assert!(CommonDutyKeyBinding::verify_possessions(&body, operational_proof, &rows[..rows.len() - 1]).is_err());
        assert!(CommonDutyKeyBinding::verify_possessions(&body, &[0; 4627], &rows).is_err());
        let mut payload = [TAG.as_slice(), body.as_slice(), &[0; 4627 + 4627], rows.as_slice()].concat();
        assert_eq!(payload.len(), PAYLOAD_LEN);
        for purpose in super::super::rebootstrap::RecoveryPurpose::ORDERED {
            let index = purpose.ordinal() as usize;
            let open = |payload: &[u8], assignment, seat, digest| CommonDutyKeyBinding::open_selected_channel(
                payload, assignment, seat, purpose, digest);
            let digest = binding.channels[index];
            assert_eq!(open(&payload, binding.assignment, binding.seat, digest).unwrap().as_slice(),
                keys[index].verification_key.as_slice());
            payload[..TAG.len()].copy_from_slice(SPLIT_TAG);
            assert_eq!(open(&payload, binding.assignment, binding.seat, digest).unwrap().as_slice(), keys[index].verification_key.as_slice());
            payload[..TAG.len()].copy_from_slice(TAG);
            assert!(open(&payload, id(100), binding.seat, digest).is_none());
            assert!(open(&payload, binding.assignment, 2, digest).is_none());
            assert!(open(&payload, binding.assignment, binding.seat, binding.channels[(index + 1) % 3]).is_none());
            assert!(open(&payload[..payload.len() - 1], binding.assignment, binding.seat, digest).is_none());
            let start = TAG.len() + BODY_LEN + 4627 + 4627 + index * CHANNEL_ROW;
            payload[start] ^= 1;
            assert!(open(&payload, binding.assignment, binding.seat, digest).is_none());
            payload[start] ^= 1;
        }
        let selected_payload = [
            SCHEDULE_TAG.as_slice(), body.as_slice(),
            &[0; PROPOSAL_BYTES],
            &[0; 4627 + 4627], rows.as_slice(),
        ].concat();
        assert!(is_binding(&selected_payload));
        assert_eq!(selected_payload.len(), SCHEDULE_PAYLOAD_LEN);
        for purpose in super::super::rebootstrap::RecoveryPurpose::ORDERED {
            let index = purpose.ordinal() as usize;
            assert_eq!(CommonDutyKeyBinding::open_selected_channel(
                &selected_payload, binding.assignment, binding.seat, purpose, binding.channels[index],
            ).unwrap().as_slice(), keys[index].verification_key.as_slice());
            assert!(CommonDutyKeyBinding::open_selected_channel(
                &selected_payload[..selected_payload.len() - 1], binding.assignment, binding.seat, purpose, binding.channels[index],
            ).is_none());
        }
        rows.rotate_left(CHANNEL_ROW);
        assert!(binding.verify_channels(&body, &rows).is_err());
        rows.rotate_right(CHANNEL_ROW);
        rows[2592] ^= 1;
        assert!(binding.verify_channels(&body, &rows).is_err());
    }
}
