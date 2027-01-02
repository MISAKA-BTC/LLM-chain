//! Only the fields used by the projection are populated. Nothing is signed.
use super::*;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn stub(n: u64) -> JobOfferV1 {
    let mut bytes = std::io::Cursor::new(vec![0u8; 65536]);
    let mut job = offer::StaticJobV1::deserialize_reader(&mut bytes).unwrap();
    job.nonce[0] = n as u8;
    job.quote.valid_from = 10;
    job.quote.deadline = 20;
    job.deadline_exclusive_daa = 20;
    job.class_id = h(n);
    JobOfferV1 {
        version: 1,
        network: h(4),
        profile: h(5),
        lease: h(6),
        source_anchor: h(7),
        cycle_sequence: n,
        job,
        original_fee: offer::OriginalFeeV1::deserialize_reader(&mut bytes).unwrap(),
        review: None,
    }
}

fn selected(offer: &JobOfferV1) -> AcceptedJobOfferV1 {
    AcceptedJobOfferV1 {
        offer: offer.clone(),
        accepted: PalwBlockContextV2 { block: h(100), blue_score: 4, daa_score: 5, subsidy: 0 },
        accepted_clock_ms: 0,
        reward_reservation: offer.reward_reservation(),
        reserved_reward_sompi: offer.job.quote.limits.max_reward,
        fee_source_amount: offer.original_fee.maximum_fee,
        fee_payer: fee_payer(&offer.original_fee.payer_key),
        phase: JobPhaseV1::Queued,
        original_fee_paid: None,
        original_fee_released: false,
    }
}

#[test]
fn six_models_reproject_after_restore_and_same_parent_return() {
    let candidate = stub(6);
    let mut pending = (1..=6).map(stub).collect::<Vec<_>>();
    pending.push(stub(2));
    pending.push(stub(6));
    let all = || unselected(&candidate, &pending, |_| Ok(None)).unwrap().into_iter().map(|b| b.job.class_id).collect::<Vec<_>>();
    let a = all();
    assert_eq!(a, (1..=6).map(h).collect::<Vec<_>>());
    let b = unselected(&candidate, &pending, |id| Ok((id == pending[1].id()).then(|| selected(&pending[1])))).unwrap();
    assert_eq!(b.iter().map(|b| b.job.class_id).collect::<Vec<_>>(), [h(1), h(3), h(4), h(5), h(6)]);
    assert_eq!(all(), a);
    let err = unselected(&candidate, &pending, |id| Ok((id == candidate.id()).then(|| selected(&candidate)))).unwrap_err();
    assert_eq!(
        err.get_ref().unwrap().downcast_ref::<JobResourceHoldV1>(),
        Some(&JobResourceHoldV1::Selected { offer: candidate.id() })
    );
    assert_eq!(unselected(&candidate, &pending, |_| Ok(Some(selected(&candidate)))).unwrap_err().kind(), io::ErrorKind::InvalidData);
    let mut broken = candidate.clone();
    broken.version = 2;
    assert_eq!(unselected(&candidate, &[broken], |_| Ok(None)).unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert_eq!(
        unselected(&candidate, &pending, |_| Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[test]
fn pending_deadlines_and_unavailable_quotes_are_different_from_corrupt_state() {
    use crate::palw_model_market_v1::moe2::settlement::Moe2SettlementError::*;
    let mut body = stub(1);
    assert!(!open_window(&body, 9));
    assert!(open_window(&body, 10));
    assert!(open_window(&body, 19));
    assert!(!open_window(&body, 20));
    body.job.deadline_exclusive_daa = 22;
    assert!(open_window(&body, 20));
    assert!(!open_window(&body, 21));
    assert!(stale_quote(&ModelBurnPaused));
    assert!(!stale_quote(&UnknownClaimContext));
    assert!(!stale_quote(&ReservationMismatch));
    assert!(!stale_quote(&UndoMismatch));
}

#[test]
fn pending_round_uses_the_original_occupancy_and_independent_cut() {
    let mut old = Round::default();
    assert!(!old.insert(h(1), true, 1, 3));
    assert!(old.insert(h(1), false, 1, 3));
    assert!(!old.insert(h(1), false, 1, 3));
    assert!(!old.insert(h(2), true, 1, 3));
    assert!(old.insert(h(2), false, 1, 3));
    assert!(!old.insert(h(3), false, 1, 3));
    let mut fresh = Round::default();
    assert!(fresh.insert(h(3), true, 0, 3));
    assert!(!fresh.insert(h(1), false, 0, 3));
}

#[test]
fn carrier_and_cumulative_retention_do_not_borrow_other_axes() {
    let demand = carrier_demand(&crate::config::params::TESTNET_PARAMS, &stub(1)).unwrap();
    assert_eq!(demand.0[5], 0);
    assert_eq!(demand.subtract(demand), Some(stage_capacity::Resources([0; 6])));
    for index in 0..5 {
        let mut short = stage_capacity::Resources([u64::MAX; 6]);
        short.0[index] = demand.0[index].checked_sub(1).unwrap();
        assert_eq!(short.subtract(demand), None);
    }
    let mut stock = LeaseStock::default();
    stock.add(100, 30).unwrap();
    stock.add(80, 20).unwrap();
    assert!(stock.add(1, u64::MAX).is_err());
    assert_eq!((stock.bytes, stock.review, stock.jobs), (180, 50, 2));
}

#[test]
fn pending_control_cannot_lend_turns_to_another_job() {
    let mut batch=Batch::default();
    batch.reserve_control(h(1), &[572,580,844]).unwrap();
    assert!(batch.reserve_control(h(2), &[588,844]).is_err());
    assert!(batch.reserve_control(h(2), &[588,588]).is_err());
    batch.reserve_control(h(2), &[588,852]).unwrap();
    Batch::default().reserve_control(h(3), &[572,580,844]).unwrap();
}
