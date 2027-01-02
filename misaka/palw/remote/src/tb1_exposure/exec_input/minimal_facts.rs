//! One bounded authenticated CCU-fact probe per poll. A mismatch is published
//! only after the native objective relation proves it under the actual Original.
use super::{acquire_with_parent,invalid,AuthenticatedOpening};
use super::super::{court_direct, material_request::{assemble_history_tile,LocalOriginalBody}};
use kaspa_consensus_core::config::params::Params;
use kaspa_consensus_core::{Hash64,api::ConsensusApi,palw_fast_worker_v1::minimal_review::FactsWorkV1,
    palw_qf1::TreeKind,palw_tb1::panel_material::PublicOpening,
    palw_minimal_review_v1::court::{self,WorkFactsCaseV1,WorkFactsEvidenceV1}};
use std::{io,path::Path};
// Local progress is bound to the selected Original, not just the signed CCU
// values: a replacement source can have identical facts but different openings.
#[derive(Clone, Default)]
pub struct Cursor {
    source: Option<[Hash64; 5]>,
    stage: usize,
    done: [bool; 3],
    index: u64,
    route: usize,
    first: u32,
    answer_gap: Option<u64>,
    route_gap: Option<(usize, u32)>,
    attempted: [bool; 3],
    retry_gap: [bool; 3],
    gap_resolved: [bool; 3],
    waiting_for_opening: bool,
}
pub enum Probe{Proof(Vec<u8>),Request(PublicOpening),Waiting,Complete}

impl Cursor {
    pub fn complete(&self) -> bool { self.done.iter().all(|done| *done) }

    // Only a local ordering hint is discarded on saturation. No missing
    // coordinate is treated as examined, acknowledged or served.
    pub fn reclaimable(&self) -> bool {
        // Under pressure, allow each lane at least one opportunity before
        // yielding. Otherwise every re-admission can hit the same first gap.
        self.complete() || (self.waiting_for_opening && self.attempted.iter().all(|seen| *seen))
    }

    fn bind(&mut self, source: [Hash64; 5], start: usize) {
        if self.source != Some(source) {
            *self = Self { source: Some(source), stage: start, ..Self::default() };
        }
    }

    // Alternate the current descent with the first pending coordinate. An
    // outer Trace response can unlock its tile long before a large sweep ends.
    // Re-read that coordinate on the selected parent, not from the old quote.
    fn step(&mut self, probe: impl FnOnce(&mut Self) -> io::Result<Probe>) -> io::Result<Probe> {
        let stage = self.stage;
        if self.retry_gap[stage] {
            let mut gap = self.clone();
            match stage {
                1 => gap.index = self.answer_gap.ok_or_else(|| invalid("lost pending answer probe"))?,
                2 => (gap.route, gap.first) = self.route_gap.ok_or_else(|| invalid("lost pending route probe"))?,
                _ => return Err(invalid("no pending coordinate for this lane")),
            }
            let result = probe(&mut gap)?;
            if !matches!(result, Probe::Proof(_)) {
                self.retry_gap[stage] = false;
                self.waiting_for_opening = matches!(result, Probe::Request(_));
                self.gap_resolved[stage] = !self.waiting_for_opening;
                self.rotate();
            }
            return Ok(result);
        }
        let result = probe(self)?;
        self.schedule(result)
    }

    fn schedule(&mut self, result: Probe) -> io::Result<Probe> {
        // Look for independently available evidence behind a gap, without
        // spending the payer's grant on every absent position in the sweep.
        let earlier_gap = match self.stage {
            1 => self.answer_gap.is_some(),
            2 => self.route_gap.is_some(),
            _ => false,
        };
        self.advance(&result)?;
        if self.complete() { return Ok(Probe::Complete) }
        if earlier_gap && matches!(result, Probe::Request(_)) { return Ok(Probe::Waiting) }
        Ok(result)
    }

