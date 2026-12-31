//! A selected PANEL seat can raise a timely notice while preparing a local
//! refutation. The notice holds the Original; only the Court judges it.
use super::{
    panel_reply_carrier::{PanelReplayDuty, actor_id},
    qf1_original_carrier::qf1_marker,
    qf1_terminal_carrier::Qf1TerminalRelation,
    release_batch_carrier::SIGNATURE_BYTES,
    signatures,
};
use crate::{Hash64, block::Block, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

pub const TAG: &[u8; 8] = b"TB1MIS01";
pub const PANEL_MISMATCH_DOMAIN: &[u8] = b"MISAKA/private/TB1/QF1/panel-mismatch/v1";

pub fn panel_mismatch_message(duty: &PanelReplayDuty, actor: Hash64, relation: Qf1TerminalRelation, observation: Hash64) -> [u8; 64] {
    Sha3_512::new()
        .chain_update(PANEL_MISMATCH_DOMAIN)
        .chain_update(duty.chain)
        .chain_update(duty.original.as_bytes())
        .chain_update(duty.original_block.as_bytes())
        .chain_update(duty.certificate.as_bytes())
        .chain_update(duty.deadline.to_be_bytes())
        .chain_update(duty.duty)
        .chain_update(actor.as_bytes())
        .chain_update([relation.code()])
        .chain_update(observation.as_bytes())
        .finalize()
        .into()
}

pub fn encode_panel_mismatch(
    key: &MLDSA87VerificationKey,
    relation: Qf1TerminalRelation,
    observation: Hash64,
    signature: &MLDSA87Signature,
) -> Vec<u8> {
    [TAG.as_slice(), &[relation.code()], observation.as_byte_slice(), key.as_slice(), signature.as_slice()].concat()
}

#[derive(Clone)]
pub struct PublishedPanelMismatch {
    pub(crate) block: Hash64,
    pub(crate) parent: Hash64,
    pub(crate) original: Hash64,
    pub(crate) deadline: u64,
    pub(crate) relation: Qf1TerminalRelation,
}

impl PublishedPanelMismatch {
    pub fn verify(duty: &PanelReplayDuty, parent: Hash64, candidate: &Block) -> Option<Self> {
        let (relation, message) = Self::signed_notice(duty, parent, candidate)?;
        (qf1_marker(candidate) == Some(message)).then(|| Self {
            block: candidate.hash(),
            parent,
            original: duty.original,
            deadline: duty.deadline,
            relation,
        })
    }

    pub(crate) fn signed_notice(duty: &PanelReplayDuty, parent: Hash64, candidate: &Block) -> Option<(Qf1TerminalRelation, [u8; 64])> {
        if !candidate.header.direct_parents().contains(&parent) {
            return None;
        }
        Self::check_notice_group(duty, &candidate.transactions, candidate.header.daa_score)
    }

    /// Validate the signed notice before relay, or before checking its mined marker.
    pub fn check_notice_group(
        duty: &PanelReplayDuty,
        transactions: &[crate::tx::Transaction],
        daa: u64,
    ) -> Option<(Qf1TerminalRelation, [u8; 64])> {
        if daa >= duty.deadline {
            return None;
        }
        let mut carriers = transactions.iter().filter_map(|tx| {
            (tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).then_some(())?;
            tx.payload.strip_prefix(TAG)
        });
        let (&relation, fields) = carriers.next()?.split_first()?;
        let relation = Qf1TerminalRelation::from_code(relation)?;
        if !relation.allows_mismatch_notice() {
            return None;
        }
        let (observation, fields) = fields.split_first_chunk::<64>()?;
        let observation = Hash64::from_bytes(*observation);
        let (key, signature) = fields.split_first_chunk::<{ crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN }>()?;
        if signature.len() != SIGNATURE_BYTES || carriers.next().is_some() || observation == Hash64::default() {
            return None;
        }
        let key = MLDSA87VerificationKey::new(*key);
        let actor = actor_id(&key);
        if !duty.selected.contains(&actor) {
            return None;
        }
        let message = panel_mismatch_message(duty, actor, relation, observation);
        if !signatures::verify(&key, signature, &message, PANEL_MISMATCH_DOMAIN) {
            return None;
        }
        Some((relation, message))
    }
}
