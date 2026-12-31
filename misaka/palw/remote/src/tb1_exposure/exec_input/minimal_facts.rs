//! One bounded authenticated CCU-fact probe per poll. A mismatch is published
//! only after the native objective relation proves it under the actual Original.
use super::{acquire, invalid};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    palw_fast_worker_v1::minimal_review::FactsWorkV1,
    palw_minimal_review_v1::court::{self, WorkFactsCaseV1, WorkFactsEvidenceV1},
    palw_qf1::TreeKind,
    palw_tb1::panel_material::PublicOpening,
};
use std::{io, path::Path};
#[derive(Clone, Default)]
pub struct Cursor {
    facts: Hash64,
    stage: u8,
    index: u64,
    route: usize,
    first: u32,
}
pub enum Probe {
    Proof(Vec<u8>),
    Request(PublicOpening),
    Waiting,
    Complete,
}
impl Cursor {
    pub fn complete(&self) -> bool {
        self.stage == 3
    }
}
fn headers(w: &FactsWorkV1, out: &mut Vec<u8>) {
    for (count, root) in w.history.counts.iter().zip(w.history.roots) {
        out.extend(count.to_le_bytes());
        out.extend(root.as_byte_slice());
    }
}
fn descriptor(w: &FactsWorkV1, out: &mut Vec<u8>) {
    let base = w.history.decoder.spec.encode();
    out.extend((base.len() as u32).to_le_bytes());
    out.extend((w.history.frame.len() as u32).to_le_bytes());
    out.extend(base);
    out.extend(&w.history.frame);
}
pub fn verify_packet(native: &dyn ConsensusApi, tip: Hash64, w: &FactsWorkV1, payload: &[u8]) -> io::Result<bool> {
    let case = WorkFactsCaseV1::decode(payload)?;
    if case.claim != w.claim {
        return Err(invalid("objective packet changes selected Claim"));
    }
    let mut valid = false;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if state.minimal_work_fault(w.claim)?.is_some() || state.fast_final_payload_release(w.claim)?.is_some() {
            return Ok(());
        }
        let Some(facts) = state.minimal_review_facts(w.claim)? else { return Ok(()) };
        if facts != w.facts {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let checked = state.verify_retained_canonical_job_work(w.claim, &facts)?;
        valid = court::verify_native_work_facts_fault(state, &checked, &facts, &case.evidence)?.is_some();
        Ok(())
    })?;
    Ok(valid)
}
fn prove(native: &dyn ConsensusApi, tip: Hash64, w: &FactsWorkV1, evidence: WorkFactsEvidenceV1) -> io::Result<Probe> {
    let bytes =
        WorkFactsCaseV1 { version: kaspa_consensus_core::palw_minimal_review_v1::VERSION, claim: w.claim, evidence }.encode()?;
    Ok(if verify_packet(native, tip, w, &bytes)? { Probe::Proof(bytes) } else { Probe::Waiting })
}
pub fn poll(native: &dyn ConsensusApi, tip: Hash64, w: &FactsWorkV1, cursor: &mut Cursor, directory: &Path) -> io::Result<Probe> {
    if cursor.facts != w.facts.id() {
        *cursor = Cursor { facts: w.facts.id(), ..Default::default() }
    }
    let h = &w.history;
    match cursor.stage {
        0 => {
            if h.counts[1] == 0 || h.counts[3] == 0 {
                return Err(invalid("objective proof cannot open an empty terminal tree"));
            }
            let mut records = Vec::new();
            let mut paths = Vec::new();
            for (tree, count) in [(TreeKind::Answer, h.counts[1]), (TreeKind::Trace, h.counts[3])] {
                let q = PublicOpening { tree, index: count - 1, tile: None };
                let Some((record, path)) = acquire(native, tip, w.claim, h, Some(directory), q)? else { return Ok(Probe::Request(q)) };
                if (tree == TreeKind::Answer && record.len() != 4) || (tree == TreeKind::Trace && record.len() != 210) {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "terminal geometry needs the ordinary numerical Court relation",
                    ));
                }
                records.extend(record);
                for x in path {
                    paths.extend(x)
                }
            }
            let mut opening = b"PALWEND1".to_vec();
            headers(w, &mut opening);
            descriptor(w, &mut opening);
            opening.extend(records);
            opening.extend(paths);
            let result = prove(native, tip, w, WorkFactsEvidenceV1::Terminal { opening })?;
            if !matches!(result, Probe::Proof(_)) {
                cursor.stage = 1
            }
            Ok(result)
        }
        1 => {
            if h.eos.is_none() || cursor.index.saturating_add(1) >= h.counts[1] {
                cursor.stage = 2;
                return Ok(Probe::Waiting);
            }
            let q = PublicOpening { tree: TreeKind::Answer, index: cursor.index, tile: None };
            let Some((record, path)) = acquire(native, tip, w.claim, h, Some(directory), q)? else { return Ok(Probe::Request(q)) };
            let chosen = u32::from_le_bytes(record.as_slice().try_into().map_err(|_| invalid("invalid committed answer token"))?);
            let next = cursor.index.checked_add(1).ok_or_else(|| invalid("answer probe cursor overflow"))?;
            if Some(chosen) != h.eos {
                cursor.index = next;
                return Ok(Probe::Waiting);
            }
            let mut opening = b"PALWEOS1".to_vec();
            headers(w, &mut opening);
            descriptor(w, &mut opening);
            opening.extend(u32::try_from(q.index).map_err(invalid)?.to_le_bytes());
            opening.extend(chosen.to_le_bytes());
            for x in path {
                opening.extend(x)
            }
            // An objective fault remains retryable until its selected record exists.
            let result = prove(native, tip, w, WorkFactsEvidenceV1::InteriorEos { opening })?;
            if !matches!(result, Probe::Proof(_)) {
                cursor.index = next;
            }
            Ok(result)
        }
        2 => {
            use kaspa_consensus_core::palw_qf1::{hex64_terminal::MAX_READOUT_OPENING_BYTES, hex64_tiles::greedy::DecisionLogits};
            let Some(route) = w.facts.routes.get(cursor.route) else {
                cursor.stage = 3;
                return Ok(Probe::Complete);
            };
            if cursor.first as usize >= route.indices.len() {
                cursor.route += 1;
                cursor.first = 0;
                return Ok(Probe::Waiting);
            }
            let mut program = b"PALWLOG1".to_vec();
            descriptor(w, &mut program);
            program.extend(w.program.as_slice());
            if program.len() > MAX_READOUT_OPENING_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "registered route program exceeds the existing local Court proof bound",
                ));
            }
            let parsed = DecisionLogits::program(&h.descriptor.as_bytes(), &program).map_err(invalid)?;
            let info = misaka_palw_tir::validate::validate(&parsed).map_err(invalid)?;
            let reader = DecisionLogits::for_node(
                &h.descriptor.as_bytes(),
                route.position,
                &parsed,
                &info,
                usize::from(route.occurrence),
                route.node,
            )
            .map_err(invalid)?;
            let tile = reader.index(cursor.first).map_err(invalid)?;
            let outer = PublicOpening { tree: TreeKind::Trace, index: u64::from(route.position), tile: None };
            if acquire(native, tip, w.claim, h, Some(directory), outer)?.is_none() {
                return Ok(Probe::Request(outer));
            }
            let Some(opening) =
                super::super::material_request::audit_history_tile(native, tip, w.claim, h, route.position, tile, Some(directory))?
            else {
                return Ok(Probe::Request(PublicOpening { tile: Some(tile), ..outer }));
            };
            let result = prove(
                native,
                tip,
                w,
                WorkFactsEvidenceV1::Route {
                    route: u32::try_from(cursor.route).map_err(invalid)?,
                    first: cursor.first,
                    program,
                    opening,
                },
            )?;
            if !matches!(result, Probe::Proof(_)) {
                cursor.first = cursor.first.checked_add(64).ok_or_else(|| invalid("route probe cursor overflow"))?
            }
            Ok(result)
        }
        _ => Ok(Probe::Complete),
    }
}

pub use crate::opening_request::requested_coordinate;
