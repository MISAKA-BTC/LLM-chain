//! Direct comparison of the last Readout chunk and End to the signed Original.
//! This relation checks counters and the terminal digest. The computation of a
//! compression state from its source vectors is a separate local relation.
use super::terminal_case::{LocalTerminalCase, TerminalOutcome};
use super::*;
use kaspa_consensus_core::palw_qf1::terminal::{END_BYTES, LAST_CHUNK_BYTES, Qf1TerminalContext};

use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;

#[derive(Clone, Copy)]
pub enum EndOpening {
    LastReadoutChunk,
    End,
}

/// Prepare both carriers of a material request from a local EXEC slot and seat key.
/// The selected ledger supplies the Original, draw and one-request-per-actor status.
pub fn end_material_request(
    native: &dyn ConsensusApi,
    close: Hash64,
    slot: u64,
    opening: EndOpening,
    key: &libcrux_ml_dsa::ml_dsa_65::MLDSA65KeyPair,
    entropy: [u8; 32],
) -> io::Result<Option<(Vec<u8>, Moe2AwardReference)>> {
    let tip = native.get_sink();
    let actor = kaspa_consensus_core::palw_tb1::panel_reply_carrier::actor_id(&key.verification_key);
    let Some(draw) = native.palw_qf1_material_duty(tip, close, slot, actor)? else { return Ok(None) };
    let signed = end_material_request_for_draw(native, tip, &draw, opening, key, entropy)?;
    if (signed.1.close, signed.1.slot) != (close, slot) {
        return Err(invalid("QF1 material request differs from the admitted EXEC slot"));
    }
    Ok(Some(signed))
}

/// Prepare a request discovered by scanning the selected draw rows. Resolve the
/// slot and close from the accepted Original and recheck the duty before signing.
pub fn end_material_request_for_draw(
    native: &dyn ConsensusApi,
    tip: Hash64,
    draw: &kaspa_consensus_core::palw_tb1::panel_reply_carrier::PanelReplayDuty,
    opening: EndOpening,
    key: &libcrux_ml_dsa::ml_dsa_65::MLDSA65KeyPair,
    entropy: [u8; 32],
) -> io::Result<(Vec<u8>, Moe2AwardReference)> {
    use kaspa_consensus_core::palw_tb1::{
        panel_material::{MATERIAL_REQUEST_DOMAIN, encode_material_request, material_request_message},
        panel_reply_carrier::actor_id,
    };
    let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
    if native.get_sink() != tip {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let actor = actor_id(&key.verification_key);
    let block = super::original::read_accepted_block(native, draw.original_block)?;
    let reference = Moe2AwardReference::from_transactions(block.transactions.iter()).map_err(|error| invalid(error.reason()))?;
    if reference.claim != draw.original {
        return Err(invalid("QF1 material request differs from the admitted Original"));
    }
    if native.palw_qf1_material_duty(tip, reference.close, reference.slot, actor)?.as_ref() != Some(draw) {
        return Err(invalid("QF1 material duty is no longer assigned to this seat"));
    }
    let (body, _) = super::original::decode_published_qf1_original(&block)?;
    let offset = match opening {
        EndOpening::LastReadoutChunk => 2,
        EndOpening::End => 1,
    };
    let index = body.counts[3].checked_sub(offset).ok_or_else(|| invalid("QF1 terminal opening outside trace"))?;
    let message = material_request_message(draw, actor, index);
    let signature = libcrux_ml_dsa::ml_dsa_65::sign(&key.signing_key, &message, MATERIAL_REQUEST_DOMAIN, entropy)
        .map_err(|_| invalid("QF1 material request signing failed"))?;
    if native.get_sink() != tip || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok((encode_material_request(&key.verification_key, index, &signature), reference))
}

impl LocalOriginal<'_, '_> {
    /// Both records and their Merkle paths come from the producer's original trace pass.
    pub fn end_disclosure(&self) -> io::Result<Vec<u8>> {
        let mut wire = Vec::new();
        for (open, size) in self.trace().end_openings.iter().zip([LAST_CHUNK_BYTES, END_BYTES]) {
            if open.record.len() != size {
                return Err(invalid("unexpected QF1 terminal record size"));
            }
            wire.extend_from_slice(&open.record);
            for sibling in &open.siblings {
                wire.extend_from_slice(sibling);
            }
        }
        Ok(wire)
    }
}

impl BranchExecInput<'_> {
    /// Recover the final Readout chunk and End from selected material replies,
    /// then authenticate both openings and sign only a contradictory End.
    pub fn signed_panel_end_from_history(
        &self,
        native: &dyn ConsensusApi,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        original: Hash64,
        max_blocks: usize,
        key: &libcrux_ml_dsa::ml_dsa_65::MLDSA65KeyPair,
        entropy: [u8; 32],
    ) -> io::Result<(Vec<u8>, [u8; 64])> {
        use kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::{Qf1TerminalCarrier, Qf1TerminalRelation};
        let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
        let (original_block, deadline) = state.qf1_original_receipt(original).ok_or_else(|| invalid("missing native QF1 Original"))?;
        let point = state.last_point().ok_or_else(|| invalid("missing native PANEL parent"))?;
        if point.block != self.parent || native.get_sink() != self.parent {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if point.daa_score >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let draw = state.qf1_panel_draw(original).ok_or_else(|| invalid("missing native PANEL draw"))?;
        if !draw.selected.contains(&kaspa_consensus_core::palw_tb1::panel_reply_carrier::actor_id(&key.verification_key)) {
            return Err(invalid("signer is outside the native PANEL draw"));
        }
        let mut openings = [None, None];
        let mut cursor = self.parent;
        for _ in 0..max_blocks {
            if cursor == draw.certificate {
                break;
            }
            let block = super::original::read_accepted_block(native, cursor)?;
            for (slot, (from_end, size)) in openings.iter_mut().zip([(2, LAST_CHUNK_BYTES), (1, END_BYTES)]) {
                if slot.is_none()
                    && let Some((record, path)) = state.qf1_answered_trace_opening(original, &block, from_end)
                    && record.len() == size
                {
                    *slot = Some([record, path].concat());
                }
            }
            if openings.iter().all(Option::is_some) {
                break;
            }
            cursor = native.get_ghostdag_data(cursor).map_err(io::Error::other)?.selected_parent;
        }
        let [Some(chunk), Some(end)] = openings else {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "QF1 End openings unavailable in selected PANEL history"));
        };
        let disclosure = [chunk, end].concat();
        let carrier = Qf1TerminalCarrier { original_block, relation: Qf1TerminalRelation::End, disclosure: &disclosure };
        let signed = self.signed_panel_mismatch(native, state, original, carrier, key, entropy)?;
        if crate::tb1_exposure::stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(signed)
    }
}

