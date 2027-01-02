//! Offline certificate verification for the one testnet-12 recovery generation.
//! Applying a certificate additionally requires native anchor, expiry, ordinary
//! successor and consumption checks on the selected branch.
use super::{bootstrap::Tb1BootstrapPlan, signatures};
use crate::{
    Hash, Hash64,
    config::{genesis::PALW_T12_GENESIS, params::Params},
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use sha3::{Digest, Sha3_512};

const CARRIER: &[u8; 8] = b"TB1RCV01";
pub const DOMAIN: &[u8] = b"MISAKA/TB1/testnet12/rebootstrap/v1";

/// Public schedule in EXEC, PANEL, ROLE order. Each round has independent
/// VSS exchange, complaint, reveal, consistency, ready and freeze positions.
#[derive(Clone, Debug, BorshDeserialize, BorshSerialize)]
pub struct RecoveryRound {
    pub vss_and_freeze_blue: [u64; 6],
    pub release_from_daa: u64,
    pub deadline_exclusive_daa: u64,
    pub freeze_policy: Hash64,
}

impl RecoveryRound {
    /// ROLE freeze takes effect only at the signed close, before share release.
    pub fn accepts_role_freeze_at(&self, candidate_blue: u64, candidate_daa: u64) -> bool {
        candidate_blue == self.vss_and_freeze_blue[5] && candidate_daa < self.release_from_daa
    }
}

#[derive(Clone, BorshDeserialize, BorshSerialize)]
pub struct RecoveryPlan {
    pub suite: Hash64,
    pub roster: Hash64,
    pub rounds: [RecoveryRound; 3],
}

impl RecoveryPlan {
    pub(crate) fn commitments(&self) -> Result<(Hash64, Hash64), &'static str> {
        if self.suite == Hash64::default() || self.roster == Hash64::default() {
            return Err("missing recovery suite or roster");
        }
        for round in &self.rounds {
            if round.freeze_policy == Hash64::default()
                || round.release_from_daa >= round.deadline_exclusive_daa
                || round.vss_and_freeze_blue.windows(2).any(|w| w[0] >= w[1])
            {
                return Err("invalid recovery round schedule");
            }
        }
        // The downstream EXEC/PANEL verifier requires these two strict orders.
        let [exec, panel, _] = &self.rounds;
        if panel.freeze_policy != super::panel_reply_carrier::replay_policy_id(1) {
            return Err("successor PANEL must commit the G14 one-seat full-replay policy");
        }
        if exec.vss_and_freeze_blue[5] >= panel.vss_and_freeze_blue[5] || exec.release_from_daa >= panel.release_from_daa {
            return Err("PANEL must follow EXEC freeze and release opening");
        }
        // The joint PREPARED block reads both complete Ready cuts from
        // its selected parent and must precede the EXEC freeze block.
        let last_ready = exec.vss_and_freeze_blue[4].max(panel.vss_and_freeze_blue[4]);
        if exec.vss_and_freeze_blue[5].saturating_sub(last_ready) < 2 {
            return Err("no joint preparation block between both Ready cuts and EXEC freeze");
        }
        let hash = |domain: &[u8], bytes: Vec<u8>| {
            Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(bytes).finalize().into())
        };
        Ok((
            hash(b"MISAKA/TB1/testnet12/successor/v1", borsh::to_vec(self).map_err(|_| "invalid plan")?),
            hash(b"MISAKA/TB1/testnet12/rounds/v1", borsh::to_vec(&self.rounds).map_err(|_| "invalid rounds")?),
        ))
    }
}

/// Canonical Borsh field order. The ML-DSA context carries the wire version.
#[derive(Clone, BorshDeserialize, BorshSerialize)]
pub struct RecoveryStatement {
    pub genesis: Hash64,
    pub ruleset: Hash,
    pub predecessor: Hash64,
    pub generation: u64,
    pub stable_anchor: Hash64,
    pub successor: Hash64,
    pub rounds_commitment: Hash64,
    pub valid_from_daa: u64,
    pub deadline_exclusive_daa: u64,
}

/// Ordered initial VSS seats. The lease identifies the separate native duty
/// record for the owner, collateral, capacity and communication keys.
#[derive(Clone, BorshDeserialize, BorshSerialize)]
pub struct RecoveryHolder {
    pub lease: Hash64,
    pub key: [u8; 1952],
}

