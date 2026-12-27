use super::*;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn target() -> PalwPayoutV2 {
    PalwPayoutV2 { amount: 99, payload: h(7) }
}

fn queue(rank: usize) -> Queue {
    let key = h(100);
    let prior = (0..rank).map(|n| (h(n as u64), PalwPayoutV2 { amount: 10 + n as u64, payload: h(50 + n as u64) }));
    Queue::from_rows(key, target(), prior.chain([(key, target())]))
}

fn output(row: PalwPayoutV2) -> TransactionOutput {
    TransactionOutput::new(row.amount, p2pkh_mldsa87_spk(&row.payload.as_bytes()))
}

#[test]
fn last_eligible_row_pays_immediately_and_next_row_waits_for_a_linked_child() {
    assert_eq!(WIDTH, 8);
    let mut cursor = None;
    let (payment, batch) = first_payment(
        h(1),
        queue(WIDTH - 1),
        h(2),
        1,
        &mut cursor,
        |_| panic!(),
        |parent| {
            assert_eq!(parent, h(1));
            Ok(Some(h(2)))
        },
        |_| panic!("must stop before a pooled key can be reused"),
    )
    .unwrap()
    .unwrap();
    assert_eq!(payment, h(2));
    assert_eq!(batch.rank, Some(WIDTH - 1));
    assert_eq!(cursor, None);
    assert!(
        first_payment(h(1), queue(WIDTH), h(2), 1, &mut cursor, |_| panic!(), |_| Ok(Some(h(2))), |_| Ok(Some(queue(0))))
            .unwrap()
            .is_none()
    );
    assert_eq!(cursor, Some(h(2)));
    let mut links = Vec::new();
    let (payment, batch) = first_payment(
        h(1),
        queue(WIDTH),
        h(5),
        4,
        &mut None,
        |_| panic!(),
        |parent| {
            let child = h(links.len() as u64 + 2);
            links.push((parent, child));
            Ok(Some(child))
        },
        |child| {
            if child == h(2) {
                return Ok(Some(queue(WIDTH + 1)));
            }
            assert_eq!(child, h(3));
            Ok(Some(queue(0)))
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(links, vec![(h(1), h(2)), (h(2), h(3)), (h(3), h(4))]);
    assert_eq!(payment, h(4));
    assert_eq!(batch.output_index(&[output(target())]), Some(0));
}

#[test]
fn history_gap_reorg_or_changed_credit_cannot_match_a_later_payment() {
    for broken in [h(1), h(2)] {
        let result = first_payment(
            h(1),
            queue(WIDTH),
            h(3),
            2,
            &mut None,
            |_| panic!(),
            |parent| Ok((parent != broken).then_some(h(2))),
            |_| Ok(Some(queue(0))),
        );
        assert!(result.unwrap().is_none());
    }
    for replacement in [None, Some(PalwPayoutV2 { amount: 100, ..target() }), Some(PalwPayoutV2 { payload: h(8), ..target() })] {
        let mut cursor = None;
        assert!(
            first_payment(
                h(1),
                queue(WIDTH),
                h(4),
                3,
                &mut cursor,
                |_| panic!(),
                |_| Ok(Some(h(2))),
                |block| {
                    assert_eq!(block, h(2));
                    Ok(replacement.map(|row| Queue { row, ..queue(0) }))
                },
            )
            .unwrap()
            .is_none()
        );
        assert_eq!(cursor, None);
    }
    let failure = first_payment(
        h(1),
        queue(WIDTH),
        h(3),
        2,
        &mut None,
        |_| panic!(),
        |_| Ok(Some(h(2))),
        |_| Err(io::ErrorKind::WouldBlock.into()),
    );
    assert_eq!(failure.err().unwrap().kind(), io::ErrorKind::WouldBlock);
}

#[test]
fn a_long_queue_advances_in_pages_without_crossing_the_first_payment() {
    // New earlier rows can keep this key waiting beyond a full queue drain.
    let payable = MAX_EDGES as u64 + 5;
    let mut cursor = None;
    let mut next_parent = 1;
    let mut pages = 0;
    loop {
        pages += 1;
        let saved = cursor;
        let result = first_payment(
            h(1),
            queue(WIDTH),
            h(payable + 20),
            4,
            &mut cursor,
            |prior| {
                assert_eq!(saved, Some(prior));
                Ok(true)
            },
            |parent| {
                assert_eq!(parent, h(next_parent));
                next_parent += 1;
                Ok(Some(h(next_parent)))
            },
            |block| {
                assert_ne!(block, h(payable + 1), "the payment child may already reuse the key");
                Ok(Some(queue(if block == h(payable) { 0 } else { WIDTH })))
            },
        );
        match result {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                assert_ne!(cursor, saved);
                assert!(pages <= MAX_EDGES);
            }
            Ok(Some((block, batch))) => {
                assert_eq!(block, h(payable + 1));
                assert_eq!(cursor, Some(h(payable)));
                assert_eq!(batch.output_index(&[output(target())]), Some(0));
                break;
            }
            _ => panic!("lost delayed credit"),
        }
    }
}

#[test]
fn detached_checkpoint_restarts_at_the_allocation_and_never_uses_the_old_rank() {
    let mut cursor = Some(h(9));
    let (payment, _) = first_payment(
        h(1),
        queue(WIDTH),
        h(7),
        2,
        &mut cursor,
        |saved| {
            assert_eq!(saved, h(9));
            Ok(false)
        },
        |parent| Ok(Some(if parent == h(1) { h(6) } else { h(7) })),
        |block| {
            assert_eq!(block, h(6));
            Ok(Some(queue(0)))
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(cursor, Some(h(6)));
    assert_eq!(payment, h(7));
    let changed = first_payment(
        h(1),
        queue(WIDTH),
        h(8),
        2,
        &mut cursor,
        |_| Ok(true),
        |_| panic!(),
        |_| Ok(Some(Queue { row: PalwPayoutV2 { amount: 98, ..target() }, ..queue(0) })),
    );
    assert_eq!(changed.err().unwrap().kind(), io::ErrorKind::InvalidData);
}

#[test]
fn an_unread_tail_cannot_rule_out_an_already_drained_credit() {
    let mut cursor = None;
    let pending = first_payment(h(1), queue(WIDTH), h(3), 1, &mut cursor, |_| panic!(), |_| Ok(Some(h(2))), |_| Ok(Some(queue(0))));
    assert_eq!(pending.err().unwrap().kind(), io::ErrorKind::WouldBlock);
    assert_eq!(cursor, Some(h(2)));
    let missing = first_payment(
        h(1),
        queue(WIDTH),
        h(3),
        1,
        &mut cursor,
        |_| Ok(true),
        |_| Err(io::ErrorKind::WouldBlock.into()),
        |_| Ok(Some(queue(0))),
    );
    assert_eq!(missing.err().unwrap().kind(), io::ErrorKind::WouldBlock);
    assert_eq!(cursor, Some(h(2)));
    assert!(first_payment(h(1), queue(0), h(1), 1, &mut None, |_| panic!(), |_| panic!(), |_| panic!()).unwrap().is_none());
}

#[test]
fn an_invalid_child_cannot_advance_the_checkpoint() {
    for child in [h(1), h(2), Hash64::default()] {
        let mut cursor = Some(h(2));
        let result =
            first_payment(h(1), queue(WIDTH), h(3), 1, &mut cursor, |_| Ok(true), |_| Ok(Some(child)), |_| Ok(Some(queue(0))));
        assert_eq!(result.err().unwrap().kind(), io::ErrorKind::InvalidData);
        assert_eq!(cursor, Some(h(2)));
    }
}

#[test]
fn exact_ordered_prefix_and_unique_output_are_both_required() {
    let batch = queue(WIDTH - 1);
    let extra = PalwPayoutV2 { amount: 8, payload: h(8) };
    let mut outputs = vec![output(extra)];
    outputs.extend(batch.prefix.iter().copied().map(output));
    outputs.push(output(extra));
    assert_eq!(batch.output_index(&outputs), Some(WIDTH));
    assert_eq!(queue(WIDTH).output_index(&outputs), None);
    outputs.swap(1, 2);
    assert_eq!(batch.output_index(&outputs), None);
    outputs.swap(1, 2);
    outputs.swap(WIDTH - 1, WIDTH);
    assert_eq!(batch.output_index(&outputs), None);
    outputs.swap(WIDTH - 1, WIDTH);
    outputs.push(output(target()));
    assert_eq!(batch.output_index(&outputs), None);
    outputs.pop();
    assert_eq!(batch.output_index(&outputs[2..]), None);
    outputs[1].value += 1;
    assert_eq!(batch.output_index(&outputs), None);
}

#[test]
fn native_lookup_rechecks_generation_and_pruning_scope_even_on_a_history_miss() {
    use crate::{
        config::params::MAINNET_PARAMS, errors::pruning::PruningImportResult, palw_gc2::profile::fixture_minimal_profile,
        pruning::PruningImportSessionStateV1,
    };
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Reader {
        book: ServiceDrainProgressV1,
        called: AtomicBool,
        change_generation: bool,
        change_point: bool,
    }
    impl ConsensusApi for Reader {
        fn get_sink(&self) -> Hash64 {
            h(3)
        }
        fn is_consensus_in_transitional_ibd_state(&self) -> bool {
            false
        }
        fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
            Ok((Default::default(), true))
        }
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(if self.change_generation && self.called.load(Ordering::SeqCst) { 2 } else { 1 })
        }
        fn palw_service_drain_progress_v1(&self) -> io::Result<(&ServiceDrainProgressV1, Hash64)> {
            let moved = self.change_point && self.called.load(Ordering::SeqCst);
            Ok((&self.book, if moved { h(21) } else { h(20) }))
        }
        fn palw_service_payment_child_v1(&self, parent: Hash64, tip: Hash64) -> io::Result<Option<Hash64>> {
            assert_eq!((parent, tip), (h(1), h(3)));
            assert!(!self.called.swap(true, Ordering::SeqCst));
            if self.change_point {
                return Err(bad("old pruning snapshot"));
            }
            Ok(Some(h(2)))
        }
    }

    for (change_generation, change_point) in [(false, false), (true, false), (false, true)] {
        let reader = Reader { book: Default::default(), called: AtomicBool::new(false), change_generation, change_point };
        let epoch = stable(&reader, h(3)).unwrap();
        let pending = queue(if change_point { WIDTH } else { 0 });
        let result = locate(&reader, &MAINNET_PARAMS, h(3), epoch, h(1), pending, fixture_minimal_profile(h(20)));
        assert!(reader.called.load(Ordering::SeqCst));
        if change_generation || change_point {
            assert_eq!(result.err().unwrap().kind(), io::ErrorKind::WouldBlock);
        } else {
            assert_eq!(result.unwrap().unwrap().0, h(2));
        }
    }
}

#[test]
fn rotating_more_recipients_than_checkpoints_reaches_each_first_payment() -> io::Result<()> {
    // The first two one-edge pages end before the paying child. Revisit
    // even the completed walks, as an independent observer would.
    let book = ServiceDrainProgressV1::default();
    let mut paid = vec![false; PALW_V2_MAX_PENDING_PAYOUTS];
    let allocation = h(1);
    let tip = h(5);
    for _ in 0..24 {
        for (n, seen) in paid.iter_mut().enumerate() {
            let recipient = h(1_000 + n as u64);
            let key = progress::Key {
                genesis: h(10), profile: h(11), allocation, recipient, amount: target().amount, epoch: 1, pruning_point: h(12),
            };
            let pending = |block| {
                let mut q = queue(if block == h(3) { 0 } else { WIDTH });
                q.row.payload = recipient;
                if let Some(rank) = q.rank {
                    q.prefix[rank] = q.row;
                }
                q
            };
            let saved = book.load(key)?;
            let mut cursor = saved;
            let mut reads = 0;
            let result = first_payment(
                allocation, pending(allocation), tip, 1, &mut cursor,
                |block| Ok(block == h(2) || block == h(3)),
                |parent| {
                    reads += 1;
                    Ok(Some(if parent == allocation { h(2) } else if parent == h(2) { h(3) } else {
                        assert_eq!(parent, h(3));
                        h(4)
                    }))
                },
                |block| {
                    assert_ne!(block, h(4), "never cross the paying edge");
                    Ok(Some(pending(block)))
                },
            );
            assert_eq!(reads, 1);
            match result {
                Ok(Some((payment, batch))) => {
                    assert_eq!(payment, h(4));
                    assert_eq!(batch.row.payload, recipient);
                    assert_eq!(batch.rank, Some(0));
                    assert_eq!(cursor, saved);
                    book.replace(key, saved, cursor, false)?;
                    *seen = true;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    assert_ne!(cursor, saved);
                    book.replace(key, saved, cursor, true)?;
                }
                _ => panic!("lost a selected payout"),
            }
        }
        if paid.iter().all(|seen| *seen) { return Ok(()) }
    }
    panic!("round-robin polling never reached some first payments");
}

#[test]
fn payout_continuation_requires_a_saved_advance_and_a_real_page_boundary() {
    use crate::errors::consensus::{ConsensusError, HistoryReadV1};
    for (saved, full) in [(true, true), (false, true), (true, false)] {
        let mut cursor = None;
        let failure = first_payment(h(1), queue(WIDTH), h(4), 1, &mut cursor, |_| panic!(),
            |_| Ok(Some(h(2))), |_| if full { Ok(Some(queue(WIDTH))) } else { Err(io::ErrorKind::WouldBlock.into()) });
        let err = saved_page(failure.err().unwrap(), saved);
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(cursor, full.then_some(h(2)));
        assert_eq!(matches!(err.get_ref().and_then(|e| e.downcast_ref::<ConsensusError>()),
            Some(ConsensusError::History(HistoryReadV1::Continue, _))), saved && full);
    }
}