fn judge(attempt: [u8; 32], body: &LocalOriginalBody, limit: u32, wire: &[u8]) -> io::Result<TerminalOutcome> {
    Qf1TerminalContext { attempt, counts: body.counts, roots: &body.roots, decode_limit: limit }.judge_end(wire)
}

impl<'t> DerivedExecInput<'t> {
    pub fn verify_qf1_end_disclosure(
        &self,
        native: &dyn ConsensusApi,
        body: &LocalOriginalBody,
        owner: &MLDSA65Signature,
        wire: &[u8],
    ) -> io::Result<(Hash64, TerminalOutcome)> {
        let original = self.verify_qf1_body(native, body, owner)?;
        Ok((original, judge(self.attempt, body, self.terms.decode_tokens, wire)?))
    }

    pub fn prepare_end_case(
        &self,
        native: &dyn ConsensusApi,
        receipt: Hash64,
        body: &LocalOriginalBody,
        owner: &MLDSA65Signature,
        wire: &[u8],
    ) -> io::Result<LocalTerminalCase<'_, 't>> {
        self.check_live(native)?;
        let case = self.recorded_end_case(native, receipt, body, owner, wire)?;
        self.check_live(native)?;
        Ok(case)
    }

    /// Recreate the challenge from its retained evidence for historical readback.
    pub fn recorded_end_case(
        &self,
        native: &dyn ConsensusApi,
        receipt: Hash64,
        body: &LocalOriginalBody,
        owner: &MLDSA65Signature,
        wire: &[u8],
    ) -> io::Result<LocalTerminalCase<'_, 't>> {
        let original = self.read_recorded_qf1_original(native, receipt, body, owner)?;
        self.judge_end_case(receipt, original, body, wire)
    }

