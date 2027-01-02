//! Signed PANEL replies in a lifecycle transaction. The caller supplies the
//! draw's seat count and verifies the selected duty and its block commitment.
use crate::{
    Hash64,
    api::ConsensusApi,
    block::Block,
    palw_panel_v2::{
        PALW_DRAW_WEIGHT_MAX_MSK_V1, palw_draw_key_cmp_v1, palw_draw_neg_log2_q64_v1, palw_draw_ticket_u64_v1,
        palw_panel_stake_ticket_v1,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};
use std::io;

use super::{
    freeze::Tb1MiningClosure, publication::VerifiedTb1Publication, qf1_original_carrier::qf1_marker, releases::Tb1BeaconSeed,
};

pub const TAG: &[u8; 8] = b"TB1RPL01";
pub const PANEL_REPLY_KEY_BYTES: usize = crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN;
pub const PANEL_REPLY_SIGNATURE_BYTES: usize = crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;
const REPLY_BYTES: usize = PANEL_REPLY_KEY_BYTES + PANEL_REPLY_SIGNATURE_BYTES;
pub const REPLAY_SIGNATURE_DOMAIN: &[u8] = b"MISAKA/private/TB1/QF1/complete-replay/v1";

/// Operator-local terms from a completed one-seat replay. Native template
/// admission derives the marker independently from the selected duty and reply.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct G14PacketTerms {
    pub claim: Hash64,
    pub marker: Hash64,
    pub deadline_exclusive: u64,
}

impl G14PacketTerms {
    pub fn check_group(&self, txs: &[crate::tx::Transaction]) -> io::Result<()> {
        let [reply, reference] = txs else {
            return Err(invalid("expected a G14 reply and its job reference"));
        };
        if reply.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || reference.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || decode_panel_replies(&reply.payload, 1).is_err()
            || !crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference::decode(&reference.payload)
                .is_ok_and(|job| job.claim == self.claim)
            || self.deadline_exclusive == 0
            || self.marker == Hash64::default()
        {
            return Err(invalid("G14 packet differs from the replay or claim"));
        }
        Ok(())
    }
}

pub fn actor_id(key: &MLDSA87VerificationKey) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new().chain_update(b"MISAKA/private/TB1/PANEL/actor/v1").chain_update(key.as_slice()).finalize().into(),
    )
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub fn replay_message(duty: &[u8; 64], actor: Hash64) -> [u8; 64] {
    Sha3_512::new().chain_update(duty).chain_update(actor.as_bytes()).finalize().into()
}

pub fn replay_policy_id(seats: u32) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/private/TB1/PANEL/stake-ticket/full-replay/v1")
            .chain_update(seats.to_be_bytes())
            .finalize()
            .into(),
    )
}

/// Inputs from the authenticated PANEL cut. The owner resolves the eligible
/// Original and the roster committed by the close before constructing this view.
pub struct PanelReplayCut<'a> {
    pub closure: &'a Tb1MiningClosure,
    pub close: Hash64,
    pub freeze_id: [u8; 64],
    pub original: Hash64,
    pub original_block: Hash64,
    pub deadline: u64,
    pub candidates: &'a [(Hash64, u64)],
    pub seats: u32,
}

