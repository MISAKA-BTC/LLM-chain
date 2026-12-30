//! Selected timely positive votes, retained independently of subset-neutral credit.
use super::super::gc2_original_receipt::OriginalSource;
use super::*;
use crate::palw_gc2::{
    attestation::{
        FrozenSelection, PanelVoteV2, Participant, PositionCommitment, Reservation, Threshold, VerifiedSelectedReceipt, VoteContextV2,
    },
    certificate::VerifiedPanelEvidenceV2,
};
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1, wire::wire_struct};
use std::io::Read;
const VOTE: &[u8] = b"gc2/selected-p2-vote/v2/";
const UNION: &[u8] = b"gc2/p2-signers/v2/";
const ARCHIVE: &[u8] = b"gc2/p2-recovery/v2/";
const TOTAL: &[u8] = b"gc2/p2-recovery-stock/v2";
const BOUND: usize = 2 + 2 * 64 + 8 + 2 * 64 + 2 * 8 + PanelEnrollmentTermsV2::WIRE_BYTES + 988 + 64 + 4 + 4627;
const POSITION_BYTES: usize = 2 + 3 * 64;
const RECOVERY_MAX: usize = 5 * 64 + 68 + 7 * 8 + 1 + 64 + 2 * 8;
const CONVICTION_MAX: usize = 1 + 68 + 3 * 8 + 2 * 64;
const PENDING_REWARD_MAX: usize = 2 * 8 + 64 + 1 + 8 + 64 + 68 + 64;
const fn cell(key: usize, val: usize) -> usize {
    1 + 4 + key + 4 + val
}
pub(super) const fn pool_stock() -> usize {
    cell(ARCHIVE.len() + 64, 8) + cell(TOTAL.len(), 8) + cell(UNION.len()+64,66)
}
pub(super) fn member_stock(k: u16) -> io::Result<u64> {
    let positions = usize::from(k);
    let per = POSITION_BYTES
        + cell(super::super::bmr1::qf1::PREFIX.len() + 1 + 64, RECOVERY_MAX)
        + cell(64, CONVICTION_MAX)
        + cell(64, PENDING_REWARD_MAX);
    (cell(VOTE.len() + 128, BOUND) + positions * per).try_into().map_err(|_| invalid("P2 signer evidence capacity overflow"))
}
#[derive(Clone, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
struct RetainedVote {
    version: u16,
    parent: Hash64,
    accepted: Hash64,
    daa: u64,
    operator: Hash64,
    payout: Hash64,
    epoch_length: u64,
    first_lot: u64,
    terms: PanelEnrollmentTermsV2,
    context: VoteContextV2,
    vote: PanelVoteV2,
}
wire_struct!(Threshold;u16,u16);
wire_struct!(Participant;Hash64,Hash64);
wire_struct!(FrozenSelection;Hash64,Hash64,Hash64,Hash64,Participant,Participant,Hash64,u64,Hash64,Hash64,Hash64,Hash64,u64,u64,Threshold);
wire_struct!(PositionCommitment;u16,Hash64,Reservation);
wire_struct!(Reservation;Hash64,Hash64);
wire_struct!(VoteContextV2;FrozenSelection,Hash64,Hash64);
wire_struct!(PanelVoteV2;Hash64,Vec<PositionCommitment>,[u8;4627]);
wire_struct!(RetainedVote;u16,Hash64,Hash64,u64,Hash64,Hash64,u64,u64,PanelEnrollmentTermsV2,VoteContextV2,PanelVoteV2);
fn rows<'a>(route: &'a PalwKernelRouteStateV1, prefix: Vec<u8>) -> impl Iterator<Item = (&'a (u8, Vec<u8>), &'a Vec<u8>)> {
    route.aux.range((TABLE, prefix.clone())..).take_while(move |((t, k), _)| *t == TABLE && k.starts_with(&prefix))
}
pub(super) fn scan<R: Read>(k: &[u8], frame: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    if k.starts_with(UNION) {
        return Some(if k.len()==UNION.len()+64 { <(u16,Hash64)>::scan_native_wire_v1(frame) } else { Err(invalid("bad P2 union key")) });
    }
    if k == TOTAL || k.strip_prefix(ARCHIVE).is_some_and(|r| r.len() == 64) {
        return Some(u64::scan_native_wire_v1(frame));
    }
    if k.starts_with(ARCHIVE) {
        return Some(Err(invalid("invalid P2 recovery key")));
    }
    if !k.starts_with(VOTE) {
        return None;
    }
    if k.len() != VOTE.len() + 128 || frame.remaining() > (BOUND + usize::from(u16::MAX) * POSITION_BYTES) as u64 {
        return Some(Err(invalid("invalid P2 signer evidence frame")));
    }
    Some(RetainedVote::scan_native_wire_v1(frame))
}
fn read_vote(raw: &[u8], max: u16) -> io::Result<RetainedVote> {
    if raw.len() < BOUND || raw.len() > BOUND + usize::from(max) * POSITION_BYTES {
        return Err(invalid("P2 signer evidence outside signed capacity"));
    }
    // The positions length must exactly equal the still-available fixed-width items before allocation.
    let at = BOUND - 4627 - 4;
    let count = u32::from_le_bytes(raw[at..at + 4].try_into().unwrap()) as usize;
    if count == 0 || count > usize::from(max) || raw.len() != BOUND + count * POSITION_BYTES {
        return Err(invalid("P2 vote position extent"));
    }
    borsh::from_slice(raw)
}
fn check_vote(route: &PalwKernelRouteStateV1, src: &OriginalSource, r: &RetainedVote) -> io::Result<()> {
    let cfg = super::super::gc2_protocol_profile::read(route)?.ok_or_else(|| invalid("P2 proof lacks profile"))?;
    let profile = Gc2Profile::from_retained_original(cfg.manifest, &src.work, super::super::gc2_protocol_profile::read_public_activation(route)?).map_err(|_| invalid("P2 proof full profile differs"))?;
    let cert =
        super::super::gc2_certification::checked_work(route, src.subject.work_key)?.ok_or_else(|| invalid("missing selected C1"))?;
    let s = &r.context.frozen;
    r.terms.check_profile_positions(profile)?;
    let panel = r.terms.registration(r.operator, r.epoch_length)?;
    if r.version != 2
        || r.parent == Hash64::default()
        || r.accepted == Hash64::default()
        || r.payout == Hash64::default()
        || r.first_lot == 0
        || r.vote.panel != r.terms.enrollment_id()?
        || s.threshold != profile.threshold()
        || s.selection_id().map_err(|_| invalid("P2 selection malformed"))? != cert.selection
        || src.subject.subject_id().map_err(|_| invalid("P2 subject malformed"))? != s.subject_id
        || src.work.execution_context_id().map_err(|_| invalid("P2 work context malformed"))? != s.execution_context_id
        || cert.original != src.subject.original_id
        || r.terms.registration_id != src.work.registration_id
        || r.terms.exec_slot != src.work.exec_slot
        || !(s.replay_from_daa..s.replay_until_daa_exclusive).contains(&r.daa)
        || r.daa > r.terms.retention_until_daa
        || r.vote.positions.len() > usize::from(r.terms.gate_c_positions)
        || !r.context.verify(&src.work, &src.subject, &panel, &r.vote)
    {
        return Err(invalid("unverified P2 positive vote or original"));
    }
    for i in 0..r.vote.positions.len() {
        signed_slot(r, i)?;
    }
    Ok(())
}

