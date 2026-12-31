//! Direct comparison of the last Readout chunk and End to the signed Original.
//! This relation checks counters and the terminal digest. The computation of a
//! compression state from its source vectors is a separate local relation.
use super::terminal_case::{LocalTerminalCase, TerminalOutcome};
use super::*;
use kaspa_consensus_core::palw_qf1::terminal::{END_BYTES, LAST_CHUNK_BYTES, Qf1TerminalContext};

pub use super::material_request::{EndOpening, end_material_request, end_material_request_for_draw};

impl LocalOriginal<'_, '_> {
    /// Prepare the Original carrier only after its authenticated End openings
    /// are durable in the material responder's directory.
    pub fn retained_publication(
        &self,
        native: &dyn ConsensusApi,
        signature: &MLDSA87Signature,
        directory: &std::path::Path,
    ) -> io::Result<Vec<u8>> {
        let body = self.body();
        let wire = self.end_disclosure()?;
        let (_, outcome) = self.input.retain_qf1_end_disclosure(native, &body, signature, &wire, directory)?;
        if outcome != TerminalOutcome::ChallengeNotEstablished {
            return Err(invalid("produced QF1 End contradicts the Original"));
        }
        Ok(body.publication_payload(signature))
    }

    /// Both records and their Merkle paths come from the producer's original trace pass.
    pub fn end_disclosure(&self) -> io::Result<Vec<u8>> {
        if let Some(material) = self.retained_material()? {
            return retained_end_disclosure(&material);
        }
        encode_end(&self.trace().end_openings)
    }
}

pub fn retained_end_disclosure(original: &misaka_palw_tir_exec::node::qf1::RetainedOriginal) -> io::Result<Vec<u8>> {
    encode_end(&original.end_openings()?)
}

/// Persist the authenticated End pair of a locally signed paid Original before
/// it may leave the producer. Only the bounded terminal records are retained.
pub fn persist_paid_end(
    directory: &std::path::Path,
    claim: Hash64,
    attempt: [u8; 32],
    limit: u32,
    body: &LocalOriginalBody,
    openings: &[misaka_palw_tir_exec::node::qf1::TraceOpening; 2],
) -> io::Result<usize> {
    let wire = encode_end(openings)?;
    if judge(attempt, body, limit, &wire)? != TerminalOutcome::ChallengeNotEstablished {
        return Err(invalid("paid terminal disclosure contradicts the signed Original"));
    }
    super::end_store::persist_end(directory, claim, &wire, kaspa_utils::storage_budget::global())?;
    Ok(wire.len())
}