/// Terms of a single native holder lease. Each communication-key commitment
/// and control-capacity reservation is ordered EXEC, PANEL, ROLE.
#[derive(Clone, BorshDeserialize, BorshSerialize)]
pub struct HolderLease {
    pub funding: crate::palw_state_v2::PalwBondKeyV2,
    pub lot_index: u64,
    pub owner: Hash64,
    pub holder_key: [u8; 1952],
    pub communication_keys: [Hash64; 3],
    pub control_reservations: [Hash64; 3],
    pub amount_sompi: u64,
    pub from_daa: u64,
    pub until_exclusive_daa: u64,
}

impl HolderLease {
    pub fn matches_channel_key(&self, purpose: RecoveryPurpose, key: &libcrux_ml_dsa::ml_dsa_65::MLDSA65VerificationKey) -> bool {
        let digest =
            Sha3_512::new().chain_update(b"MISAKA/TB1/testnet12/holder-channel-key/v1").chain_update(key.as_slice()).finalize();
        self.communication_keys[purpose.ordinal() as usize].as_byte_slice() == digest.as_slice()
    }

    pub fn id(&self) -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/TB1/testnet12/holder-lease/v1")
                .chain_update(borsh::to_vec(self).expect("fixed holder lease"))
                .finalize()
                .into(),
        )
    }
}

/// The candidate block fixes which generation may create a new reservation
/// or authorize a new plan. Existing rounds keep their custody and release paths.
pub fn opens_dedicated_holder_obligation(payload: &[u8]) -> bool {
    payload.starts_with(b"TB1LSE01") || payload.starts_with(CARRIER)
}

/// Lease authorizations use the bond owner's registered key. The holder proves
/// possession separately when consenting to a particular successor statement.
pub fn registration_from_payload(
    payload: &[u8],
    ruleset: Hash,
    state: &crate::palw_state_v2::PalwChainStateV2,
    daa: u64,
) -> Option<HolderLease> {
    let (body, signature) = payload.strip_prefix(b"TB1LSE01")?.split_first_chunk::<2500>()?;
    if signature.len() != 4627 {
        return None;
    }
    let lease: HolderLease = borsh::from_slice(body).ok()?;
    let bond = state.bond(&lease.funding)?;
    if bond.operator_id != lease.owner
        || lease.lot_index == 0
        || lease.amount_sompi == 0
        || lease.from_daa >= lease.until_exclusive_daa
        || daa >= lease.until_exclusive_daa
        || lease.holder_key == [0; 1952]
        || [lease.communication_keys, lease.control_reservations]
            .iter()
            .any(|ids| ids.contains(&Hash64::default()) || ids[0] == ids[1] || ids[0] == ids[2] || ids[1] == ids[2])
    {
        return None;
    }
    let key = MLDSA87VerificationKey::new(bond.pubkey.as_slice().try_into().ok()?);
    let message = [PALW_T12_GENESIS.hash.as_byte_slice(), ruleset.as_bytes().as_slice(), body.as_slice()].concat();
    signatures::verify(&key, signature, &message, b"MISAKA/TB1/testnet12/holder-lease-owner/v1").then_some(lease)
}

pub const HOLDER_CONTEXT: &[u8] = b"MISAKA/TB1/testnet12/successor-holder/v1";
const ROSTER_DOMAIN: &[u8] = b"MISAKA/TB1/testnet12/successor-roster/v1";

pub fn open_holder_roster(encoded: &[u8; 8064], expected: Hash64) -> Result<[RecoveryHolder; 4], &'static str> {
    let root = Hash64::from_bytes(Sha3_512::new().chain_update(ROSTER_DOMAIN).chain_update(encoded).finalize().into());
    if root != expected {
        return Err("successor roster differs from authorized plan");
    }
    let holders: [RecoveryHolder; 4] = borsh::from_slice(encoded).map_err(|_| "invalid successor roster opening")?;
    for (slot, holder) in holders.iter().enumerate() {
        if holder.lease == Hash64::default()
            || holder.key == [0; 1952]
            || holders[..slot].iter().any(|prior| prior.key == holder.key || prior.lease == holder.lease)
        {
            return Err("invalid or duplicate successor seat");
        }
    }
    Ok(holders)
}

pub fn verify_holder_proofs(holders: &[RecoveryHolder; 4], proofs: &[u8; 13236], statement: &[u8; 376]) -> Result<(), &'static str> {
    use libcrux_ml_dsa::ml_dsa_65::{MLDSA65Signature, MLDSA65VerificationKey, portable};
    let mut message = [0u8; 377];
    message[..376].copy_from_slice(statement);
    for (slot, holder) in holders.iter().enumerate() {
        message[376] = slot as u8;
        let start = slot * 3309;
        let sig = MLDSA65Signature::new(proofs[start..start + 3309].try_into().map_err(|_| "invalid holder signature length")?);
        portable::verify(&MLDSA65VerificationKey::new(holder.key), &message, HOLDER_CONTEXT, &sig)
            .map_err(|_| "invalid successor holder proof of possession")?;
    }
    Ok(())
}