impl PanelReplayCut<'_> {
    pub fn draw_for_candidate(&self, publication: &VerifiedTb1Publication) -> io::Result<PanelReplayDuty> {
        let (certificate, seed) = publication.panel_seed(self.close, self.closure, self.freeze_id)?;
        self.draw(certificate, seed)
    }

    /// Draw from a seed already checked by the branch publication reader.
    pub fn draw(&self, certificate: Hash64, seed: Tb1BeaconSeed) -> io::Result<PanelReplayDuty> {
        self.draw_with_capital(certificate, seed, false)
    }

    pub(super) fn draw_with_capital(&self, certificate: Hash64, seed: Tb1BeaconSeed, full_width: bool) -> io::Result<PanelReplayDuty> {
        let seats = self.seats as usize;
        if seats == 0
            || seats > self.candidates.len()
            || replay_policy_id(self.seats).as_bytes() != self.closure.policy_root
            || self.candidates.iter().any(|(_, weight)| *weight == 0 || (!full_width && *weight > PALW_DRAW_WEIGHT_MAX_MSK_V1))
            || self.candidates.windows(2).any(|pair| pair[0].0 >= pair[1].0)
        {
            return Err(invalid("different PANEL policy or population"));
        }
        let anchor = Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/private/TB1/PANEL/draw-anchor/v1")
                .chain_update(self.freeze_id)
                .chain_update(seed.as_bytes())
                .finalize()
                .into(),
        );
        let tickets = self.candidates.iter().map(|(id, weight)| {
            let ticket = palw_panel_stake_ticket_v1(anchor, &self.original, id);
            (palw_draw_neg_log2_q64_v1(palw_draw_ticket_u64_v1(&ticket)), *weight, *id)
        });
        let compare = |a: &(u128, u64, Hash64), b: &(u128, u64, Hash64)| {
            if !full_width {
                return palw_draw_key_cmp_v1(a.0, a.1, &a.2, b.0, b.1, &b.2);
            }
            // Compare exact positive ratios without overflowing a 128-bit cross product.
            // Each integer remainder is smaller than its u64 divisor.
            let (wa, wb) = (u128::from(a.1), u128::from(b.1));
            (a.0 / wa).cmp(&(b.0 / wb)).then_with(|| ((a.0 % wa) * wb).cmp(&((b.0 % wb) * wa))).then_with(|| a.2.cmp(&b.2))
        };
        // Actor IDs are unique and break ratio ties, so the minimum is
        // exactly the first entry of the historical full ranking.
        let selected = if seats == 1 {
            vec![tickets.min_by(compare).expect("validated nonempty PANEL population").2]
        } else {
            let mut ranked: Vec<_> = tickets.collect();
            ranked.sort_unstable_by(compare);
            ranked.into_iter().take(seats).map(|(_, _, id)| id).collect()
        };
        let duty = Sha3_512::new()
            .chain_update(REPLAY_SIGNATURE_DOMAIN)
            .chain_update(self.freeze_id)
            .chain_update(self.original.as_bytes())
            .chain_update(self.original_block.as_bytes())
            .chain_update(certificate.as_bytes())
            .chain_update(anchor.as_bytes())
            .finalize()
            .into();
        Ok(PanelReplayDuty {
            chain: self.closure.round.chain_id,
            original: self.original,
            original_block: self.original_block,
            certificate,
            deadline: self.deadline,
            selected,
            duty,
        })
    }
}

pub fn panel_reply_commitment(
    duty: &[u8; 64],
    selected: &[Hash64],
    replies: &[(&MLDSA87VerificationKey, &MLDSA87Signature)],
) -> io::Result<[u8; 64]> {
    let mut seats = selected.iter();
    let mut marker = Sha3_512::new().chain_update(b"MISAKA/private/TB1/PANEL/reply-set/v1").chain_update(duty);
    for &(key, signature) in replies {
        let actor = actor_id(key);
        if !seats.any(|&seat| seat == actor) {
            return Err(invalid("PANEL replies outside draw order"));
        }
        misaka_pq_auth::ml87::verify_portable(key, &replay_message(duty, actor), REPLAY_SIGNATURE_DOMAIN, signature)
            .map_err(|_| invalid("invalid local PANEL reply"))?;
        marker.update(actor.as_bytes());
        marker.update(signature.as_slice());
    }
    if selected.is_empty() || replies.len() != selected.len() {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "incomplete local PANEL replies"));
    }
    Ok(marker.finalize().into())
}

/// Duty reconstructed by the owner from the authenticated PANEL close and seed.
/// The reply payload supplies signatures. It cannot install a duty.
#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct PanelReplayDuty {
    pub chain: [u8; 64],
    pub original: Hash64,
    pub original_block: Hash64,
    pub certificate: Hash64,
    pub deadline: u64,
    pub duty: [u8; 64],
    pub selected: Vec<Hash64>,
}

/// A bounded scan of the selected ledger. Continue after the last inspected
/// Original even when this page contained no work for the actor.
#[derive(Debug, Default)]
pub struct PanelMaterialDuties {
    pub draws: Vec<PanelReplayDuty>,
    pub next_after: Option<Hash64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublishedPanelApproval {
    original: Hash64,
    original_block: Hash64,
    accepting_block: Hash64,
    selected_parent: Hash64,
    pub(crate) deadline: u64,
    pub(crate) certificate: Hash64,
    pub(crate) duty: [u8; 64],
}

impl PublishedPanelApproval {
    pub fn original(&self) -> Hash64 {
        self.original
    }

    pub fn original_block(&self) -> Hash64 {
        self.original_block
    }

    pub fn accepting_block(&self) -> Hash64 {
        self.accepting_block
    }

