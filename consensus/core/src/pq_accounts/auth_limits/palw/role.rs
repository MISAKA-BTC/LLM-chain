//! ROLE freeze and assignment reopen one common qualification at a time.
//! Count on the selected parent before the native verifier opens the same
//! transcripts. This read grants no lease, role, publication or release.
use super::{SIG, Usage, invalid, ready, release, releases, seats};
use crate::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        common_role::{CommonRoleTerms, RoleSource, handover::generation::edge_contract::anchor::role_lock},
        rebootstrap::HolderLease,
        verify_accepted_body, vss_public,
    },
    pq_accounts::auth_limits::Block,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use std::io;

pub(super) fn price(raw: &[u8]) -> io::Result<Option<Usage>> {
    let Some((tag, body)) = raw.split_first_chunk::<8>() else { return Ok(None) };
    let usage = match tag {
        crate::palw_state_v2::tb1_booking_carrier::TAG => {
            seats(crate::palw_state_v2::tb1_booking_carrier::authorization_shape(raw)?.2)?
        }

        b"TB1LSE01" => {
            let (lease, signature) = body.split_first_chunk::<2500>().ok_or_else(invalid)?;
            // The lease owner signs with its bond key. The embedded
            // 1952-byte holder key is not a possession proof.
            borsh::from_slice::<HolderLease>(lease).map_err(|_| invalid())?;
            if signature.len() != SIG {
                return Err(invalid());
            }
            seats(1)?
        }
        b"TB1LEND1" if body.len() == 64 => Usage::default(),
        b"TB1CRF01" => {
            borsh::from_slice::<CommonRoleTerms>(body.get(64..).ok_or_else(invalid)?).map_err(|_| invalid())?;
            Usage::default()
        }
        b"TB1CRA01" if body.len() == 128 => Usage::default(),
        b"TB1LEND1" | b"TB1CRA01" => return Err(invalid()),
        _ => return Ok(None),
    };
    Ok(Some(usage))
}

#[derive(Clone, Copy)]
enum Clock {
    Blue([u64; 5]),
    Edges([u64; 4]),
}
impl Clock {
    // Get the preceding cut by following actual parent links. A jump
    // over a Blue boundary is invalid there, and legal for an edge lane.
    fn preceding(
        &self,
        phase: usize,
        mut id: Hash64,
        mut header: impl FnMut(Hash64) -> io::Result<(u64, Hash64)>,
    ) -> io::Result<(Hash64, u64)> {
        let (steps, blue) = match self {
            Self::Blue(b) => (b[phase + 1].checked_sub(b[phase]).ok_or_else(invalid)?, Some((b[phase], b[phase + 1]))),
            Self::Edges(e) => (e[phase], None),
        };
        let mut next = None;
        for i in 0..=steps {
            let (score, parent) = header(id)?;
            if next.is_some_and(|last| score >= last) {
                return Err(invalid());
            }
            if let Some((start, end)) = blue {
                if score < start || i == 0 && score != end {
                    return Err(invalid());
                }
                if score == start && i != 0 {
                    return Ok((id, i));
                }
            } else if i == steps && i != 0 {
                return Ok((id, i));
            }
            id = parent;
            next = Some(score);
        }
        Err(invalid())
    }
}

fn selected_body(native: &dyn ConsensusApi, id: Hash64) -> io::Result<crate::block::Block> {
    let block = native.get_block(id).map_err(io::Error::other)?;
    verify_accepted_body(&block, id).map_err(|_| io::ErrorKind::WouldBlock)?;
    Ok(block)
}

fn matches_phase(payload: &[u8], round: Hash64, start: Hash64, phase: usize) -> bool {
    if phase == 3 {
        payload.starts_with(ready::COMMON_READY_TAG) && payload.get(12..76) == Some(round.as_byte_slice())
    } else {
        payload.starts_with(vss_public::COMMON_TAG)
            && payload.get(8..72) == Some(round.as_byte_slice())
            && payload.get(72..136) == Some(start.as_byte_slice())
            && payload.get(144) == Some(&(phase as u8))
    }
}

// apply_public never attempts a reveal without a preceding complaint
// by that holder to that dealer. Consistency also needs a complaint.
// Before verification, any correctly shaped complaint could succeed.
// Do not use this mask to collapse repeat attempts or to mark a vote valid.
#[derive(Default)]
struct Qualification {
    complainants: [u8; 4],
    checks: usize,
}