/// Retain the complete approved schedule so a pruned node can use it after a
/// restart. The singleton row represents generation one of the pinned original plan.
#[derive(Clone, BorshDeserialize, BorshSerialize)]
pub struct RecoveryReceipt {
    pub block: Hash64,
    pub parent: Hash64,
    pub statement: RecoveryStatement,
    pub plan: RecoveryPlan,
    pub holders: [RecoveryHolder; 4],
}

/// Domain of the first three VSS sessions authorized by a generation-one receipt.
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum RecoveryPurpose {
    Exec,
    Panel,
    Role,
}

impl RecoveryPurpose {
    pub const ORDERED: [Self; 3] = [Self::Exec, Self::Panel, Self::Role];

    pub fn name(self) -> &'static str {
        match self {
            Self::Exec => "EXEC",
            Self::Panel => "PANEL",
            Self::Role => "ROLE",
        }
    }

    pub fn ordinal(self) -> u64 {
        match self {
            Self::Exec => 0,
            Self::Panel => 1,
            Self::Role => 2,
        }
    }
}

impl RecoveryReceipt {
    /// Derive only from the authenticated schedule and network identity. Retransmission
    /// or re-inclusion of the same statement cannot create a second VSS session.
    pub fn round_ref(&self, purpose: RecoveryPurpose) -> Hash64 {
        let name = purpose.name().as_bytes();
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/TB1/testnet12/successor-round/v1")
                .chain_update(self.statement.genesis.as_bytes())
                .chain_update(self.statement.ruleset.as_bytes())
                .chain_update(self.plan.suite.as_bytes())
                .chain_update(self.statement.generation.to_le_bytes())
                .chain_update([name.len() as u8])
                .chain_update(name)
                .chain_update(purpose.ordinal().to_le_bytes())
                .chain_update(self.plan.roster.as_bytes())
                .chain_update(self.statement.successor.as_bytes())
                .finalize()
                .into(),
        )
    }

    /// The preparation must use both authorized purpose schedules on this branch.
    pub fn matches_paid_rounds(&self, rounds: &super::qualification::QualifiedExecPanel, exec_policy: &[u8; 64]) -> bool {
        use super::freeze::Tb1MiningPurpose;
        if self.plan.rounds[0].freeze_policy.as_bytes() != *exec_policy
            || self.plan.rounds[1].freeze_policy != super::panel_reply_carrier::replay_policy_id(1)
        {
            return false;
        }
        [rounds.exec(), rounds.panel()]
            .into_iter()
            .zip([Tb1MiningPurpose::Exec, Tb1MiningPurpose::Panel])
            .zip(&self.plan.rounds)
            .enumerate()
            .all(|(ordinal, ((round, purpose), schedule))| {
                round.purpose == purpose
                    && round.role_epoch == self.statement.generation
                    && round.logical_round == ordinal as u64
                    && round.roster_root == self.plan.roster.as_bytes()
                    && round.schedule_id == self.statement.successor.as_bytes()
                    && round.close_blue_score == schedule.vss_and_freeze_blue[5]
                    && round.release_from_daa == schedule.release_from_daa
                    && round.deadline_exclusive_daa == schedule.deadline_exclusive_daa
            })
    }
}

use crate::palw_native_resource_v1::wire::wire_struct;
wire_struct!(RecoveryRound; [u64; 6], u64, u64, Hash64);
wire_struct!(RecoveryPlan; Hash64, Hash64, [RecoveryRound; 3]);
wire_struct!(RecoveryStatement; Hash64, Hash, Hash64, u64, Hash64, Hash64, Hash64, u64, u64);
wire_struct!(HolderLease; crate::palw_state_v2::PalwBondKeyV2, u64, Hash64, [u8; 1952], [Hash64; 3], [Hash64; 3], u64, u64, u64);
wire_struct!(RecoveryHolder; Hash64, [u8; 1952]);
wire_struct!(RecoveryReceipt; Hash64, Hash64, RecoveryStatement, RecoveryPlan, [RecoveryHolder; 4]);