    pub fn selected_parent(&self) -> Hash64 {
        self.selected_parent
    }
}

impl PanelReplayDuty {
    pub fn verify_published(&self, native: &dyn ConsensusApi, tip: Hash64, block: Hash64) -> io::Result<PublishedPanelApproval> {
        let source = native.get_block(block).map_err(io::Error::other)?;
        let parent = native.get_ghostdag_data(block).map_err(io::Error::other)?.selected_parent;
        if source.hash() != block || !native.is_chain_ancestor_of(block, tip).map_err(io::Error::other)? {
            return Err(invalid("local PANEL replies outside committed branch"));
        }
        let approval = self.verify_candidate(native, parent, &source)?;
        let marker = qf1_marker(&source).ok_or_else(|| invalid("missing PANEL reply commitment"))?;
        if !native.palw_coinbase_commits_to(self.chain, block, &marker).map_err(io::Error::other)? {
            return Err(invalid("local PANEL replies outside committed branch"));
        }
        Ok(PublishedPanelApproval { selected_parent: tip, ..approval })
    }

    /// Validate a reply set in a candidate's own body. The caller pins the
    /// candidate's selected parent using native consensus.
    pub fn verify_candidate(
        &self,
        native: &dyn ConsensusApi,
        selected_parent: Hash64,
        candidate: &Block,
    ) -> io::Result<PublishedPanelApproval> {
        if !native.is_chain_ancestor_of(self.original_block, selected_parent).map_err(io::Error::other)?
            || !native.is_chain_ancestor_of(self.certificate, selected_parent).map_err(io::Error::other)?
        {
            return Err(invalid("local PANEL replies outside committed branch"));
        }
        self.verify_bound_replies(selected_parent, candidate)
    }

    /// Verify a body against the draw already stored by its selected parent.
    pub fn verify_bound_replies(&self, selected_parent: Hash64, candidate: &Block) -> io::Result<PublishedPanelApproval> {
        self.verify_signed_replies(candidate)?;
        Ok(PublishedPanelApproval {
            original: self.original,
            original_block: self.original_block,
            accepting_block: candidate.hash(),
            selected_parent,
            deadline: self.deadline,
            certificate: self.certificate,
            duty: self.duty,
        })
    }

    /// Authenticate the on-time replies and their coinbase commitment against this duty.
    /// The caller authenticates the block and its membership in the selected history.
    pub fn verify_signed_replies(&self, candidate: &Block) -> io::Result<[u8; 64]> {
        let marker = self.signed_reply_marker(candidate)?;
        if qf1_marker(candidate) != Some(marker) {
            return Err(invalid("local PANEL replies outside committed branch"));
        }
        Ok(marker)
    }

    pub(crate) fn signed_reply_marker(&self, candidate: &Block) -> io::Result<[u8; 64]> {
        self.check_reply_group(&candidate.transactions, candidate.header.daa_score)
    }

    /// Authenticate the fee-paying group before relay or before checking its mined marker.
    pub fn check_reply_group(&self, transactions: &[crate::tx::Transaction], daa: u64) -> io::Result<[u8; 64]> {
        if daa >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let raw = panel_replies_from_transactions(transactions, self.selected.len())
            .map_err(|error| invalid(&format!("PANEL reply carrier: {error:?}")))?;
        let replies: Vec<_> = raw
            .chunks_exact(REPLY_BYTES)
            .map(|row| {
                let (key, signature) = row.split_at(PANEL_REPLY_KEY_BYTES);
                (MLDSA87VerificationKey::new(key.try_into().unwrap()), MLDSA87Signature::new(signature.try_into().unwrap()))
            })
            .collect();
        let rows: Vec<_> = replies.iter().map(|(key, signature)| (key, signature)).collect();
        panel_reply_commitment(&self.duty, &self.selected, &rows)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelReplyCarrierError {
    Missing,
    Multiple,
    Encoding,
}

pub fn encode_panel_replies(replies: &[(&MLDSA87VerificationKey, &MLDSA87Signature)]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(TAG.len() + replies.len() * REPLY_BYTES);
    payload.extend_from_slice(TAG);
    for (key, signature) in replies {
        payload.extend_from_slice(key.as_slice());
        payload.extend_from_slice(signature.as_slice());
    }
    payload
}

pub fn decode_panel_replies(payload: &[u8], seats: usize) -> Result<&[u8], PanelReplyCarrierError> {
    use PanelReplyCarrierError::Encoding;
    let rows = payload.strip_prefix(TAG).ok_or(Encoding)?;
    if seats == 0 || seats.checked_mul(REPLY_BYTES) != Some(rows.len()) {
        return Err(Encoding);
    }
    Ok(rows)
}

pub fn panel_replies_from_block(block: &Block, seats: usize) -> Result<&[u8], PanelReplyCarrierError> {
    panel_replies_from_transactions(&block.transactions, seats)
}

fn panel_replies_from_transactions(transactions: &[crate::tx::Transaction], seats: usize) -> Result<&[u8], PanelReplyCarrierError> {
    use PanelReplyCarrierError::{Missing, Multiple};
    let mut carriers =
        transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(TAG));
    let carrier = carriers.next().ok_or(Missing)?;
    if carriers.next().is_some() {
        return Err(Multiple);
    }
    decode_panel_replies(&carrier.payload, seats)
}

#[cfg(test)]
mod draw_tests {
    use super::*;
    use crate::palw_tb1::freeze::{Tb1MiningPurpose, Tb1MiningRound};