fn signed_slot(r: &RetainedVote, i: usize) -> io::Result<Hash64> {
    let pos = r.vote.positions.get(i).ok_or_else(|| invalid("P2 position absent"))?;
    let local = u16::try_from(i).map_err(|_| invalid("P2 position overflow"))?;
    let index = r.first_lot.checked_add(u64::from(local)).ok_or_else(|| invalid("P2 lot index overflow"))?;
    if pos.reservation.resource_slot != r.terms.reservation_slot(local)?
        || pos.reservation.liability_lot != digest(b"MISAKA/PALW/GC2/common-panel-native-lot/v2", &(r.terms.bond, index))?
    {
        return Err(invalid("P2 vote not signed for this exact reserved lot"));
    }
    Ok(pos.reservation.resource_slot)
}

pub(in crate::palw_state_v2) fn fold_evidence(
    b: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: PalwBlockContextV2,
    receipt: &VerifiedSelectedReceipt,
    evidence: Option<&VerifiedPanelEvidenceV2>,
) -> Result<(), PalwStateV2Error> {
    let cfg = b.state.gc2_protocol_manifest().map_err(|_| refusal())?.ok_or_else(refusal)?;
    if cfg.version != 2 {
        return if evidence.is_none() { Ok(()) } else { Err(refusal()) };
    }
    let e = &evidence.ok_or_else(refusal)?.0;
    if e.receipt != *receipt {
        return Err(refusal());
    }
    let claim = receipt.original();
    let src = parent.gc2_original_source(claim).map_err(|_| refusal())?.ok_or_else(refusal)?;
    let scope = super::scope(src.work.protocol_profile, src.work.registration_id, src.work.exec_slot).map_err(|_| refusal())?;
    let mut changed=false;
    for vote in &e.voters {
        let k = member_key(VOTE, claim, vote.panel);
        let route = parent.kernel_route.as_ref().ok_or_else(refusal)?;
        let m: MemberBookingV2 = route.aux_row(TABLE, &member_key(MEMBER, scope, vote.panel)).ok_or_else(refusal)?;
        let raw = route.aux.get(&(TABLE, member_key(ENROLLMENT, scope, vote.panel))).ok_or_else(refusal)?;
        let terms = PanelEnrollmentOpeningV2::decode(raw).map_err(|_| refusal())?.packet.terms;
        let who = parent.bond(&terms.bond).ok_or_else(refusal)?;
        let row = RetainedVote {
            version: 2,
            parent: receipt.transition().0,
            accepted: point.block,
            daa: point.daa_score,
            operator: who.operator_id,
            payout: who.payout_payload,
            epoch_length: b.params.epoch_length(),
            first_lot: m.gate_c_first_lot,
            terms,
            context: e.context,
            vote: vote.clone(),
        };
        let route = b.state.kernel_route.as_ref().ok_or_else(refusal)?;
        check_vote(route, &src, &row).map_err(|_| refusal())?;
        let all = rows(route, key(VOTE, claim));
        let mut duplicate = false;
        for ((_, other_k), other_raw) in all {
            let prior = read_vote(other_raw, cfg.certification.max_positions).map_err(|_| refusal())?;
            if prior.context != row.context {
                return Err(refusal());
            }
            if other_k == &k {
                if prior.vote.positions != row.vote.positions || prior.terms != row.terms || prior.first_lot != row.first_lot {
                    return Err(refusal());
                }
                duplicate = true;
            } else if prior.vote.positions.iter().any(|p| row.vote.positions.iter().any(|q| p.index == q.index)) {
                return Err(refusal());
            }
        }
        if !duplicate {
            changed=true;
            b.write_kernel_row_encoded_v1(TABLE, &k, Some(&row))?;
        }
    }
    if changed{
        let route=b.state.kernel_route.as_ref().ok_or_else(refusal)?;
        let union=union_digest(route,claim,cfg.certification.max_positions).map_err(|_|refusal())?;
        b.write_kernel_row_encoded_v1(TABLE,&key(UNION,claim),Some(&union))?;
    }
    Ok(())
}
fn union_digest(route:&PalwKernelRouteStateV1,claim:Hash64,max:u16)->io::Result<(u16,Hash64)>{
    use sha3::{Sha3_512,Digest};
    let mut hash=Sha3_512::new().chain_update(b"MISAKA/PALW/GC2/selected-positive-union/v2").chain_update(claim.as_bytes());
    let mut seen=std::collections::BTreeSet::new();
    let mut fixed=None;
    for ((_,k),raw) in rows(route,key(VOTE,claim)){
        let v=read_vote(raw,max)?;
        if k!=&member_key(VOTE,claim,v.vote.panel) || fixed.replace(v.context).is_some_and(|c|c!=v.context){
            return Err(invalid("P2 union mixes assignments or panels"));
        }
        for pos in &v.vote.positions{if pos.index>=max || !seen.insert(pos.index){return Err(invalid("P2 union repeats a position"));}}
        hash.update((raw.len() as u64).to_le_bytes());hash.update(raw);
    }
    let count=u16::try_from(seen.len()).map_err(|_|invalid("P2 position count overflow"))?;
    if fixed.is_none_or(|c|count<c.frozen.threshold.approvals() || count>c.frozen.threshold.seats()){
        return Err(invalid("P2 selected evidence union does not cover its original threshold"));
    }
    Ok((count,Hash64::from_bytes(hash.finalize().into())))
}
pub(super) fn check_booked_union(route: &PalwKernelRouteStateV1, claim: Hash64, book: &PoolBookingV2) -> io::Result<()> {
    let src = super::super::gc2_original_receipt::read_source(route, claim)?.ok_or_else(|| invalid("P2 booked Original is missing"))?;
    if src.reservation != book.reservation || src.work.protocol_profile != book.protocol_profile
        || src.work.registration_id != book.registration || src.work.exec_slot != book.exec_slot {
        return Err(invalid("P2 state restoration mixed two original bookings"));
    }
    let certified = super::super::gc2_certification::checked_work(route, src.subject.work_key)?.is_some();
    if certified != route.aux.contains_key(&(TABLE, key(UNION, claim))) {
        return Err(invalid("P2 live certification differs from its selected signer union"));
    }
    Ok(())
}