pub(super) fn encode_end(openings: &[misaka_palw_tir_exec::node::qf1::TraceOpening; 2]) -> io::Result<Vec<u8>> {
    let mut wire = Vec::new();
    for (open, size) in openings.iter().zip([LAST_CHUNK_BYTES, END_BYTES]) {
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

impl BranchExecInput<'_> {
    /// Recover the final Readout chunk and End from selected material replies,
    /// then authenticate both openings and sign only a contradictory End.
    pub fn signed_panel_end_from_history(
        &self,
        native: &dyn ConsensusApi,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        original: Hash64,
        max_blocks: usize,
        key: &libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair,
        entropy: [u8; 32],
    ) -> io::Result<(Vec<u8>, [u8; 64])> {
        use kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::{Qf1TerminalCarrier, Qf1TerminalRelation};
        let draw = state.qf1_panel_draw(original).ok_or_else(|| invalid("missing native PANEL draw"))?;
        if !draw.selected.contains(&kaspa_consensus_core::palw_tb1::panel_reply_carrier::actor_id(&key.verification_key)) {
            return Err(invalid("signer is outside the native PANEL draw"));
        }
        let (original_block, disclosure) = self.end_openings_from_history(native, state, original, max_blocks)?;
        let carrier = Qf1TerminalCarrier { original_block, relation: Qf1TerminalRelation::End, disclosure: &disclosure };
        self.signed_panel_mismatch(native, state, original, carrier, key, entropy)
    }

    /// File both published End openings without access to the producer's files or a seat key.
    pub fn public_end_refutation_from_history(
        &self,
        native: &dyn ConsensusApi,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        original: Hash64,
        max_blocks: usize,
    ) -> io::Result<[Vec<u8>; 2]> {
        let (_, disclosure) = self.end_openings_from_history(native, state, original, max_blocks)?;
        self.public_terminal_refutation(
            native,
            state,
            original,
            kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation::End,
            &disclosure,
        )
    }

    /// Read shared replies forward from their accepted requests. The body budget
    /// covers the two request-to-response intervals, regardless of how late the
    /// verifier starts. The original filing deadline still applies.
    pub fn public_end_refutation_from_requests(
        &self,
        native: &dyn ConsensusApi,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        original: Hash64,
        max_blocks: usize,
    ) -> io::Result<[Vec<u8>; 2]> {
        self.check_shared_end(native, state, original, max_blocks)?.ok_or_else(|| invalid("opening establishes no public refutation"))
    }

    pub(super) fn audit_public_end(
        &self,
        native: &dyn ConsensusApi,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        follow_up: PublicEndFollowUp,
        max_blocks: usize,
    ) -> io::Result<PublicOriginalAudit> {
        use kaspa_consensus_core::palw_tb1::panel_material::PublicEndRecord::{End, LastChunk};
        let original = follow_up.original;
        let mut complete = true;
        for record in [LastChunk, End] {
            if state.qf1_public_answer_request(original, record).is_some() {
                continue;
            }
            complete = false;
            match super::material_request::public_end_material_request(native, self.parent, original, record) {
                Ok(Some(request)) => return Ok(PublicOriginalAudit::RequestEndMaterial { request, follow_up }),
                Ok(None) => {}
                Err(error) if error.kind() == io::ErrorKind::Unsupported => return Ok(PublicOriginalAudit::MismatchNeedsOpenings),
                Err(error) => return Err(error),
            }
        }
        if complete && let Some(filing) = self.check_shared_end(native, state, original, max_blocks)? {
            return Ok(PublicOriginalAudit::End { filing });
        }
        Ok(PublicOriginalAudit::MismatchNeedsOpenings)
    }

    fn check_shared_end(
        &self,
        native: &dyn ConsensusApi,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        original: Hash64,
        mut remaining: usize,
    ) -> io::Result<Option<[Vec<u8>; 2]>> {
        use kaspa_consensus_core::palw_tb1::{
            panel_material::PublicEndRecord::{End, LastChunk},
            qf1_terminal_carrier::Qf1TerminalRelation,
        };
        let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
        let (_, deadline) = state.qf1_original_receipt(original).ok_or_else(|| invalid("missing native QF1 Original"))?;
        let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        if point.block != self.parent || native.get_sink() != self.parent {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if point.daa_score >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut disclosure = Vec::new();
        for (record, size) in [(LastChunk, LAST_CHUNK_BYTES), (End, END_BYTES)] {
            let mut cursor = state.qf1_public_answer_request(original, record).ok_or(io::ErrorKind::WouldBlock)?;
            'reply: loop {
                if remaining == 0 || cursor == self.parent {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                let page = native.get_virtual_chain_from_block(cursor, Some(remaining.min(64))).map_err(io::Error::other)?;
                let Some(&last) = page.added.last() else { return Err(io::ErrorKind::WouldBlock.into()) };
                if !page.removed.is_empty() || !native.is_chain_ancestor_of(last, self.parent).map_err(io::Error::other)? {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                for hash in page.added {
                    remaining -= 1;
                    let block = super::original::read_accepted_block(native, hash)?;
                    if let Some((bytes, path)) = state.qf1_public_answer_opening(original, &block, record) {
                        if bytes.len() != size {
                            return Err(invalid("unexpected size for shared QF1 End record"));
                        }
                        disclosure.extend_from_slice(bytes);
                        disclosure.extend_from_slice(path);
                        break 'reply;
                    }
                }
                cursor = last;
            }
        }
        if crate::tb1_exposure::stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.check_public_terminal_relation(native, state, original, Qf1TerminalRelation::End, &disclosure)
    }

    fn end_openings_from_history(
        &self,
        native: &dyn ConsensusApi,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        original: Hash64,
        max_blocks: usize,
    ) -> io::Result<(Hash64, Vec<u8>)> {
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
        if native.get_sink() != self.parent || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok((original_block, [chunk, end].concat()))
    }
}

fn judge(attempt: [u8; 32], body: &LocalOriginalBody, limit: u32, wire: &[u8]) -> io::Result<TerminalOutcome> {
    Qf1TerminalContext { attempt, counts: body.counts, roots: &body.roots, decode_limit: limit }.judge_end(wire)
}

impl<'t> DerivedExecInput<'t> {
    /// Retain an authenticated disclosure even when it establishes a challenge.
    /// The Original ID includes the EXEC context and all four signed roots.
    pub fn retain_qf1_end_disclosure(
        &self,
        native: &dyn ConsensusApi,
        body: &LocalOriginalBody,
        owner: &MLDSA87Signature,
        wire: &[u8],
        directory: &std::path::Path,
    ) -> io::Result<(Hash64, TerminalOutcome)> {
        let checked = self.verify_qf1_end_disclosure(native, body, owner, wire)?;
        super::end_store::persist_end(directory, checked.0, wire, kaspa_utils::storage_budget::global())?;
        self.check_live(native)?;
        Ok(checked)
    }

    pub fn verify_qf1_end_disclosure(
        &self,
        native: &dyn ConsensusApi,
        body: &LocalOriginalBody,
        owner: &MLDSA87Signature,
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
        owner: &MLDSA87Signature,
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
        owner: &MLDSA87Signature,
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