impl Qualification {
    fn row(&mut self, payload: &[u8], round: Hash64, start: Hash64, phase: usize) -> io::Result<()> {
        if !matches_phase(payload, round, start, phase) {
            return Ok(());
        }
        if phase == 3 {
            if super::price(payload)?.checks != 1 {
                return Err(invalid());
            }
        } else {
            use super::fast_cycle::{CommonPhase, common};
            match common(payload.strip_prefix(vss_public::COMMON_TAG).ok_or_else(invalid)?)? {
                CommonPhase::Complaint { dealer, sender } => self.complainants[dealer] |= 1 << sender,
                CommonPhase::Reveal { dealer, holder } if self.complainants[dealer] & (1 << holder) == 0 => return Ok(()),
                CommonPhase::Consistency { dealer } if self.complainants[dealer] == 0 => return Ok(()),
                _ => {}
            }
        }
        self.checks = self.checks.checked_add(1).ok_or_else(invalid)?;
        seats(self.checks)?;
        Ok(())
    }
}

// Walk the four boundaries backwards, then read the phases in protocol
// order. Only descriptors are retained, never a span-sized body vector.
fn qualification(native: &dyn ConsensusApi, mut cut: Hash64, round: Hash64, clock: Clock) -> io::Result<u64> {
    let mut phases = [(Hash64::default(), Hash64::default(), 0); 4];
    for phase in (0..4).rev() {
        let (start, depth) = clock.preceding(phase, cut, |id| {
            let h = native.get_header(id).map_err(io::Error::other)?;
            if h.hash != id || crate::hashing::header::hash(&h) != id {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let parent = native.get_selected_parent_hash(id).map_err(io::Error::other)?;
            if !h.direct_parents().contains(&parent) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok((h.blue_score, parent))
        })?;
        phases[phase] = (start, cut, depth);
        cut = start;
    }
    let mut quote = Qualification::default();
    for (phase, (start, mut cursor, depth)) in phases.into_iter().enumerate() {
        for _ in 0..depth {
            let block = selected_body(native, cursor)?;
            for tx in block.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE) {
                quote.row(&tx.payload, round, start, phase)?;
            }
            cursor = native.get_selected_parent_hash(cursor).map_err(io::Error::other)?;
        }
        if cursor != start {
            return Err(io::ErrorKind::WouldBlock.into());
        }
    }
    Ok(quote.checks as u64)
}

// accepted_with_opening calls selected() independently at the tip and
// the handover block. Each view reopens all three predecessor votes.
// On the first edge replay ordinal() also visits both the original
// recovery and its accepting child. A frozen ROLE assignment instead
// uses role_lock::reopen, which has no ordinal() pass.
fn edge_checks(freeze: bool, origin_votes: Option<u64>) -> io::Result<u64> {
    let original = match (freeze, origin_votes) {
        (true, Some(n @ 3..=4)) => n,
        (true, Some(_)) => return Err(invalid()),
        _ => 0,
    };
    Ok((3 + original) * 2)
}

fn edge_authorizations(state: &PalwChainStateV2, assignment: Hash64, freeze: bool) -> io::Result<u64> {
    let mut origin_votes = None;
    if freeze {
        let decision = state.tb1_generation_decision(assignment)?.ok_or_else(invalid)?;
        let first = state.tb1_common_initial_recovery()?.ok_or_else(invalid)?;
        if decision.predecessor == first.terms.assignment() {
            let packet = state.tb1_cohort_certificate(decision.predecessor)?.ok_or(io::ErrorKind::WouldBlock)?;
            if !packet.starts_with(crate::palw_tb1::common_rebootstrap::KEY_BOUND_TAG) {
                return Err(invalid());
            }
            origin_votes = Some(super::common::price(&packet)?.ok_or_else(invalid)?.checks);
        }
    }
    edge_checks(freeze, origin_votes)
}

