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

fn path(ids: &[u64]) -> ChainPath {
    ChainPath { added: ids.iter().copied().map(h).collect(), removed: Vec::new() }
}

fn output(row: PalwPayoutV2) -> TransactionOutput {
    TransactionOutput::new(row.amount, p2pkh_mldsa87_spk(&row.payload.as_bytes()))
}

#[test]
fn last_eligible_row_pays_immediately_and_next_row_waits_for_a_linked_child() {
    assert_eq!(WIDTH, 8);
    let (payment, batch) = first_payment(
        h(1),
        queue(WIDTH - 1),
        path(&[2]),
        h(2),
        1,
        |parent, child| Ok((parent, child) == (h(1), h(2))),
        |_| panic!("must stop before a pooled key can be reused"),
    )
    .unwrap()
    .unwrap();
    assert_eq!(payment, h(2));
    assert_eq!(batch.rank, Some(WIDTH - 1));
    assert!(first_payment(h(1), queue(WIDTH), path(&[2]), h(2), 1, |_, _| Ok(true), |_| Ok(Some(queue(0)))).unwrap().is_none());
    let mut links = Vec::new();
    let (payment, batch) = first_payment(
        h(1),
        queue(WIDTH),
        path(&[2, 3, 4, 5]),
        h(5),
        4,
        |parent, child| {
            links.push((parent, child));
            Ok(true)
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
    let mut reorg = path(&[2, 3]);
    reorg.removed.push(h(8));
    for (route, limit) in [(reorg, 2), (path(&[2, 3]), 1), (path(&[1]), 1)] {
        assert!(first_payment(h(1), queue(WIDTH), route, h(3), limit, |_, _| panic!(), |_| panic!()).unwrap().is_none());
    }
    for broken in [h(2), h(3)] {
        assert!(
            first_payment(h(1), queue(WIDTH), path(&[2, 3]), h(3), 2, |_, child| Ok(child != broken), |_| Ok(Some(queue(0))),)
                .unwrap()
                .is_none()
        );
    }
    for replacement in [None, Some(PalwPayoutV2 { amount: 100, ..target() }), Some(PalwPayoutV2 { payload: h(8), ..target() })] {
        assert!(
            first_payment(
                h(1),
                queue(WIDTH),
                path(&[2, 3, 4]),
                h(4),
                3,
                |_, _| Ok(true),
                |block| {
                    assert_eq!(block, h(2));
                    Ok(replacement.map(|row| Queue { row, ..queue(0) }))
                },
            )
            .unwrap()
            .is_none()
        );
    }
    let failure = first_payment(h(1), queue(WIDTH), path(&[2, 3]), h(3), 2, |_, _| Ok(true), |_| Err(io::ErrorKind::WouldBlock.into()));
    assert_eq!(failure.err().unwrap().kind(), io::ErrorKind::WouldBlock);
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
fn an_unread_tail_cannot_rule_out_an_already_drained_credit() {
    for route in [path(&[]), path(&[2])] {
        let missing = first_payment(h(1), queue(WIDTH), route, h(3), 1, |_, _| Ok(true), |_| panic!());
        assert_eq!(missing.err().unwrap().kind(), io::ErrorKind::WouldBlock);
    }
    assert!(first_payment(h(1), queue(0), path(&[]), h(1), 1, |_, _| panic!(), |_| panic!()).unwrap().is_none());
}