    fn advance(&mut self, result: &Probe) -> io::Result<()> {
        if matches!(result, Probe::Proof(_)) { return Ok(()) }
        self.attempted[self.stage] = true;
        self.waiting_for_opening = matches!(result, Probe::Request(_));
        if self.waiting_for_opening {
            match self.stage {
                1 => {
                    self.answer_gap.get_or_insert(self.index);
                    self.index = self.index.checked_add(1).ok_or_else(|| invalid("answer probe cursor overflow"))?;
                }
                2 => {
                    self.route_gap.get_or_insert((self.route, self.first));
                    self.first = self.first.checked_add(64).ok_or_else(|| invalid("route probe cursor overflow"))?;
                }
                _ => {}
            }
        }
        self.retry_gap[self.stage] = !self.gap_resolved[self.stage] && match self.stage {
            1 => self.answer_gap.is_some(),
            2 => self.route_gap.is_some(),
            _ => false,
        };
        self.rotate();
        Ok(())
    }

    fn rotate(&mut self) {
        for _ in 0..3 {
            self.stage = (self.stage + 1) % 3;
            if !self.done[self.stage] { break }
        }
    }

    // One gap per lane suffices. Each sweep restarts at its earliest missing
    // coordinate, so unbounded absent data never creates an unbounded queue.
    fn end_answers(&mut self) {
        self.gap_resolved[1] = false;
        if let Some(index) = self.answer_gap.take() { self.index = index; }
        else { self.done[1] = true; }
    }

    fn end_routes(&mut self) {
        self.gap_resolved[2] = false;
        if let Some((route, first)) = self.route_gap.take() {
            self.route = route;
            self.first = first;
        } else { self.done[2] = true; }
    }
}

// A journaled request is only a restart scheduling hint. Check every lane,
// including that request, against the newly selected Original.
fn resume_lane(counts: [u64; 4], previous: Option<PublicOpening>) -> usize {
    match previous {
        Some(q) if q.tree == TreeKind::Answer && q.index.checked_add(1) == Some(counts[1]) => 1,
        Some(q) if q.tree == TreeKind::Trace && q.tile.is_none() && q.index.checked_add(1) == Some(counts[3]) => 1,
        Some(q) if q.tree == TreeKind::Answer => 2,
        _ => 0,
    }
}
fn headers(w:&FactsWorkV1,out:&mut Vec<u8>){for(count,root)in w.history.counts.iter().zip(w.history.roots){out.extend(count.to_le_bytes());out.extend(root.as_byte_slice());}}
fn descriptor(w:&FactsWorkV1,out:&mut Vec<u8>){
    let base=w.history.decoder.spec.encode();out.extend((base.len()as u32).to_le_bytes());out.extend((w.history.frame.len()as u32).to_le_bytes());
    out.extend(base);out.extend(&w.history.frame);
}
pub fn verify_packet(native:&dyn ConsensusApi,tip:Hash64,w:&FactsWorkV1,payload:&[u8])->io::Result<bool>{
    if w.parent != tip { return Err(io::ErrorKind::WouldBlock.into()) }
    let case=WorkFactsCaseV1::decode(payload)?;
    if case.claim!=w.claim{return Err(invalid("objective packet changes selected Claim"))}
    let mut valid=false;native.palw_tb1_read_schedule_state(tip,tip,&mut|state|{
        if state.minimal_work_fault(w.claim)?.is_some()||state.fast_final_payload_release(w.claim)?.is_some(){return Ok(())}
        let Some(facts)=state.minimal_review_facts(w.claim)? else{return Ok(())};
        if facts!=w.facts{return Err(io::ErrorKind::WouldBlock.into())}
        let checked=state.verify_retained_canonical_job_work(w.claim,&facts)?;
        valid=court::verify_native_work_facts_fault(state,&checked,&facts,&case.evidence)?.is_some();Ok(())
    })?;Ok(valid)
}
fn prove(native:&dyn ConsensusApi,tip:Hash64,w:&FactsWorkV1,evidence:WorkFactsEvidenceV1)->io::Result<Probe>{
    let bytes=WorkFactsCaseV1{version:kaspa_consensus_core::palw_minimal_review_v1::VERSION,claim:w.claim,evidence}.encode()?;
    Ok(if verify_packet(native,tip,w,&bytes)?{Probe::Proof(bytes)}else{Probe::Waiting})
}
pub fn poll(native:&dyn ConsensusApi,tip:Hash64,w:&FactsWorkV1,cursor:&mut Cursor,directory:&Path)->io::Result<Probe>{
    poll_after_request(native, tip, w, cursor, directory, None)
}