impl PalwChainStateV2 {
    /// The carrier's static quote already checked the full frame. Both
    /// paid_close::check paths reopen the same handover as a fee grant,
    /// but PANEL must follow the selected EXEC receipt to its preparation.
    pub fn tb1_close_rechecks_v1(&self, payload: &[u8]) -> io::Result<u64> {
        use crate::palw_tb1::{exec_close_carrier::EXEC_CLOSE_CARRIER_TAG, freeze::Tb1MiningClosure, panel_policy::PANEL_CLOSE_TAG};
        use borsh::BorshDeserialize;
        let preparation = if let Some(mut body) = payload.strip_prefix(EXEC_CLOSE_CARRIER_TAG) {
            // Fixed-size Borsh prefix, in the order of ExecCloseCarrier::read_prefix.
            Tb1MiningClosure::deserialize(&mut body)?;
            Hash64::from_bytes(*body.first_chunk::<64>().ok_or_else(invalid)?)
        } else if let Some(body) = payload.strip_prefix(PANEL_CLOSE_TAG) {
            let close = Hash64::from_bytes(*body.first_chunk::<64>().ok_or_else(invalid)?);
            // Without an accepted EXEC the native verifier cannot reach
            // paid_close::check. No replacement may come from a later tip.
            let Some(receipt) = self.tb1_exec_close_receipt(close) else { return Ok(0) };
            receipt.preparation_for(close).ok_or_else(invalid)?
        } else {
            return Err(invalid());
        };
        match self.tb1_common_prepared_epoch(preparation)? {
            Some(epoch) if epoch.has_selected_joint() => edge_authorizations(self, epoch.assignment, true),
            _ => Ok(0),
        }
    }

    pub fn tb1_fee_rechecks_v1(&self, params: &Params, daa: u64) -> io::Result<Option<u64>> {
        self.tb1_scoped_grant_origin(params, daa)?.map(|assignment| edge_authorizations(self, assignment, true)).transpose()
    }
}

