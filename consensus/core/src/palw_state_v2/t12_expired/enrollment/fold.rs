//! A block-bound, in-memory result. No deserializer, raw writes supplied
//! by the caller, wallet conversion or live T12 decoder. The native fold
//! must repeat the economic operations against its own working state.
use super::super::{
    Incident, authorization, common_keys_row,
    origin::START,
    proposal::{self, RECORD},
};
use super::*;
use crate::{
    palw_state_v2::{PalwDeltaEntryV2 as Entry, PalwStateV2Error as Error, qf1_terminal_court::common_key_point_row},
    palw_tb1::stage_capacity::Allocation,
};
use std::sync::Arc;

const REFUSED: Error = Error::DeltaMismatch("T12 enrollment differs from checked block or native reservation");

#[derive(Clone)]
pub struct CheckedEnrollment(Arc<Bound>);
struct Bound {
    parent: PalwBlockContextV2,
    root: Hash64,
    point: PalwBlockContextV2,
    release_v2: bool,
    draft: Draft,
    // Hash all four receipt slots, including explicit absence. A prefix
    // may have updated unrelated objects but must not change these inputs.
    prior: [Option<Hash64>; 4],
    booking: Option<(Allocation, usize)>,
    entries: Vec<Entry>,
}

fn slots(state: &PalwChainStateV2, draft: &Draft) -> io::Result<[Option<Hash64>; 4]> {
    use sha3::{Digest, Sha3_512};
    rows::check(state, draft, None)?;
    let map = &state.kernel_route.as_ref().ok_or_else(invalid)?.aux;
    Ok(std::array::from_fn(|i| {
        map.get(&(TABLE, key(draft.incident, i as u8))).map(|v| Hash64::from_bytes(Sha3_512::digest(v).into()))
    }))
}

pub(super) fn verify(
    set: Enrollment<'_>,
    params: &Params,
    state: &PalwChainStateV2,
    at: &PalwBlockContextV2,
    extras: &PalwTransitionExtrasV1,
    rule: Hash64,
    tx: &Transaction,
    unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> io::Result<(EnrollmentReview, CheckedEnrollment)> {
    let draft = set.parts.draft;
    if tx.payload.starts_with(CLOSE) {
        let incident = super::super::selected(params, state)?.ok_or_else(invalid)?;
        return close(set, params, state, at, extras, rule, tx, unspent, &incident);
    }
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err(invalid()) };
    let mut b = TransitionBuilder::try_new(state, &bundle.state, false, false, false, false, extras).map_err(io::Error::other)?;
    let review = set.stage(&mut b, at, tx)?;
    let EnrollmentReview::Part { seat, .. } = review else { return Err(invalid()) };
    let checked = seal(state, at, draft, b, None, vec![key(draft.incident, seat)])?;
    Ok((review, checked))
}

fn close(
    set: Enrollment<'_>,
    params: &Params,
    state: &PalwChainStateV2,
    at: &PalwBlockContextV2,
    extras: &PalwTransitionExtrasV1,
    rule: Hash64,
    tx: &Transaction,
    unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
    incident: &Incident,
) -> io::Result<(EnrollmentReview, CheckedEnrollment)> {
    let draft = set.parts.draft;
    let opening = set.opening(tx)?;
    let prepared = proposal::prepare(params, state, at, extras, incident, rule, draft, unspent)?;
    let allocation = prepared.allocation.clone();
    let (review, b) = prepared.apply(set.parts.packets()?, Some(opening))?;
    rows::check(&b.state, draft, Some(incident))?;
    let id = review.contract;
    let keyed = |prefix: &[u8]| [prefix, id.as_byte_slice()].concat();
    // proposal::record appends the contract reference before consuming
    // the old authority. Keep the actual delta order, not key sort order.
    let mut keys = vec![keyed(RECORD), incident.consumption_key()];
    for i in 0..4 {
        keys.push(common_keys_row(id, i));
        keys.push(common_key_point_row(id, i));
    }
    keys.extend([keyed(authorization::AUTHORITY), keyed(START)]);
    let checked = seal(state, at, draft, b, Some(allocation), keys)?;
    Ok((EnrollmentReview::Close(review), checked))
}

fn seal(
    state: &PalwChainStateV2,
    at: &PalwBlockContextV2,
    draft: &Draft,
    b: TransitionBuilder<'_>,
    allocation: Option<Allocation>,
    keys: Vec<Vec<u8>>,
) -> io::Result<CheckedEnrollment> {
    let boundary = b.entries.len().checked_sub(keys.len()).ok_or_else(invalid)?;
    if allocation.is_some() != (boundary > 0) {
        return Err(invalid());
    }
    // After the financial prefix the only permitted writes are the exact
    // new receipt, or the twelve append-only origin records in native order.
    for (entry, expected) in b.entries[boundary..].iter().zip(keys) {
        if !matches!(entry, Entry::KernelRouteRow { table: TABLE, key, old: None, new: Some(_) } if key == &expected) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected T12 enrollment journal order or overwrite"));
        }
    }
    let prior = slots(state, draft)?;
    if allocation.is_some() && prior.iter().any(Option::is_none) {
        return Err(invalid());
    }
    Ok(CheckedEnrollment(Arc::new(Bound {
        parent: *state.last_point().ok_or_else(invalid)?,
        root: state.state_root(),
        point: *at,
        release_v2: b.extras.common_role_release_v2,
        draft: draft.clone(),
        prior,
        booking: allocation.map(|a| (a, boundary)),
        entries: b.entries,
    })))
}