pub(super) fn close_union(b:&mut TransitionBuilder<'_>,claim:Option<Hash64>)->Result<(),PalwStateV2Error>{
    let Some(claim)=claim else{return Ok(());};
    let route=b.state.kernel_route.as_ref().ok_or_else(refusal)?;
    if !archived(route,claim).map_err(|_|refusal())? && route.aux.contains_key(&(TABLE,key(UNION,claim))){
        if rows(route,key(VOTE,claim)).next().is_some(){return Err(refusal());}
        b.write_kernel_row(TABLE,key(UNION,claim),None)?;
    }
    Ok(())
}

fn offence(src: &OriginalSource, r: &RetainedVote, j: usize) -> io::Result<Hash64> {
    let pos = r.vote.positions.get(j).ok_or_else(|| invalid("P2 position absent"))?;
    digest(
        b"MISAKA/PALW/GC2/individually-refuted-positive-position/v2",
        &(
            src.work.protocol_profile,
            src.subject.work_key,
            src.subject.original_id,
            r.context.frozen.selection_id().map_err(|_| invalid("P2 selection absent"))?,
            r.vote.panel,
            pos.index,
            pos.reservation,
        ),
    )
}
fn detail(
    route: &PalwKernelRouteStateV1,
    src: &OriginalSource,
    r: &RetainedVote,
    j: usize,
) -> io::Result<Option<super::super::bmr1::qf1::RecoveryReceipt>> {
    let entry = super::super::bmr1::qf1::recovery_from_route(route, offence(src, r, j)?)?;
    if let Some(x) = entry
        && (x.claim != src.subject.original_id
            || x.funding != r.terms.bond
            || Some(x.lot) != r.first_lot.checked_add(j as u64)
            || x.cap != r.terms.position_liability(j as u16)?
            || x.principal_debit > x.cap
            || x.finder_reserve.checked_add(x.initial_burn) != Some(x.principal_debit))
    {
        return Err(invalid("P2 position recovery differs from its culpable lot"));
    }
    Ok(entry)
}
/// Read only the retained positions of this particular adjudicated Claim.
/// These are the same vote keys and lot indices as settle_evidence.
pub(in crate::palw_state_v2) fn append_court_debits(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
    entries: &mut Vec<(Hash64, Hash64, super::super::bmr1::qf1::RecoveryReceipt)>,
    mut check: impl FnMut(Hash64, Hash64, Hash64, &super::super::bmr1::qf1::RecoveryReceipt) -> io::Result<()>,
) -> io::Result<()> {
    let src = super::super::gc2_original_receipt::read_source(route, claim)?.ok_or_else(|| invalid("missing P2 original"))?;
    let cfg = super::super::gc2_protocol_profile::read(route)?.ok_or_else(|| invalid("missing P2 profile"))?;
    let max = cfg.manifest.certification.max_positions;
    let expected = route.aux_row::<u64>(TABLE, &key(ARCHIVE, claim)).ok_or_else(|| invalid("missing P2 archive"))?;
    let threshold = Threshold::new(cfg.manifest.certification.faults, max).map_err(|_| invalid("invalid P2 threshold"))?;
    let mut bytes = pool_stock() as u64;
    let mut positions = 0usize;
    for ((_, k), raw) in rows(route, key(VOTE, claim)) {
        let vote = read_vote(raw, max)?;
        if *k != member_key(VOTE, claim, vote.vote.panel) {
            return Err(invalid("mismatched P2 panel identity"));
        }
        bytes = bytes.checked_add(vote_cost(&vote)?).ok_or_else(|| invalid("P2 stock overflow"))?;
        positions = positions.checked_add(vote.vote.positions.len()).filter(|n| *n <= usize::from(max))
            .ok_or_else(|| invalid("P2 positions exceed the selected capacity"))?;
        for j in 0..vote.vote.positions.len() {
            let debit = detail(route, &src, &vote, j)?.ok_or_else(|| invalid("missing P2 debit"))?;
            check(signed_slot(&vote, j)?, vote.terms.model, vote.operator, &debit)?;
            entries.push((offence(&src, &vote, j)?, vote.operator, debit));
        }
    }
    if positions < usize::from(threshold.approvals()) || expected != bytes {
        return Err(invalid("P2 selected debit coverage differs"));
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn position_debit(
    route: &PalwKernelRouteStateV1,
    claim: Option<Hash64>,
    panel: Hash64,
    j: u16,
) -> io::Result<u64> {
    let Some(claim) = claim else {
        return Ok(0);
    };
    let Some(raw) = route.aux.get(&(TABLE, member_key(VOTE, claim, panel))) else {
        return Ok(0);
    };
    let cfg = super::super::gc2_protocol_profile::read(route)?.ok_or_else(|| invalid("P2 profile missing"))?;
    let r = read_vote(raw, cfg.manifest.certification.max_positions)?;
    if usize::from(j) >= r.vote.positions.len() {
        return Ok(0);
    }
    let src = super::super::gc2_original_receipt::read_source(route, claim)?.ok_or_else(|| invalid("P2 proof lacks Original"))?;
    Ok(detail(route, &src, &r, j as usize)?.map_or(0, |x| x.principal_debit))
}

impl PalwChainStateV2 {
    /// Candidate keys only. Use the same retained, independently signed
    /// positions and the same offence derivation as settle_evidence. A
    /// future C1 or a panel's unsigned capacity contributes no targets.
    pub(in crate::palw_state_v2) fn gc2_unsettled_vote_keys(
        &self,
        claim: Hash64,
        evidence: Hash64,
        daa: u64,
    ) -> io::Result<Vec<Hash64>> {
        use super::super::bmr1::{CourtLot, Duty};
        let route = self.kernel_route.as_ref().ok_or_else(|| invalid("missing P2 vote route"))?;
        let src = self.gc2_original_source(claim)?.ok_or_else(|| invalid("missing P2 Original"))?;
        let manifest = self.gc2_protocol_manifest()?.ok_or_else(|| invalid("missing P2 profile"))?;
        let max = manifest.certification.max_positions;
        if manifest.version != 2 || archived(route, claim)? {
            return Err(invalid("expected live P2 positions"));
        }
        let union = union_digest(route, claim, max)?;
        if route.aux_row::<(u16, Hash64)>(TABLE, &key(UNION, claim)) != Some(union) {
            return Err(invalid("P2 commitment targets lack their selected signer union"));
        }
        check_first_certificate_votes(route, claim, &manifest)?;
        let mut ids = Vec::with_capacity(usize::from(union.0));
        for (_, raw) in rows(route, key(VOTE, claim)) {
            let r = read_vote(raw, max)?;
            check_vote(route, &src, &r)?;
            // A commitment must strictly precede its disclosure.
            if daa >= r.terms.retention_until_daa {
                return Err(invalid("no remaining P2 disclosure window"));
            }
            for (j, pos) in r.vote.positions.iter().enumerate() {
                let id = offence(&src, &r, j)?;
                let grant = CourtLot {
                    duty: Duty::Gc2GateC,
                    bond: r.terms.bond,
                    index: r.first_lot.checked_add(j as u64).ok_or_else(|| invalid("P2 lot overflow"))?,
                    maximum: r.terms.position_liability(j as u16)?,
                };
                if self.gc2_possible_finder_v3(claim, evidence, id, pos.reservation.resource_slot, r.terms.model, r.operator, grant)? {
                    ids.push(id);
                }
            }
        }
        Ok(ids)
    }
}

pub(in crate::palw_state_v2) fn reporter_for_vote(
    state: &PalwChainStateV2,
    off: Hash64,
    claim: Hash64,
    reporter: PalwBondKeyV2,
) -> Result<Option<bool>, PalwStateV2Error> {
    let Some(route) = &state.kernel_route else {
        return Ok(None);
    };
    let mut voters = rows(route, key(VOTE, claim)).peekable();
    if voters.peek().is_none() {
        return Ok(None);
    }
    let src = state.gc2_original_source(claim).map_err(|_| refusal())?.ok_or_else(refusal)?;
    let max = state.gc2_protocol_manifest().map_err(|_| refusal())?.ok_or_else(refusal)?.certification.max_positions;
    let who = state.bond(&reporter).ok_or_else(refusal)?;
    let mut known = false;
    let mut independent = true;
    for (_, raw) in voters {
        let r = read_vote(raw, max).map_err(|_| refusal())?;
        for j in 0..r.vote.positions.len() {
            known |= offence(&src, &r, j).map_err(|_| refusal())? == off;
        }
        if r.terms.bond == reporter
            || r.operator == who.operator_id
            || r.payout == who.payout_payload
            || r.terms.worker_key.as_slice() == who.pubkey.as_slice()
            || state.bond(&r.terms.bond).is_some_and(|s| s.payout_payload == who.payout_payload)
        {
            independent = false;
        }
    }
    Ok(known.then_some(independent))
}
pub(in crate::palw_state_v2) fn permanent_stock(route: &PalwKernelRouteStateV1) -> io::Result<u64> {
    route.aux.get(&(TABLE, TOTAL.to_vec())).map(|r| borsh::from_slice(r)).transpose().map(|v| v.unwrap_or(0))
}
pub(in crate::palw_state_v2) fn archived(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<bool> {
    route.aux.get(&(TABLE, key(ARCHIVE, claim))).map(|r| borsh::from_slice::<u64>(r)).transpose().and_then(|v| match v {
        Some(0) => Err(invalid("empty P2 recovery archive")),
        Some(_) => Ok(true),
        None => Ok(false),
    })
}
fn vote_cost(r: &RetainedVote) -> io::Result<u64> {
    let n = r.vote.positions.len();
    let exact = borsh::object_length(r)?;
    if exact != BOUND + n * POSITION_BYTES {
        return Err(invalid("P2 signed evidence size mismatch"));
    }
    let extra =
        cell(super::super::bmr1::qf1::PREFIX.len() + 1 + 64, RECOVERY_MAX) + cell(64, CONVICTION_MAX) + cell(64, PENDING_REWARD_MAX);
    Ok((cell(VOTE.len() + 128, exact) + n * extra) as u64)
}
fn timely_filing(accepted: u64, notice_until: u64, hard_until: u64, notice: u64, filing: u64, decision: u64) -> bool {
    (accepted..=notice_until).contains(&notice) && (notice..=hard_until).contains(&filing) && filing <= decision
}

pub(in crate::palw_state_v2) fn settle_evidence(
    b: &mut TransitionBuilder<'_>,
    p: PalwBlockContextV2,
    src: &OriginalSource,
    case: Hash64,
    paid: Option<&super::super::qf1_terminal_court::selected_v3::PaidRuling>,
) -> Result<(), PalwStateV2Error> {
    let cfg = b.state.gc2_protocol_manifest().map_err(|_| refusal())?.ok_or_else(refusal)?;
    if cfg.version != 2 {
        return Ok(());
    }
    let claim = src.subject.original_id;
    let fresh = b.state.qf1_first_refutation(claim).ok_or_else(refusal)?;
    if fresh.decision != p.block || fresh.case != case {
        return Err(refusal());
    }
    let route = b.state.kernel_route.as_ref().ok_or_else(refusal)?;
    if archived(route, claim).map_err(|_| refusal())? {
        return Ok(());
    }
    let filing = super::super::bmr1::qf1::filing_for_gc2(&b.state, claim)?;
    // Qf1FilingSource carries the paying transaction and outpoint. Read clocks
    // from the selected Court's FIRST_NOTICE and BMR1's exact filing receipt.
    let clock = b.state.qf1_deadlines(claim).ok_or_else(refusal)?;
    let notice_daa = if let Some(ruling) = paid {
        // Only the selected, fully paid RateClock judgment may use its
        // publication window. Never create a legacy notice on its behalf.
        if ruling.binding() != (claim, fresh) || filing.2 != p.daa_score || filing.2 < clock.accepted {
            return Err(refusal());
        }
        None
    } else {
        let split = b.state.qf1_split_refutation_notice(claim, &fresh)?;
        Some(split.or_else(|| b.state.qf1_first_notice(claim).map(|r| r.1)).ok_or_else(refusal)?)
    };
    if fresh.filing.transaction == Hash64::default()
        || fresh.filing.funding.is_none()
        || filing.1 != fresh.case
        || notice_daa.is_some_and(|notice| !timely_filing(clock.accepted, clock.notice_until, clock.hard_until, notice, filing.2, p.daa_score))
    {
        return Err(refusal());
    }
    let mut cumulative = super::super::bmr1::qf1::filing_debits(&b.state, claim, filing.0)?;
    let prefix = key(VOTE, claim);
    let mut cursor = None::<Vec<u8>>;
    let mut charged = pool_stock() as u64;
    let mut positions = 0usize;
    loop {
        use std::ops::Bound::{Excluded, Included, Unbounded};
        let route = b.state.kernel_route.as_ref().ok_or_else(refusal)?;
        let lower = cursor.take().map_or_else(|| Included((TABLE, prefix.clone())), |k| Excluded((TABLE, k)));
        let Some(((_, k), raw)) =
            route.aux.range((lower, Unbounded)).next().filter(|((t, k), _)| *t == TABLE && k.starts_with(&prefix))
        else {
            break;
        };
        let r = read_vote(raw, cfg.certification.max_positions).map_err(|_| refusal())?;
        check_vote(route, src, &r).map_err(|_| refusal())?;
        if filing.2 > r.terms.retention_until_daa || notice_daa.is_some_and(|n| n > r.terms.retention_until_daa) {
            return Err(refusal());
        }
        positions = positions
            .checked_add(r.vote.positions.len())
            .filter(|n| *n <= usize::from(cfg.certification.max_positions))
            .ok_or_else(refusal)?;
        charged = charged.checked_add(vote_cost(&r).map_err(|_| refusal())?).ok_or_else(refusal)?;
        cursor = Some(k.clone());
        for (j, pos) in r.vote.positions.iter().enumerate() {
            let off = offence(src, &r, j).map_err(|_| refusal())?;
            super::super::bmr1::qf1::collect_position(
                b,
                p,
                claim,
                case,
                filing,
                off,
                pos.reservation.resource_slot,
                r.terms.bond,
                r.first_lot.checked_add(j as u64).ok_or_else(refusal)?,
                r.terms.model,
                r.operator,
                r.terms.position_liability(j as u16).map_err(|_| refusal())?,
                r.context.frozen.execution_context_id,
                &mut cumulative,
            )?;
        }
    }
    if positions
        < usize::from(Threshold::new(cfg.certification.faults, cfg.certification.max_positions).map_err(|_| refusal())?.approvals())
    {
        return Err(refusal());
    }
    let live = super::super::palw_court_capacity_fold_v1::public_material_key(src.reservation);
    let route = b.state.kernel_route.as_ref().ok_or_else(refusal)?;
    let before = route.aux_row::<u64>(TABLE, &live).ok_or_else(refusal)?;
    let after = before.checked_sub(charged).filter(|v| *v > 0).ok_or_else(refusal)?;
    let total = permanent_stock(route).map_err(|_| refusal())?.checked_add(charged).ok_or_else(refusal)?;
    b.write_kernel_row_encoded_v1(TABLE, &live, Some(&after))?;
    b.write_kernel_row_encoded_v1(TABLE, &key(ARCHIVE, claim), Some(&charged))?;
    b.write_kernel_row_encoded_v1(TABLE, TOTAL, Some(&total))
}
pub(super) fn maybe_prune(b: &mut TransitionBuilder<'_>, claim: Option<Hash64>, panel: Hash64) -> Result<(), PalwStateV2Error> {
    let Some(claim) = claim else {
        return Ok(());
    };
    let route = b.state.kernel_route.as_ref().ok_or_else(refusal)?;
    let k = member_key(VOTE, claim, panel);
    if !archived(route, claim).map_err(|_| refusal())? && route.aux.contains_key(&(TABLE, k.clone())) {
        b.write_kernel_row(TABLE, k, None)?;
    }
    Ok(())
}
fn check_first_certificate_votes(route: &PalwKernelRouteStateV1, claim: Hash64,
    manifest: &crate::palw_gc2::profile::IsolatedGc2Manifest) -> io::Result<()> {
    if let Some(source) = super::super::gc2_certification::trace_contract_source(route, claim)? {
        let (_, first) = super::super::gc2_certification::work_with_point(route, source.subject.work_key)?
            .ok_or_else(|| invalid("dated signer union lacks a selected certificate"))?;
        let first = first.ok_or_else(|| invalid("dated signer union lacks an accepting point"))?;
        let minimum = Threshold::new(manifest.certification.faults, manifest.certification.max_positions)
            .map_err(|_| invalid("invalid P2 threshold"))?.approvals();
        let mut positions = 0usize;
        for (_, bytes) in rows(route, key(VOTE, claim)) {
            let vote = read_vote(bytes, manifest.certification.max_positions)?;
            if vote.daa < first.1 {
                return Err(invalid("selected vote predates first certificate"));
            }
            if (vote.accepted, vote.daa) == first {
                positions = positions.checked_add(vote.vote.positions.len())
                    .ok_or_else(|| invalid("first certificate position count overflows"))?;
            }
        }
        // Each panel's first vote is immutable. The union digest above
        // already checks that all of these positions are distinct.
        if positions < usize::from(minimum) {
            return Err(invalid("first accepted certificate block lacks its own threshold"));
        }
    }
    Ok(())
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    let mut voters = rows(route, VOTE.to_vec()).peekable();
    let mut archive = rows(route, ARCHIVE.to_vec()).peekable();
    let total = permanent_stock(route)?;
    let mut unions=rows(route,UNION.to_vec()).peekable();
    if voters.peek().is_none() && archive.peek().is_none() && unions.peek().is_none() && total == 0 {
        return if route.aux.contains_key(&(TABLE, TOTAL.to_vec())) { Err(invalid("empty P2 recovery total")) } else { Ok(()) };
    }
    let cfg = super::super::gc2_protocol_profile::read(route)?
        .filter(|m| m.manifest.version == 2)
        .ok_or_else(|| invalid("P2 votes lack profile"))?;
    for ((_,k),raw) in unions{
        let claim=Hash64::from_bytes(k.strip_prefix(UNION).and_then(|s|s.try_into().ok()).ok_or_else(||invalid("P2 malformed union key"))?);
        if union_digest(route,claim,cfg.manifest.certification.max_positions)?!=borsh::from_slice(raw)?{
            return Err(invalid("P2 union digest differs from exact selected signers and positions"));
        }
        check_first_certificate_votes(route, claim, &cfg.manifest)?;
    }
    for ((_, k), raw) in voters {
        let ids = k.strip_prefix(VOTE).filter(|s| s.len() == 128).ok_or_else(|| invalid("bad P2 proof key"))?;
        let claim = Hash64::from_bytes(ids[..64].try_into().unwrap());
        let src = super::super::gc2_original_receipt::read_source(route, claim)?.ok_or_else(|| invalid("P2 proof has no source"))?;
        let r = read_vote(raw, cfg.manifest.certification.max_positions)?;
        if !route.aux.contains_key(&(TABLE,key(UNION,claim))) || ids[64..] != r.vote.panel.as_bytes() {
            return Err(invalid("P2 proof has different voter"));
        }
        check_vote(route, &src, &r)?;
    }
    let mut restored = 0u64;
    for ((_, k), raw) in archive {
        let claim =
            Hash64::from_bytes(k.strip_prefix(ARCHIVE).and_then(|s| s.try_into().ok()).ok_or_else(|| invalid("bad P2 archive key"))?);
        let expected = borsh::from_slice::<u64>(raw)?;
        let src = super::super::gc2_original_receipt::read_source(route, claim)?.ok_or_else(|| invalid("P2 archive has no source"))?;
        let refutation = super::super::qf1_terminal_court::checked_first_refutation(route, claim)
            .map_err(invalid)?
            .ok_or_else(|| invalid("P2 archive lacks its original selected computational refutation"))?;
        let filing = super::super::bmr1::qf1::filing_from_route(route, claim)?;
        if filing.1 != refutation.case || refutation.filing.funding.is_none() || refutation.filing.transaction == Hash64::default() {
            return Err(invalid("P2 archive has another Court filing"));
        }
        let mut cumulative = super::super::bmr1::qf1::filing_debits_from_route(route, claim, filing.0)?;
        let split = super::super::bmr1::qf1::split_from_route(route, claim)?;
        let mut bytes = pool_stock() as u64;
        let mut count = 0usize;
        for (_, v) in rows(route, key(VOTE, claim)) {
            let r = read_vote(v, cfg.manifest.certification.max_positions)?;
            bytes = bytes.checked_add(vote_cost(&r)?).ok_or_else(|| invalid("P2 archive stock overflow"))?;
            for j in 0..r.vote.positions.len() {
                let debit = detail(route, &src, &r, j)?.ok_or_else(|| invalid("missing P2 signer recovery"))?;
                let next = cumulative.checked_add(u128::from(debit.principal_debit)).ok_or_else(|| invalid("P2 cumulative debit overflow"))?;
                let share = split.individual_share(cumulative, debit.principal_debit);
                if (debit.evidence, debit.evidence_case, debit.filing_daa) != filing || debit.decision != refutation.decision
                    || debit.case != refutation.case || u128::from(debit.finder_reserve) != share {
                    return Err(invalid("P2 Court recovery or cumulative reporter entitlement differs on restore"));
                }
                cumulative = next;
                count += 1;
            }
        }
        if count
            < usize::from(
                Threshold::new(cfg.manifest.certification.faults, cfg.manifest.certification.max_positions)
                    .map_err(|_| invalid("invalid GC2 threshold"))?
                    .approvals(),
            )
            || bytes != expected
        {
            return Err(invalid("P2 archived source coverage differs"));
        }
        restored = restored.checked_add(expected).ok_or_else(|| invalid("P2 permanent stock overflow"))?;
    }
    if restored != total {
        return Err(invalid("P2 permanent stock differs from its proofs"));
    }
    Ok(())
}
pub(in crate::palw_state_v2) fn replay_evidence(
    s: &PalwChainStateV2,
    d: &super::super::PalwStateDeltaV2,
    revert: bool,
) -> Result<(), PalwStateV2Error> {
    let Some(route) = s.kernel_route.as_ref() else {
        return Ok(());
    };
    let mut archive_changed = false;
    for entry in &d.entries {
        let super::super::PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else {
            continue;
        };
        if let Some(id) = k.strip_prefix(VOTE) {
            if id.len() != 128 || old.is_some() == new.is_some() {
                return Err(refusal());
            }
            if let Some(raw) = new {
                let r = read_vote(raw, u16::MAX).map_err(|_| refusal())?;
                if r.accepted != d.point.block || r.daa != d.point.daa_score {
                    return Err(refusal());
                }
            }
            let raw = if revert { old } else { new };
            if let Some(raw) = raw {
                let claim = Hash64::from_bytes(id[..64].try_into().map_err(|_| refusal())?);
                let cfg = s.gc2_protocol_manifest().map_err(|_| refusal())?.ok_or_else(refusal)?;
                let src = s.gc2_original_source(claim).map_err(|_| refusal())?.ok_or_else(refusal)?;
                check_vote(route, &src, &read_vote(raw, cfg.certification.max_positions).map_err(|_| refusal())?)
                    .map_err(|_| refusal())?;
            }
        }
        if let Some(id)=k.strip_prefix(UNION) {
            let claim=Hash64::from_bytes(id.try_into().map_err(|_|refusal())?);
            let current=route.aux.get(&(TABLE,k.clone()));
            if current.is_some() {
                let cfg=s.gc2_protocol_manifest().map_err(|_|refusal())?.ok_or_else(refusal)?;
                let sum=union_digest(route,claim,cfg.certification.max_positions).map_err(|_|refusal())?;
                if current.and_then(|v|borsh::from_slice::<(u16,Hash64)>(v).ok())!=Some(sum){return Err(refusal());}
                check_first_certificate_votes(route, claim, &cfg).map_err(|_| refusal())?;
            }else if rows(route,key(VOTE,claim)).next().is_some(){return Err(refusal());}
        }
        if let Some(id)=k.strip_prefix(super::super::gc2_certification::WORK)
            && !revert && new.is_some() && s.gc2_protocol_manifest().map_err(|_|refusal())?.is_some_and(|m|m.version==2){
                let work=Hash64::from_bytes(id.try_into().map_err(|_|refusal())?);
                let c=s.gc2_selected_certification_receipt(work).map_err(|_|refusal())?.ok_or_else(refusal)?;
                if !route.aux.contains_key(&(TABLE,key(UNION,c.original))){return Err(refusal());}
        }
        // The recovery stock is permanent on this branch. Undo traverses
        // the same forward delta, so its old/new orientation is unchanged.
        if k.starts_with(ARCHIVE) && (old.is_some() || new.is_none()) {
            return Err(refusal());
        }
        archive_changed |= k.starts_with(ARCHIVE) || k == TOTAL;
    }
    if archive_changed { validate_snapshot(route).map_err(|_| refusal())?; }
    Ok(())
}

#[cfg(test)]
#[path="signed_fixture.rs"]
pub(in crate::palw_state_v2) mod signed_fixture;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn p2_notice_and_filing_recheck_the_signed_inclusive_deadlines_at_adjudication() {
        assert!(timely_filing(4, 10, 21, 10, 21, 25));
        assert!(timely_filing(4, 10, 21, 4, 4, 4));
        assert!(!timely_filing(4, 10, 21, 3, 10, 21));
        assert!(!timely_filing(4, 10, 21, 11, 21, 25));
        assert!(!timely_filing(4, 10, 21, 10, 22, 25));
        assert!(!timely_filing(4, 10, 21, 10, 9, 21));
        assert!(!timely_filing(4, 10, 21, 10, 21, 20));
    }
    #[test]
    fn gc2_p2_evidence_preflights_exact_position_count_and_charges_each_possible_recovery() {
        let empty = vec![0u8; BOUND];
        assert!(read_vote(&empty, 4).is_err());
        let mut one = vec![0u8; BOUND + POSITION_BYTES];
        let at = BOUND - 4627 - 4;
        one[at..at + 4].copy_from_slice(&4u32.to_le_bytes());
        assert!(read_vote(&one, 4).is_err());
        assert!(member_stock(4).unwrap() > member_stock(3).unwrap() + POSITION_BYTES as u64);
        assert_eq!(pool_stock(), cell(ARCHIVE.len() + 64, 8) + cell(TOTAL.len(), 8) + cell(UNION.len()+64,66));
    }
}