impl Block {
    pub fn reserve_common_role_v1(
        &mut self,
        params: &Params,
        state: &PalwChainStateV2,
        native: &dyn ConsensusApi,
        trigger: &Transaction,
        daa: u64,
    ) -> io::Result<()> {
        if trigger.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE || !params.palw_tb1_common_roles_active_at(daa) {
            return Err(invalid());
        }
        let source = RoleSource::selected(state)?.ok_or_else(invalid)?;
        if !matches!(&source, RoleSource::Common(_)) {
            return Err(invalid());
        } // ML-DSA-65 has no price.
        let parent = state.last_point().ok_or(io::ErrorKind::WouldBlock)?.block;
        let (tag, body) = trigger.payload.split_first_chunk::<8>().ok_or_else(invalid)?;
        use crate::palw_state_v2::tb1_booking_carrier as booking;
        if tag == booking::TAG {
            let (previous, assignment, _) = booking::authorization_shape(&trigger.payload)?;
            if previous != parent
                || assignment != source.plan_id()
                || !booking::enabled(params, daa)
                || !role_lock::applies(params, state, &source)?
            {
                return Err(invalid());
            }
            // prepare_in_view first rechecks the selected handover before
            // replay_lanes enters accepted_with_opening and ordinal.
            let n = edge_authorizations(state, source.plan_id(), true)?.checked_add(3).ok_or_else(invalid)?;
            return self.reserve_ml_recheck(trigger, n);
        }
        let (cut, rest) = body.split_first_chunk::<64>().ok_or_else(invalid)?;
        let cut = Hash64::from_bytes(*cut);
        if !native.is_chain_ancestor_of(cut, parent).map_err(io::Error::other)? {
            return Err(invalid());
        }
        let frozen = state.tb1_common_role_freeze(source.round())?;
        let releases_n = match (tag, frozen) {
            (b"TB1CRF01", None) => 0,
            (b"TB1CRA01", Some(freeze)) if cut == freeze.ready_cut => {
                let batch = Hash64::from_bytes(rest.try_into().map_err(|_| invalid())?);
                if !native.is_chain_ancestor_of(batch, parent).map_err(io::Error::other)? {
                    return Err(invalid());
                }
                let original = selected_body(native, batch)?;
                let mut rows = original
                    .transactions
                    .iter()
                    .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
                    .filter_map(|tx| tx.payload.strip_prefix(release::COMMON_BATCH_TAG));
                let usage = releases(rows.next().ok_or_else(invalid)?, true)?;
                if rows.next().is_some() || usage.checks > 4 {
                    return Err(invalid());
                }
                usage.checks
            }
            _ => return Err(invalid()),
        };
        let (round, clock, authorities) = if role_lock::applies(params, state, &source)? {
            let (ids, _, _, terms, _) = state.tb1_edge_replay_input(source.plan_id())?;
            let lane = terms.role.lane;
            if lane.max_edges > 1_000_000
                || lane.phase_edges.into_iter().try_fold(0u64, u64::checked_add).is_none_or(|span| span > lane.max_edges)
            {
                return Err(invalid());
            }
            (ids[7], Clock::Edges(lane.phase_edges), edge_authorizations(state, source.plan_id(), tag == b"TB1CRF01")?)
        } else {
            let [a, b, c, d, e, _] = source.schedule().vss_and_freeze_blue;
            (source.round(), Clock::Blue([a, b, c, d, e]), 0)
        };
        let reopened = qualification(native, cut, round, clock)?;
        self.reserve_ml_recheck(
            trigger,
            reopened.checked_add(releases_n).and_then(|n| n.checked_add(authorities)).ok_or_else(invalid)?,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pq_accounts::auth_limits::{Scheme, native_static};
    fn carrier(tag: &[u8; 8], width: usize) -> Transaction {
        let mut p = tag.to_vec();
        p.resize(8 + width, 0);
        Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, p)
    }
    #[test]
    fn lease_uses_one_owner_and_release_identifiers_are_not_signatures() {
        for (tag, width, n) in [(b"TB1LSE01", 2500 + SIG, 1), (b"TB1LEND1", 64, 0), (b"TB1CRF01", 64 + 164, 0), (b"TB1CRA01", 128, 0)]
        {
            assert_eq!(native_static(&carrier(tag, width)).unwrap(), Scheme::MlDsa87.cost().times(n).unwrap());
            assert!(native_static(&carrier(tag, width + 1)).is_err());
            assert!(native_static(&carrier(tag, width - 1)).is_err());
        }
        // The holder's ML-DSA-65 authority is outside this price table.
        assert!(native_static(&carrier(b"TB1LSE01", 2500 + 3309)).is_err());
    }
    #[test]
    fn role_source_and_selected_tip_are_independent_authorization_reads() {
        assert_eq!(edge_checks(true, Some(3)).unwrap(), 12);
        assert_eq!(edge_checks(true, Some(4)).unwrap(), 14);
        assert_eq!(edge_checks(true, None).unwrap(), 6);
        assert_eq!(edge_checks(false, Some(4)).unwrap(), 6);
        assert!(edge_checks(true, Some(2)).is_err());
        let checks = |freeze, origin| edge_checks(freeze, origin).unwrap() as usize;
        // Nine Ready, one fee input, plus the authenticated history.
        assert!(seats(9 + 1 + checks(true, None)).is_ok());
        assert!(seats(9 + 1 + checks(true, Some(3))).is_err());
        // The signed release batch is opened by the assignment.
        assert!(seats(9 + 1 + 3 + checks(false, None)).is_err());
        // EBK01 requires an extra three-seat read, payer(s) and input.
        assert!(seats(1 + 2 + 3 + checks(true, Some(3))).is_ok());
        assert!(seats(1 + 3 + 3 + checks(true, Some(3))).is_err());
        assert!(seats(1 + 1 + 3 + checks(true, Some(4))).is_err());
    }
    #[test]
    fn close_replay_shares_its_source_limit_with_all_selected_enrollments() {
        let state = PalwChainStateV2::genesis();
        // An empty EXEC still has the full closure, preparation and qualified pair.
        let exec = carrier(b"TB1EXC01", 6 * 64 + 5 * 8 + 1 + 2 * 64 + 2);
        assert_eq!(state.tb1_close_rechecks_v1(&exec.payload).unwrap(), 0);
        assert!(state.tb1_close_rechecks_v1(b"TB1EXC01").is_err());
        assert!(state.tb1_close_rechecks_v1(b"TB1PNC01").is_err());
        assert_eq!(state.tb1_close_rechecks_v1(&carrier(b"TB1PNC01", 64).payload).unwrap(), 0);
        let mut meter = Block::default();
        meter.reserve_native(&exec).unwrap();
        let edge = edge_checks(true, Some(3)).unwrap();
        assert!(meter.reserve_ml_recheck(&exec, edge + 9).is_err());
        assert_eq!(meter.used().checks, 0);
        meter.reserve_ml_recheck(&exec, edge + 6).unwrap();
        assert_eq!(meter.used().checks, 18);
    }
    #[test]
    fn scoped_fee_origin_is_one_system_operation_in_the_same_block() {
        let p = &crate::config::params::MAINNET_PARAMS;
        assert_eq!(PalwChainStateV2::genesis().tb1_fee_rechecks_v1(p, 10).unwrap(), None);
        let (fee, prefix) = (edge_checks(true, Some(4)).unwrap(), Scheme::MlDsa87.cost().times(18).unwrap());
        for _ in 0..2 {
            let mut meter = Block::default();
            for _ in 0..15 {
                meter.reserve(prefix, Default::default()).unwrap().finish().unwrap();
            }
            meter.reserve(Scheme::MlDsa87.cost().times(6).unwrap(), Default::default()).unwrap().finish().unwrap();
            meter.reserve(Scheme::MlDsa87.cost().times(fee).unwrap(), Default::default()).unwrap().finish().unwrap();
            assert_eq!(meter.used().checks, 290);
            assert!(meter.reserve(Scheme::MlDsa87.cost(), Default::default()).is_err());
            assert_eq!(meter.used().checks, 290);
        }
    }
    #[test]
    fn role_predecessors_keep_original_edges_and_blue_gaps_distinct() {
        let h = Hash64::from_u64_word;
        let steps = |id| {
            if id == h(3) {
                Ok((15, h(2)))
            } else if id == h(2) {
                Ok((11, h(1)))
            } else {
                Ok((10, h(0)))
            }
        };
        let edges = Clock::Edges([1, 1, 1, 2]);
        assert_eq!(edges.preceding(3, h(3), steps).unwrap(), (h(1), 2));
        assert_eq!(Clock::Blue([1, 3, 5, 11, 15]).preceding(3, h(3), steps).unwrap(), (h(2), 1));
        assert!(Clock::Blue([1, 3, 5, 12, 15]).preceding(3, h(3), steps).is_err());
        assert!(edges.preceding(3, h(3), |_| Ok((15, h(2)))).is_err());
        let missing = edges.preceding(3, h(3), |_| Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(edges.preceding(3, h(3), steps).unwrap(), (h(1), 2));
    }
    #[test]
    fn selected_vss_only_reopens_reachable_reveals_and_preserves_repeat_attempts() {
        use crate::palw_tb1::{Tb1Field, vss_public::VssBroadcast};
        let h = Hash64::from_u64_word;
        let round = h(7);
        let wire = |phase, dealer, sender, message| {
            let mut v = vss_public::common_broadcast_message(&round.as_bytes(), dealer, sender, h(phase), message);
            v.extend([0; SIG]);
            v
        };
        let zero = Tb1Field::from_bytes(&[0; 66]).unwrap();
        let line = [zero; 2];
        let complaint = wire(0, 2, 1, VssBroadcast::Complaint { peer: 0, row_at_peer: zero, column_at_peer: zero });
        let reveal = |dealer, holder| wire(1, dealer, dealer, VssBroadcast::Reveal { holder, row: &line, column: &line });
        let consistent = wire(2, 2, 3, VssBroadcast::Consistent);
        let mut ready = carrier(ready::COMMON_READY_TAG, ready::COMMON_READY_PACKET_BYTES - 8).payload;
        ready[8..12].copy_from_slice(&64u32.to_be_bytes());
        ready[12..76].copy_from_slice(round.as_byte_slice());
        for selected in [false, true, false] {
            let mut quote = Qualification::default();
            for _ in 0..2 {
                quote.row(&complaint, round, if selected { h(0) } else { h(6) }, 0).unwrap();
            }
            quote.row(&reveal(2, 0), round, h(1), 1).unwrap();
            quote.row(&reveal(3, 1), round, h(1), 1).unwrap();
            quote.row(&reveal(2, 1), round, h(1), 1).unwrap();
            quote.row(&consistent, round, h(2), 2).unwrap();
            quote.row(&ready, round, h(3), 3).unwrap();
            assert_eq!(quote.checks, if selected { 5 } else { 1 });
            // An unrelated branch cannot inherit this mask or discount
            // a repeat Ready by the same sender after an invalid row.
            quote.row(&ready, round, h(3), 3).unwrap();
            assert_eq!(quote.checks, if selected { 6 } else { 2 });
        }
    }

    #[test]
    fn role_ready_and_mandatory_input_share_transaction_and_full_block_on_replay() {
        use crate::{
            pq_accounts::native,
            tx::{TransactionInput, TransactionOutpoint},
        };
        let mut script = native::MAGIC.to_vec();
        script.resize(script.len() + misaka_pq_auth::account::KEY_PAIR_BYTES + SIG, 0);
        let input = TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(8), 0), script, 0, 1);
        let raw = carrier(b"TB1CRA01", 128).payload;
        let tx = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, raw);
        let unit = Scheme::MlDsa87.cost();
        for _ in 0..2 {
            let mut meter = Block::default();
            for _ in 0..15 {
                meter.reserve(unit.times(18).unwrap(), Default::default()).unwrap().finish().unwrap();
            }
            meter.reserve(unit.times(2).unwrap(), Default::default()).unwrap().finish().unwrap();
            meter.reserve_native(&tx).unwrap();
            // Two 9-vote qualifications fit in isolation but not with the payer.
            assert!(meter.reserve_ml_recheck(&tx, 18).is_err());
            assert_eq!(meter.used(), unit.times(273).unwrap());
            meter.reserve_ml_recheck(&tx, 17).unwrap();
            assert_eq!(meter.used(), unit.times(290).unwrap());
            assert!(meter.reserve_native(&tx).is_err());
            assert_eq!(meter.used(), unit.times(290).unwrap());
        }
    }

    #[test]
    fn successor_ready_and_public_phase_cannot_borrow_common_prices() {
        use crate::palw_tb1::vss_public::successor_ready::JOINT_READY_TAG;
        let mut ready = carrier(b"TB1RDY02", ready::READY_MESSAGE_BYTES + 3309);
        ready.payload[8..12].copy_from_slice(&64u32.to_be_bytes());
        let mut public = carrier(b"TB1VSP02", 2 * 64 + 9 + 3309);
        public.payload[144] = 2;
        for tx in [ready, public, carrier(JOINT_READY_TAG, 64), carrier(b"TB1PRE01", 2 + 10_520)] {
            let mut meter = Block::default();
            assert!(meter.reserve_native(&tx).is_err());
            assert_eq!(meter.used(), Usage::default());
        }
        for tag in [b"TB1RDY01", ready::COMMON_READY_TAG] {
            let mut paid = carrier(tag, ready::READY_MESSAGE_BYTES + SIG);
            paid.payload[8..12].copy_from_slice(&64u32.to_be_bytes());
            assert_eq!(native_static(&paid).unwrap(), Scheme::MlDsa87.cost());
        }
    }

    #[test]
    fn role_reopening_excludes_other_rounds_and_counts_ready_and_release_together() {
        let round = Hash64::from_u64_word(2);
        let cut = Hash64::from_u64_word(3);
        let mut v = vss_public::common_broadcast_message(&round.as_bytes(), 0, 0, cut, vss_public::VssBroadcast::Consistent);
        v.extend([0; SIG]);
        assert!(matches_phase(&v, round, cut, 2));
        assert!(!matches_phase(&v, cut, round, 2));
        assert!(!matches_phase(&v, round, round, 2));
        assert!(!matches_phase(&v, round, cut, 3));
        let mut ready = carrier(ready::COMMON_READY_TAG, ready::COMMON_READY_PACKET_BYTES - 8).payload;
        ready[8..12].copy_from_slice(&64u32.to_be_bytes());
        ready[12..76].copy_from_slice(round.as_byte_slice());
        assert!(matches_phase(&ready, round, cut, 3));
        assert!(!matches_phase(&ready, cut, cut, 3));
        let tx = carrier(b"TB1CRA01", 128);
        let mut meter = Block::default();
        meter.reserve_native(&tx).unwrap();
        meter.reserve_ml_recheck(&tx, 14 + 4).unwrap();
        let charged = meter.used();
        assert_eq!(charged, Scheme::MlDsa87.cost().times(18).unwrap());
        assert!(meter.reserve_ml_recheck(&tx, 15 + 4).is_err());
        assert_eq!(meter.used(), charged);
    }
}