pub fn poll_after_request(
    native: &dyn ConsensusApi,
    tip: Hash64,
    w: &FactsWorkV1,
    cursor: &mut Cursor,
    directory: &Path,
    previous: Option<PublicOpening>,
) -> io::Result<Probe> {
    poll_with_direct(native, tip, w, cursor, directory, previous, None)
}

pub type DirectRead<'a> = (&'a Params, &'a court_direct::Options, &'a dyn Fn(&court_direct::Traffic));

pub fn poll_with_direct(
    native: &dyn ConsensusApi,
    tip: Hash64,
    w: &FactsWorkV1,
    cursor: &mut Cursor,
    directory: &Path,
    previous: Option<PublicOpening>,
    direct: Option<DirectRead<'_>>,
) -> io::Result<Probe> {
    if w.parent != tip {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    cursor.bind([w.claim, w.offer, w.lease, w.history.original_block, w.facts.id()], resume_lane(w.history.counts, previous));
    if cursor.complete() {
        return Ok(Probe::Complete);
    }
    // Keep the gap scheduled, but never turn a pre-opening poll into a
    // public request. Authenticated local discrepancies still return Proof.
    scheduled_read(cursor, |probe, deferred| poll_one(native, tip, w, probe, directory, direct, deferred))
}

fn scheduled_read(
    cursor: &mut Cursor,
    read: impl FnOnce(&mut Cursor, &std::cell::Cell<bool>) -> io::Result<Probe>,
) -> io::Result<Probe> {
    let deferred = std::cell::Cell::new(false);
    let action = cursor.step(|probe| read(probe, &deferred))?;
    Ok(if deferred.get() && matches!(action, Probe::Request(_)) { Probe::Waiting } else { action })
}

// A probe uses at most a terminal pair, one answer, or one Trace row and
// its tile. Drop all private bodies when this turn ends. Retry from selected
// history after a branch change, never from the previous poll's responses.
fn read_probe(
    queries: &[PublicOpening],
    mut local: impl FnMut(PublicOpening, Option<&[u8]>) -> io::Result<Option<AuthenticatedOpening>>,
    remote: impl FnOnce(&[PublicOpening], Option<(PublicOpening, &[u8])>) -> io::Result<std::collections::HashMap<PublicOpening, Vec<u8>>>,
    authenticate: impl Fn(PublicOpening, Option<&[u8]>, &[u8]) -> Option<AuthenticatedOpening>,
) -> io::Result<Vec<Option<AuthenticatedOpening>>> {
    if !matches!(queries.len(), 1 | 2)
        || queries[0].tile.is_some()
        || queries.get(1).is_some_and(|q| q.tile.is_some() && (PublicOpening { tile: None, ..*q }) != queries[0])
    {
        return Err(invalid("unpaired private probe"));
    }
    let mut found: Vec<Option<AuthenticatedOpening>> = Vec::new();
    let mut missing = Vec::new();
    for &q in queries {
        let parent = if q.tile.is_some() { found[0].as_ref().map(|p| p.0.as_slice()) } else { None };
        let item = if q.tile.is_some() && parent.is_none() { None } else { local(q, parent)? };
        if item.is_none() {
            missing.push(q);
        }
        found.push(item);
    }
    if missing.is_empty() {
        return Ok(found);
    }
    let known = if missing[0].tile.is_some() { found[0].as_ref().map(|p| (queries[0], p.0.as_slice())) } else { None };
    let received = remote(&missing, known)?;
    for (i, &q) in queries.iter().enumerate() {
        if found[i].is_some() {
            continue;
        }
        let parent = if q.tile.is_some() { found[0].as_ref().map(|p| p.0.as_slice()) } else { None };
        if q.tile.is_some() && parent.is_none() {
            continue;
        }
        let item = received.get(&q).and_then(|raw| authenticate(q, parent, raw));
        // A remote parent can unlock an already retained local tile.
        let item = if item.is_none() && q.tile.is_some() { local(q, parent)? } else { item };
        found[i] = item;
    }
    Ok(found)
}

fn poll_one(
    native: &dyn ConsensusApi,
    tip: Hash64,
    w: &FactsWorkV1,
    cursor: &mut Cursor,
    directory: &Path,
    direct: Option<DirectRead<'_>>,
    deferred: &std::cell::Cell<bool>,
) -> io::Result<Probe> {
    let h = &w.history;
    let read = |queries: &[PublicOpening]| {
        read_probe(
            queries,
            |q, parent| acquire_with_parent(native, tip, w.claim, h, Some(directory), q, parent),
            |missing, parent| match direct {
                Some((params, options, report)) => {
                    let found = court_direct::probe(native, params, w, options, report, missing, parent)?;
                    deferred.set(found.is_none());
                    Ok(found.unwrap_or_default())
                }
                None => Ok(Default::default()),
            },
            |q, parent, raw| kaspa_consensus_core::palw_tb1::panel_material::authenticate_direct_opening(h, q, parent, raw),
        )
    };
    match cursor.stage {
        0 => {
            if h.counts[1] == 0 || h.counts[3] == 0 {
                return Err(invalid("objective proof cannot open an empty terminal tree"));
            }
            let mut records = Vec::new();
            let mut paths = Vec::new();
            let pair = [(TreeKind::Answer, h.counts[1]), (TreeKind::Trace, h.counts[3])].map(|(tree, count)| PublicOpening {
                tree,
                index: count - 1,
                tile: None,
            });
            for (q, item) in pair.into_iter().zip(read(&pair)?) {
                let tree = q.tree;
                let Some((record, path)) = item else { return Ok(Probe::Request(q)) };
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
                cursor.done[0] = true
            }
            Ok(result)
        }
        1 => {
            if h.eos.is_none() || cursor.index.saturating_add(1) >= h.counts[1] {
                cursor.end_answers();
                return Ok(Probe::Waiting);
            }
            let q = PublicOpening { tree: TreeKind::Answer, index: cursor.index, tile: None };
            let Some((record, path)) = read(&[q])?.pop().flatten() else { return Ok(Probe::Request(q)) };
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
                cursor.end_routes();
                return Ok(Probe::Waiting);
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
            let inner = PublicOpening { tile: Some(tile), ..outer };
            let mut items = read(&[outer, inner])?.into_iter();
            let Some(first) = items.next().flatten() else { return Ok(Probe::Request(outer)) };
            let Some(second) = items.next().flatten() else { return Ok(Probe::Request(inner)) };
            let body = LocalOriginalBody { counts: h.counts, roots: h.roots, ticket: h.ticket };
            let mut pair = [(outer, first), (inner, second)].into_iter();
            let opening = assemble_history_tile(h.descriptor, &h.attempt, &body, route.position, tile, |q, _| {
                Ok(pair.next().filter(|(key, _)| *key == q).map(|(_, item)| item))
            })?
            .ok_or_else(|| invalid("changed route probe coordinates"))?;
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

/// The resident auditor requests one exact missing coordinate. Arbitrary batches,
/// supplied openings and a different Claim are never restored as this purpose.
pub fn requested_coordinate(payload:&[u8],claim:Hash64)->io::Result<PublicOpening>{
    use kaspa_consensus_core::palw_tb1::panel_material::PUBLIC_END_REQUEST_TAG;
    let p=payload.strip_prefix(PUBLIC_END_REQUEST_TAG).ok_or_else(||invalid("not a public opening request"))?;
    if p.len()!=75||p[..64]!=claim.as_bytes()||p[64]!=0x82||p[65]!=1{
        return Err(invalid("objective acquisition changes its single retained coordinate"))
    }
    let index=u64::from_be_bytes(p[67..75].try_into().expect("checked coordinate width"));
    let (tree,index,tile)=match p[66]{
        1=>(TreeKind::Input,index,None),2=>(TreeKind::Answer,index,None),
        3=>(TreeKind::Readout,index,None),4=>(TreeKind::Trace,index,None),
        5=>(TreeKind::Trace,index>>32,Some(index as u32)),
        _=>return Err(invalid("unknown public tree")),
    };
    Ok(PublicOpening{tree,index,tile})
}

/// The native quote may first require publishing the authenticated outer
/// Trace row, even when the auditor already has that row in local storage.
pub fn check_request_quote(payload: &[u8], claim: Hash64, missing: PublicOpening) -> io::Result<()> {
    let quoted = requested_coordinate(payload, claim)?;
    if quoted == missing || (missing.tree == TreeKind::Trace && missing.tile.is_some()
        && quoted == (PublicOpening { tile: None, ..missing })) {
        return Ok(());
    }
    Err(invalid("objective request changed the missing coordinate"))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn private_terminal_pair_requests_only_missing_and_accepts_no_substitution() {
        let a = PublicOpening { tree: TreeKind::Answer, index: 2, tile: None };
        let b = PublicOpening { tree: TreeKind::Trace, index: 4, tile: None };
        let result = read_probe(
            &[a, b],
            |q, _| Ok((q == a).then_some((vec![7], vec![]))),
            |missing, parent| {
                assert_eq!(missing, &[b]);
                assert!(parent.is_none());
                Ok([(a, vec![8]), (b, vec![9])].into())
            },
            |_, _, _| None,
        )
        .unwrap();
        assert_eq!(result, vec![Some((vec![7], vec![])), None]);
        let result = read_probe(
            &[a, b],
            |_, _| Ok(None),
            |missing, _| {
                assert_eq!(missing, &[a, b]);
                Ok([(a, vec![1]), (b, vec![2])].into())
            },
            |q, _, raw| (raw == [if q == a { 1 } else { 2 }]).then(|| (raw.to_vec(), vec![])),
        )
        .unwrap();
        assert!(result.iter().all(Option::is_some));
        assert!(read_probe(&[a], |_, _| Ok(Some((vec![1], vec![]))), |_, _| panic!("unexpected peer read"), |_, _, _| None).is_ok());
    }

    #[test]
    fn private_tile_needs_the_exact_authenticated_parent_in_this_turn() {
        let parent = PublicOpening { tree: TreeKind::Trace, index: 9, tile: None };
        let tile = PublicOpening { tile: Some(57), ..parent };
        for cached in [true, false] {
            let result = read_probe(
                &[parent, tile],
                |q, _| Ok((q == parent && cached).then_some((vec![11], vec![]))),
                |missing, known| {
                    if cached {
                        assert_eq!(missing, &[tile]);
                        assert_eq!(known, Some((parent, &[11u8][..])));
                    } else {
                        assert_eq!(missing, &[parent, tile]);
                        assert!(known.is_none());
                    }
                    Ok([(tile, vec![12])].into())
                },
                |q, p, raw| {
                    assert_eq!(q, tile);
                    assert_eq!(p, Some(&[11u8][..]));
                    Some((raw.to_vec(), vec![]))
                },
            )
            .unwrap();
            assert_eq!(result[1].is_some(), cached);
        }
        assert!(read_probe(&[tile], |_, _| panic!(), |_, _| panic!(), |_, _, _| panic!()).is_err());
    }

    #[test]
    fn private_read_on_changed_branch_does_not_complete_probe() {
        let q = PublicOpening { tree: TreeKind::Answer, index: 2, tile: None };
        let mut cursor = Cursor::default();
        let result = cursor.step(|_| {
            read_probe(&[q], |_, _| Ok(None), |_, _| Err(io::ErrorKind::WouldBlock.into()), |_, _, _| panic!())?;
            Ok(Probe::Waiting)
        });
        assert!(matches!(result,Err(e) if e.kind()==io::ErrorKind::WouldBlock));
        assert!(!cursor.complete());
        assert_eq!(cursor.attempted, [false; 3]);
    }

    #[test]
    fn authenticated_parent_unlocks_tile_before_sweep_end_without_stalling_other_coordinates() {
        let mut c = Cursor { stage: 2, done: [true, true, false], route: 5, first: 64, ..Default::default() };
        let outer = PublicOpening { tree: TreeKind::Trace, index: 7, tile: None };
        let tile = PublicOpening { tile: Some(66), ..outer };
        let request = |q| move |probe: &mut Cursor| {
            assert_eq!((probe.route, probe.first), (5, 64));
            Ok(Probe::Request(q))
        };
        assert!(matches!(c.step(request(outer)).unwrap(), Probe::Request(q) if q == outer));
        assert!(matches!(c.step(request(tile)).unwrap(), Probe::Request(q) if q == tile));
        assert!(matches!(c.step(|probe| {
            assert_eq!(probe.first, 128);
            Ok(Probe::Request(PublicOpening { tile: Some(99), ..outer }))
        }).unwrap(), Probe::Waiting));
        // An available earlier tile is retried without losing the forward sweep.
        let proof = |probe: &mut Cursor| {
            assert_eq!(probe.first, 64);
            Ok(Probe::Proof(vec![9]))
        };
        assert!(matches!(c.step(proof).unwrap(), Probe::Proof(_)));
        assert!(matches!(c.step(proof).unwrap(), Probe::Proof(_)));
        assert_eq!(c.first, 192);
        assert!(!c.complete());
    }

    #[test]
    fn preopening_gap_is_not_public_and_does_not_suppress_a_local_proof() {
        let mut c = Cursor { stage: 1, done: [true, false, true], ..Default::default() };
        let q = PublicOpening { tree: TreeKind::Answer, index: 0, tile: None };
        let action = scheduled_read(&mut c, |_, deferred| {
            deferred.set(true);
            Ok(Probe::Request(q))
        }).unwrap();
        assert!(matches!(action, Probe::Waiting));
        assert_eq!(c.answer_gap, Some(0));
        assert!(!c.complete());
        let proof = scheduled_read(&mut c, |probe, _| {
            assert_eq!(probe.index, 0);
            Ok(Probe::Proof(vec![1]))
        }).unwrap();
        assert!(matches!(proof, Probe::Proof(_)));
        assert!(matches!(scheduled_read(&mut c, |_, _| Ok(Probe::Request(q))).unwrap(), Probe::Request(found) if found == q));
    }

    #[test]
    fn missing_terminal_does_not_hide_interior_or_route_faults() {
        let mut c = Cursor::default();
        let last = PublicOpening { tree: TreeKind::Trace, index: 9, tile: None };
        assert!(matches!(c.schedule(Probe::Request(last)).unwrap(), Probe::Request(q) if q == last));
        assert!(!c.reclaimable() && !c.complete());
        assert_eq!(c.stage, 1);
        let answer = PublicOpening { tree: TreeKind::Answer, index: 0, tile: None };
        assert!(matches!(c.schedule(Probe::Request(answer)).unwrap(), Probe::Request(_)));
        assert_eq!((c.stage, c.index), (2, 1));
        let tile = PublicOpening { tree: TreeKind::Trace, index: 0, tile: Some(10) };
        c.schedule(Probe::Request(tile)).unwrap();
        assert_eq!((c.stage, c.first), (0, 64));
        assert!(c.reclaimable() && !c.complete());
        c.schedule(Probe::Request(last)).unwrap();
        assert!(matches!(c.schedule(Probe::Proof(vec![9])).unwrap(), Probe::Proof(_)));
        assert_eq!((c.stage, c.index), (1, 1)); // retry the exact fault
        let later = PublicOpening { index: 1, ..answer };
        assert!(matches!(c.schedule(Probe::Request(later)).unwrap(), Probe::Waiting));
        assert_eq!((c.stage, c.index), (2, 2));
        assert!(matches!(c.schedule(Probe::Proof(vec![3])).unwrap(), Probe::Proof(_)));
        assert_eq!((c.stage, c.first), (2, 64));
    }

    #[test]
    fn sweeps_return_to_first_missing_opening_before_local_completion() {
        let mut c = Cursor { stage: 1, done: [true, false, false], index: 3, route: 7, first: 64, ..Default::default() };
        c.schedule(Probe::Request(PublicOpening { tree: TreeKind::Answer, index: 3, tile: None })).unwrap();
        c.schedule(Probe::Request(PublicOpening { tree: TreeKind::Trace, index: 7, tile: Some(8) })).unwrap();
        c.end_answers();
        assert_eq!(c.index, 3);
        c.schedule(Probe::Waiting).unwrap();
        c.end_routes();
        assert_eq!((c.route, c.first), (7, 64));
        c.schedule(Probe::Waiting).unwrap();
        assert_eq!(c.done, [true, false, false]);
        c.end_answers();
        c.schedule(Probe::Waiting).unwrap();
        assert_eq!(c.stage, 2);
        c.end_routes();
        assert!(matches!(c.schedule(Probe::Waiting).unwrap(), Probe::Complete));
    }

    #[test]
    fn restart_only_rotates_priority_and_replacement_original_resets_equal_facts() {
        let h = Hash64::from_u64_word;
        let mut source = [h(1), h(2), h(3), h(4), h(5)];
        let mut c = Cursor::default();
        let q = PublicOpening { tree: TreeKind::Answer, index: 7, tile: None };
        c.bind(source, resume_lane([1, 8, 1, 9], Some(q)));
        assert_eq!((c.stage, c.done), (1, [false; 3]));
        c.index = 3;
        c.done = [true; 3];
        c.bind(source, 0);
        assert!(c.complete());
        source[3] = h(99);
        c.bind(source, 0);
        assert_eq!((c.stage, c.index, c.done), (0, 0, [false; 3]));
        assert!(!c.reclaimable());
    }

    #[test]
    fn nested_quote_may_require_exact_public_parent_only() {
        let claim = Hash64::from_u64_word(7);
        let q = PublicOpening { tree: TreeKind::Trace, index: 4, tile: Some(2) };
        let parent = PublicOpening { tile: None, ..q };
        let quote = |coord| PublicOpening::retained_batch(claim, &[coord]).unwrap();
        assert!(check_request_quote(&quote(q), claim, q).is_ok());
        assert!(check_request_quote(&quote(parent), claim, q).is_ok());
        assert!(check_request_quote(&quote(q), claim, parent).is_err());
        assert!(check_request_quote(&quote(PublicOpening { index: 5, ..parent }), claim, q).is_err());
        assert!(check_request_quote(&quote(PublicOpening { tile: Some(3), ..q }), claim, q).is_err());
    }

    #[test]
    fn acquisition_restores_exact_claim_and_nested_coordinate_only(){
        let claim=Hash64::from_u64_word(7);
        for q in [PublicOpening{tree:TreeKind::Answer,index:5,tile:None},
            PublicOpening{tree:TreeKind::Trace,index:9,tile:Some(70)}]{
            let bytes=PublicOpening::retained_batch(claim,&[q]).unwrap();
            assert_eq!(requested_coordinate(&bytes,claim).unwrap(),q);
            assert!(requested_coordinate(&bytes,Hash64::from_u64_word(8)).is_err());
            let mut truncated=bytes.clone();truncated.pop();assert!(requested_coordinate(&truncated,claim).is_err());
            let supplied=q.supplied_packet(claim,&[0,1,9]).unwrap();
            assert!(requested_coordinate(&supplied,claim).is_err());
        }
        let batch=PublicOpening::retained_batch(claim,&[
            PublicOpening{tree:TreeKind::Answer,index:5,tile:None},
            PublicOpening{tree:TreeKind::Answer,index:6,tile:None}]).unwrap();
        assert!(requested_coordinate(&batch,claim).is_err());
    }
}