    pub(super) fn judge_end_case(
        &self,
        receipt: Hash64,
        original: Hash64,
        body: &LocalOriginalBody,
        wire: &[u8],
    ) -> io::Result<LocalTerminalCase<'_, 't>> {
        let outcome = judge(self.attempt, body, self.terms.decode_tokens, wire)?;
        let marker = Sha3_512::new()
            .chain_update(b"MISAKA/private/QF1/court/readout-end/v1")
            .chain_update(self.chain)
            .chain_update(receipt.as_bytes())
            .chain_update(original.as_bytes())
            .chain_update(wire)
            .finalize()
            .into();
        Ok(LocalTerminalCase {
            input: self,
            receipt,
            marker,
            outcome,
            verdict_domain: b"MISAKA/private/QF1/court/readout-end/verdict/v1",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_qf1::{ROLES, Readout, TreeBuilder, TreeKind, TreeRoot, WIDTH, ticket};

    #[test]
    fn authenticates_both_records_before_adjudicating_the_terminal_link() {
        let attempt = [17; 32];
        let prompt = 7u32.to_le_bytes();
        let answer = 151645u32;
        let mut readout = Readout::default();
        readout.step(&[&[3i16; WIDTH]; ROLES]).unwrap();
        let (z, chunks) = readout.finish(1, &[answer], 1).unwrap();
        let last = chunks.last().unwrap();
        let input = TreeRoot::build(attempt, TreeKind::Input, std::iter::once(prompt.as_slice()), 1).unwrap();
        let y = TreeRoot::build(attempt, TreeKind::Answer, std::iter::once(answer.to_le_bytes().as_slice()), 1).unwrap();
        let rz = TreeRoot::build(attempt, TreeKind::Readout, std::iter::once(z.as_slice()), 1).unwrap();
        let h = chunks.len() as u32;
        let tiles = 2u64;
        let d = tiles + 4 + u64::from(h);
        let mut chunk = vec![4];
        chunk.extend_from_slice(&79u32.to_le_bytes());
        chunk.extend_from_slice(&last.index.to_le_bytes());
        chunk.extend_from_slice(&last.consumed.to_le_bytes());
        chunk.extend_from_slice(&last.length.to_le_bytes());
        chunk.push(u8::from(last.final_flag));
        chunk.extend_from_slice(&last.chain_after);
        let mut end = vec![5];
        end.extend_from_slice(&292u32.to_le_bytes());
        for r in [&input, &y, &rz] {
            end.extend_from_slice(&r.digest);
        }
        for v in [1u32, 1, 1] {
            end.extend_from_slice(&v.to_le_bytes());
        }
        end.extend_from_slice(&tiles.to_le_bytes());
        end.extend_from_slice(&1u32.to_le_bytes());
        end.extend_from_slice(&h.to_le_bytes());
        end.extend_from_slice(&d.to_le_bytes());
        end.extend_from_slice(&z);

        for change in
            [None, Some((false, 9)), Some((false, 19)), Some((false, 20)), Some((true, 5)), Some((true, 225)), Some((true, 233))]
        {
            let (mut c, mut e) = (chunk.clone(), end.clone());
            if let Some((at_end, byte)) = change {
                if at_end {
                    e[byte] ^= 1;
                } else {
                    c[byte] ^= 1;
                }
            }
            let mut tree = TreeBuilder::with_openings(attempt, TreeKind::Trace, d, d, [Some(d - 2), Some(d - 1)]).unwrap();
            for _ in 0..d - 2 {
                tree.push(&[0]).unwrap();
            }
            tree.push(&c).unwrap();
            tree.push(&e).unwrap();
            let (root, [a, b]) = tree.finish_with_openings().unwrap();
            let roots = [&input, &y, &rz, &root];
            let body = LocalOriginalBody {
                counts: roots.map(|r| r.count()),
                roots: roots.map(|r| Hash64::from_bytes(r.digest)),
                ticket: ticket(roots).unwrap(),
            };
            let mut wire = c;
            wire.extend(a.concat());
            wire.extend(e);
            wire.extend(b.concat());
            let expected =
                if change.is_some() { TerminalOutcome::ComputationRefuted } else { TerminalOutcome::ChallengeNotEstablished };
            assert_eq!(judge(attempt, &body, 1, &wire).unwrap(), expected);
            wire[0] ^= 1;
            assert!(judge(attempt, &body, 1, &wire).is_err());
            wire[0] ^= 1;
            *wire.last_mut().unwrap() ^= 1;
            assert!(judge(attempt, &body, 1, &wire).is_err());
            assert!(judge(attempt, &body, 1, &wire[..wire.len() - 1]).is_err());
        }
    }
}