impl CheckedEnrollment {
    pub(in crate::palw_state_v2) fn check_parent(&self, state: &PalwChainStateV2) -> Result<(), Error> {
        if state.last_point() != Some(&self.0.parent) || state.state_root() != self.0.root {
            return Err(REFUSED);
        }
        Ok(())
    }

    // The outer transition owns rollback. Never catch a rejection and
    // continue with a partially modified builder.
    pub(in crate::palw_state_v2) fn fold(
        self,
        b: &mut TransitionBuilder<'_>,
        parent: Option<Hash64>,
        at: &PalwBlockContextV2,
    ) -> Result<(), Error> {
        let c = &*self.0;
        if !b.extras.testnet_common_tb1
            || b.extras.common_role_release_v2 != c.release_v2
            || parent != Some(c.parent.block)
            || b.state.last_point() != Some(&c.parent)
            || at != &c.point
            || slots(&b.state, &c.draft).map_err(|_| REFUSED)? != c.prior
        {
            return Err(REFUSED);
        }
        let begin = b.entries.len();
        let mut skip = 0;
        if let Some((allocation, n)) = &c.booking {
            let id = c.draft.id().map_err(|_| REFUSED)?;
            if b.state.tb1_common_joint_ready(id).map_err(|_| REFUSED)?.is_some() {
                return Err(REFUSED);
            }
            // Propagate native capacity/context errors without reclassifying
            // a local construction failure as an invalid candidate.
            proposal::reserve(b, at, id, &c.draft, allocation)?;
            if b.entries[begin..] != c.entries[..*n] {
                return Err(REFUSED);
            }
            skip = *n;
        }
        for item in &c.entries[skip..] {
            let Entry::KernelRouteRow { table: TABLE, key, old: None, new: Some(value) } = item else { return Err(REFUSED) };
            if b.state.kernel_route.as_ref().ok_or(REFUSED)?.aux.contains_key(&(TABLE, key.clone())) {
                return Err(REFUSED);
            }
            b.write_kernel_row(TABLE, key.clone(), Some(value.clone()))?;
        }
        if b.entries[begin..] != c.entries[..] {
            return Err(REFUSED);
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn test_fold(
    params: &Params,
    state: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    extras: &PalwTransitionExtrasV1,
    checked: CheckedEnrollment,
    expected: &[Entry],
) {
    use crate::palw_state_v2::{
        apply_delta_v2,
        fast_cycle::tests::finish,
        qf1_terminal_court::{Qf1TerminalUpdate, fold_terminal_court},
        revert_delta_v2,
    };
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!() };
    let policy = &bundle.state;
    let parent = state.last_point().unwrap().block;
    let mut b = TransitionBuilder::new(state, policy, false, false, false, false, extras);
    checked.check_parent(state).unwrap();
    let update = || Qf1TerminalUpdate::T12Enrollment(checked.clone());
    let wrong = PalwBlockContextV2 { blue_score: point.blue_score + 1, ..*point };
    assert!(fold_terminal_court(&mut b, Some(parent), &wrong, update()).is_err());
    assert!(fold_terminal_court(&mut b, None, point, update()).is_err());
    assert!(b.entries.is_empty());
    let mut off = extras.clone();
    off.testnet_common_tb1 = false;
    let mut disabled = TransitionBuilder::new(state, policy, false, false, false, false, &off);
    assert!(fold_terminal_court(&mut disabled, Some(parent), point, update()).is_err());
    assert!(disabled.entries.is_empty());
    fold_terminal_court(&mut b, Some(parent), point, update()).unwrap();
    assert_eq!(b.entries, expected);
    assert!(checked.check_parent(&b.state).is_err());
    assert!(fold_terminal_court(&mut b, Some(parent), point, update()).is_err());
    assert_eq!(b.entries, expected);
    let (mut post, delta) = finish(b, *point, 18);
    // Use the deserialized route, including the rebuilt BMR1 indexes, as
    // the base of the undo, not the in-memory builder result.
    let bytes = borsh::to_vec(post.kernel_route.as_ref().unwrap()).unwrap();
    let restored = super::checkpoint::decode(&bytes, |route| Ok(route.clone())).unwrap();
    post.kernel_route = Some(restored);
    let undone = revert_delta_v2(&post, &delta, policy).unwrap();
    checked.check_parent(&undone).unwrap();
    let replay = apply_delta_v2(state, &delta, policy).unwrap();
    assert_eq!(post.state_root(), replay.state_root());
    let back = revert_delta_v2(&replay, &delta, policy).unwrap();
    checked.check_parent(&back).unwrap();
    assert_eq!(apply_delta_v2(&back, &delta, policy).unwrap().state_root(), post.state_root());
}

// Four local signing keys, independent of the pinned public identities.
// Exercise the post-recognition close using the native economic writers.
#[cfg(test)]
pub(in crate::palw_state_v2::t12_expired) fn test_funded(
    params: &Params,
    state: &PalwChainStateV2,
    at: &PalwBlockContextV2,
    extras: &PalwTransitionExtrasV1,
    incident: &Incident,
    draft: &Draft,
    packets: [&[u8]; 4],
    read: impl Fn(&TransactionOutpoint) -> Option<u64> + Copy,
) {
    use crate::mldsa87_primitives::p2pkh_mldsa87_spk;
    let mut active = extras.clone();
    active.testnet_common_tb1 = true;
    let id = draft.id().unwrap();
    let owners = draft.terms.seats.map(|s| state.bond(&s.bond).unwrap().pubkey.as_slice());
    let parent = *state.last_point().unwrap();
    let parts = || {
        let mut p = Parts::new(incident, draft, id, owners).unwrap();
        p.parent = Some(parent);
        p
    };
    let mut signed = parts();
    for (i, p) in packets.iter().enumerate() {
        signed.insert(i, p).unwrap();
    }
    let signer = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([91; 32]);
    let payer = kaspa_hashes::blake2b_512_address_payload(signer.verification_key.as_slice());
    let entry = UtxoEntry::new(6_081_608_351, p2pkh_mldsa87_spk(payer.as_byte_slice()), 21213, true);
    let h = Hash64::from_u64_word;
    let inputs =
        std::array::from_fn(|i| super::super::FeeInput { point: TransactionOutpoint::new(h(900 + i as u64), 0), payer, cap: 652062 });
    let plan = signed
        .preview_transport(
            params,
            || Some(parent),
            inputs,
            2863010,
            |_| Some(entry.clone()),
            |m| Some((10 * m + 10 * m / 4).max(250000)),
        )
        .unwrap();
    let mut selected = state.clone();
    for (i, packet) in packets.iter().enumerate() {
        let tx = fee_tx(i as u64, [PART.as_slice(), *packet].concat(), &plan, &entry);
        check_payment(params, &parent, &plan, i, &tx, entry.clone()).unwrap();
        let receipt = Receipt {
            block: h(1001 + i as u64),
            daa: 40001 + i as u64,
            blue: 150001 + i as u64,
            payment: Payment::from_tx(&tx).unwrap(),
        };
        let value = [borsh::to_vec(&receipt).unwrap().as_slice(), *packet].concat();
        selected.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(incident.id, i as u8)), value);
    }
    let tx = fee_tx(4, signed.close_frame().unwrap(), &plan, &entry);
    check_payment(params, &parent, &plan, 4, &tx, entry).unwrap();
    let set = Enrollment::restore(&selected, parts()).unwrap();
    let opening = set.opening(&tx).unwrap();
    let trial = proposal::prepare(params, &selected, at, &active, incident, draft.rules, draft, read).unwrap();
    let (review, b) = trial.apply(packets, Some(opening)).unwrap();
    let (result, checked) = close(set, params, &selected, at, &active, draft.rules, &tx, read, incident).unwrap();
    assert_eq!(result, EnrollmentReview::Close(review));
    // Changing a receipt in a same-height prefix is not a new opening.
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!() };
    let mut stale = TransitionBuilder::new(&selected, &bundle.state, false, false, false, false, &active);
    let first = (TABLE, key(incident.id, 0));
    let row = stale.state.kernel_route.as_mut().unwrap().aux.get_mut(&first).unwrap();
    row[HEADER + 10] ^= 1;
    assert!(checked.clone().fold(&mut stale, Some(parent.block), at).is_err());
    assert!(stale.entries.is_empty());
    assert!(stale.state.tb1_stage_reservation(id).unwrap().is_none());
    // A new competing financial reservation changes the native journal.
    // The outer transition drops the whole failed builder.
    let mut conflict = TransitionBuilder::new(&selected, &bundle.state, false, false, false, false, &active);
    crate::palw_state_v2::bmr1::common_tb1::bind(
        &mut conflict,
        at,
        h(445),
        &draft.terms.seats.map(|s| (s.operator, s.bond)),
        40020,
        40060,
        1,
    )
    .unwrap();
    assert!(checked.clone().fold(&mut conflict, Some(parent.block), at).is_err());
    assert!(conflict.state.tb1_cohort_authority(id).unwrap().is_none());
    assert!(selected.tb1_stage_reservation(id).unwrap().is_none());
    test_fold(params, &selected, at, &active, checked, &b.entries);
}