    #[test]
    fn panel_duty_bytes_match_full_ranking() {
        let h = Hash64::from_u64_word;
        let round = Tb1MiningRound {
            chain_id: [1; 64],
            roster_root: [2; 64],
            role_epoch: 1,
            logical_round: 1,
            purpose: Tb1MiningPurpose::Panel,
            schedule_id: [3; 64],
            close_blue_score: 90,
            release_from_daa: 12,
            deadline_exclusive_daa: 20,
        };
        for (full_width, max) in [(false, PALW_DRAW_WEIGHT_MAX_MSK_V1), (true, u64::MAX)] {
            let mut pool: Vec<_> = (1..=64).map(|i| (h(i), [1, max, max / 2, max - 1][i as usize % 4])).collect();
            pool.sort_unstable_by_key(|pair| pair.0);
            for (count, seats) in [(1, 1), (3, 1), (64, 1), (64, 3)] {
                let closure = Tb1MiningClosure {
                    round,
                    qual_root: [4; 64],
                    consumer_set_root: [5; 64],
                    policy_root: replay_policy_id(seats).as_bytes(),
                };
                let cut = PanelReplayCut {
                    closure: &closure,
                    close: h(70),
                    freeze_id: closure.commitment(h(71)),
                    original: h(72),
                    original_block: h(73),
                    deadline: 19,
                    candidates: &pool[..count],
                    seats,
                };
                for byte in [0, 1, 127, 255] {
                    let seed = Tb1BeaconSeed::from_retained([byte; 32]);
                    let certificate = h(74);
                    let actual = cut.draw_with_capital(certificate, seed, full_width).unwrap();
                    let anchor = Hash64::from_bytes(
                        Sha3_512::new()
                            .chain_update(b"MISAKA/private/TB1/PANEL/draw-anchor/v1")
                            .chain_update(cut.freeze_id)
                            .chain_update(seed.as_bytes())
                            .finalize()
                            .into(),
                    );
                    let mut ranked: Vec<_> = cut
                        .candidates
                        .iter()
                        .map(|(id, weight)| {
                            let ticket = palw_panel_stake_ticket_v1(anchor, &cut.original, id);
                            (palw_draw_neg_log2_q64_v1(palw_draw_ticket_u64_v1(&ticket)), *weight, *id)
                        })
                        .collect();
                    ranked.sort_unstable_by(|a, b| {
                        if !full_width {
                            return palw_draw_key_cmp_v1(a.0, a.1, &a.2, b.0, b.1, &b.2);
                        }
                        let (wa, wb) = (u128::from(a.1), u128::from(b.1));
                        (a.0 / wa).cmp(&(b.0 / wb)).then_with(|| ((a.0 % wa) * wb).cmp(&((b.0 % wb) * wa))).then_with(|| a.2.cmp(&b.2))
                    });
                    let expected = PanelReplayDuty {
                        chain: round.chain_id,
                        original: cut.original,
                        original_block: cut.original_block,
                        certificate,
                        deadline: cut.deadline,
                        selected: ranked.iter().take(seats as usize).map(|r| r.2).collect(),
                        duty: Sha3_512::new()
                            .chain_update(REPLAY_SIGNATURE_DOMAIN)
                            .chain_update(cut.freeze_id)
                            .chain_update(cut.original.as_bytes())
                            .chain_update(cut.original_block.as_bytes())
                            .chain_update(certificate.as_bytes())
                            .chain_update(anchor.as_bytes())
                            .finalize()
                            .into(),
                    };
                    assert_eq!(borsh::to_vec(&actual).unwrap(), borsh::to_vec(&expected).unwrap());
                }
            }
        }
    }
}