impl RecoveryStatement {
    /// Fingerprint displayed in the independent operator review.
    pub fn review_digest(&self) -> std::io::Result<Hash64> {
        Ok(Hash64::from_bytes(Sha3_512::digest(borsh::to_vec(self)?).into()))
    }

    pub fn validate_request(&self, plan: &Tb1BootstrapPlan, successor_plan: &RecoveryPlan, ruleset: Hash) -> Result<(), &'static str> {
        let (successor, rounds) = successor_plan.commitments()?;
        if self.genesis != PALW_T12_GENESIS.hash
            || self.ruleset != ruleset
            || self.generation != 1
            || self.predecessor != Params::palw_t12_public_tb1_plan_id_v1()
            || plan.id() != self.predecessor
            || self.stable_anchor == Hash64::default()
            || self.successor != successor
            || self.successor == self.predecessor
            || self.rounds_commitment != rounds
            || self.valid_from_daa >= self.deadline_exclusive_daa
        {
            return Err("invalid testnet-12 recovery statement");
        }
        if self.valid_from_daa < plan.rounds[0][1] {
            return Err("recovery opens before original preparation expires");
        }
        Ok(())
    }

    pub fn verify_certificate(
        &self,
        plan: &Tb1BootstrapPlan,
        successor_plan: &RecoveryPlan,
        ruleset: Hash,
        signatures: &[(u8, &[u8])],
    ) -> Result<(), &'static str> {
        self.validate_request(plan, successor_plan, ruleset)?;
        let message = borsh::to_vec(self).map_err(|_| "invalid recovery statement encoding")?;
        verify_roster(&plan.holder_keys, &message, signatures)
    }
}

/// Only one certificate can request this generation in a block. The caller
/// resolves the stable anchor and the consumed generation on its selected DAG.
pub fn certificate_from_block(
    block: &crate::block::Block,
    ruleset: Hash,
) -> Result<Option<(RecoveryStatement, RecoveryPlan, [RecoveryHolder; 4])>, &'static str> {
    let mut requests = block
        .transactions
        .iter()
        .filter(|tx| tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(CARRIER));
    let Some(tx) = requests.next() else { return Ok(None) };
    if requests.next().is_some() {
        return Err("multiple recovery certificates in block");
    }
    read_recovery_certificate(&tx.payload, ruleset, block.header.daa_score).map(Some)
}

/// Shared fixed-width prefix of a detached signing request and a TB1RCV01 carrier.
pub struct RecoveryRequest<'a> {
    pub body: &'a [u8; 376],
    pub statement: RecoveryStatement,
    pub plan: RecoveryPlan,
    pub original: Tb1BootstrapPlan,
    pub roster: [RecoveryHolder; 4],
}

impl<'a> RecoveryRequest<'a> {
    pub fn open(bytes: &'a [u8], ruleset: Hash) -> Result<(Self, &'a [u8]), &'static str> {
        let (body, bytes) = bytes.split_first_chunk::<376>().ok_or("missing recovery statement")?;
        let (plan, bytes) = bytes.split_first_chunk::<512>().ok_or("missing successor plan")?;
        let (original, bytes) = bytes.split_first_chunk::<10520>().ok_or("missing original plan")?;
        let (opening, rest) = bytes.split_first_chunk::<8064>().ok_or("missing successor roster")?;
        let statement: RecoveryStatement = borsh::from_slice(body).map_err(|_| "invalid recovery statement")?;
        let plan: RecoveryPlan = borsh::from_slice(plan).map_err(|_| "invalid successor plan")?;
        let original = borsh::from_slice(original).map_err(|_| "invalid original plan")?;
        statement.validate_request(&original, &plan, ruleset)?;
        let roster = open_holder_roster(opening, plan.roster)?;
        Ok((Self { body, statement, plan, original, roster }, rest))
    }
}

/// Decode a lifecycle payload only after the caller has selected the recovery
/// rules for this chain. The returned plan still needs parent-state checks.
pub fn read_recovery_certificate(
    payload: &[u8],
    ruleset: Hash,
    inclusion_daa: u64,
) -> Result<(RecoveryStatement, RecoveryPlan, [RecoveryHolder; 4]), &'static str> {
    const SEAT_ROW: usize = 1 + 4627;
    let bytes = payload.strip_prefix(CARRIER.as_slice()).ok_or("invalid recovery carrier tag")?;
    // Reject an improperly sized vote list before hashing plans or checking signatures.
    const PREFIX_LEN: usize = 376 + 512 + 10520 + 8064 + 13236;
    if !matches!(bytes.len().checked_sub(PREFIX_LEN), Some(n) if n == 3 * SEAT_ROW || n == 4 * SEAT_ROW) {
        return Err("invalid recovery carrier length");
    }
    let (request, rest) = RecoveryRequest::open(bytes, ruleset)?;
    let (proofs, votes) = rest.split_first_chunk::<13236>().ok_or("missing holder proofs")?;
    if !(request.statement.valid_from_daa..request.statement.deadline_exclusive_daa).contains(&inclusion_daa) {
        return Err("recovery certificate outside acceptance interval");
    }
    let votes: Vec<_> = votes.chunks_exact(SEAT_ROW).map(|row| (row[0], &row[1..])).collect();
    verify_roster(&request.original.holder_keys, request.body, &votes)?;
    verify_holder_proofs(&request.roster, proofs, request.body)?;
    Ok((request.statement, request.plan, request.roster))
}

fn verify_roster(keys: &[[u8; 2592]; 4], message: &[u8], votes: &[(u8, &[u8])]) -> Result<(), &'static str> {
    if !(3..=4).contains(&votes.len()) || votes.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
        return Err("expected three or four distinct ordered recovery seats");
    }
    for &(seat, signature) in votes {
        let key = keys.get(usize::from(seat)).ok_or("invalid recovery seat")?;
        if !signatures::verify(&MLDSA87VerificationKey::new(*key), signature, message, DOMAIN) {
            return Err("invalid recovery signature");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_freeze_accepts_only_the_signed_close_before_release() {
        let role = RecoveryRound {
            vss_and_freeze_blue: [3694, 3742, 3766, 3790, 3814, 3852],
            release_from_daa: 1937,
            deadline_exclusive_daa: 1969,
            freeze_policy: Hash64::default(),
        };
        assert!(!role.accepts_role_freeze_at(3815, 1907));
        assert!(!role.accepts_role_freeze_at(3851, 1925));
        assert!(role.accepts_role_freeze_at(3852, 1925));
        assert!(!role.accepts_role_freeze_at(3853, 1925));
        assert!(!role.accepts_role_freeze_at(3852, 1937));
    }
    use libcrux_ml_dsa::ml_dsa_87::{generate_key_pair, sign};

    #[test]
    fn review_tool_and_native_sign_the_same_bytes() {
        use sha3::{Digest, Sha3_512};
        let request = RecoveryStatement {
            genesis: PALW_T12_GENESIS.hash,
            ruleset: Hash::from_bytes([0x11; 32]),
            predecessor: Params::palw_t12_public_tb1_plan_id_v1(),
            generation: 1,
            stable_anchor: Hash64::from_bytes([0x22; 64]),
            successor: Hash64::from_bytes([0x33; 64]),
            rounds_commitment: Hash64::from_bytes([0x44; 64]),
            valid_from_daa: 10,
            deadline_exclusive_daa: 20,
        };
        let bytes = borsh::to_vec(&request).unwrap();
        assert_eq!(bytes.len(), 376);
        let digest = Hash64::from_bytes(Sha3_512::digest(bytes).into());
        assert_eq!(
            digest.to_string(),
            "9a1e7b6b6ada76710ef031cfd909c34ba3622a58aec1b38cda06170170fb14f9423986aabd2fdccd590f74cda3b47b67a663cc29442733623e80e7b45e069f2d"
        );
    }

    #[test]
    fn quorum_binds_distinct_seats_statement_and_recovery_domain() {
        let keys = [1, 2, 3, 4].map(|i| generate_key_pair([i; 32]));
        let public = std::array::from_fn(|i| *keys[i].verification_key.as_ref());
        let message = b"test successor";
        let sigs = keys.each_ref().map(|k| sign(&k.signing_key, message, DOMAIN, [1; 32]).unwrap());
        let votes: [(u8, &[u8]); 4] = std::array::from_fn(|i| (i as u8, sigs[i].as_ref().as_slice()));
        assert!(verify_roster(&public, message, &votes[..3]).is_ok());
        assert!(verify_roster(&public, message, &votes).is_ok());
        assert!(verify_roster(&public, message, &votes[..2]).is_err());
        assert!(verify_roster(&public, message, &[votes[0], votes[0], votes[2]]).is_err());
        assert!(verify_roster(&public, b"other", &votes[..3]).is_err());
        let other = sign(&keys[2].signing_key, message, signatures::READY_CONTEXT, [2; 32]).unwrap();
        assert!(verify_roster(&public, message, &[votes[0], votes[1], (2, other.as_ref())]).is_err());
    }
}
