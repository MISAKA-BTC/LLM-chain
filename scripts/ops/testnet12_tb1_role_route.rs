//! Fast, unsigned ROLE routing test. Use rustc --test. No trial data or active peers.
//! A turn measures recipient order only, never seconds or a verified quorum.
#[path = "../../kaspad/src/palw_tb1_holder/successor_exchange/role_route.rs"]
mod role_route;

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::time::Duration;

fn check_first_turn(epoch: u64, stage: usize, absent: Option<usize>, lose_first: bool) {
    let payer = role_route::collector(epoch, stage).unwrap();
    assert_ne!(Some(payer), absent);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let mut seen = BTreeSet::from([payer]);
    let mut lost = false;
    for sender in 0..4 {
        if sender == payer || Some(sender) == absent {
            continue;
        }
        let mut order = (8..12).map(|i| role_route::peer(i, epoch, stage)).filter(|&seat| seat != sender);
        assert_eq!(order.next(), Some(payer));
        if lose_first && !lost {
            lost = true;
            continue;
        }

        // Deliberately distinct from a protocol packet. Bound the receiver to this client.
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(1)).unwrap();
        stream.set_write_timeout(Some(Duration::from_secs(1))).unwrap();
        stream.write_all(&[stage as u8, sender as u8, payer as u8]).unwrap();
        let (mut input, source) = listener.accept().unwrap();
        assert_eq!(source, stream.local_addr().unwrap());
        input.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let mut row = [0; 3];
        input.read_exact(&mut row).unwrap();
        assert_eq!(row, [stage as u8, sender as u8, payer as u8]);
        assert!(seen.insert(row[1] as usize));
    }
    assert_eq!(seen.len(), 4 - usize::from(absent.is_some()) - usize::from(lost));
    assert_eq!(seen.len() >= 3, !(absent.is_some() && lost));
}

#[test]
fn collector_reached_in_first_role_turn_with_one_non_collector_missing() {
    for epoch in [1, 2, 3, 4, 5, 6, 7, 1_000_000, u64::MAX] {
        for stage in [1, 2] {
            check_first_turn(epoch, stage, None, false);
            for seat in 0..4 {
                if Some(seat) != role_route::collector(epoch, stage) {
                    check_first_turn(epoch, stage, Some(seat), false);
                }
            }
        }
    }
}

#[test]
fn loss_and_unavailable_collector_are_not_an_implicit_reassignment() {
    for stage in [1, 2] {
        check_first_turn(2, stage, None, true);
        check_first_turn(2, stage, Some(0), true);
        let payer = role_route::collector(2, stage).unwrap();
        for sender in (0..4).filter(|&s| s != payer) {
            let order: Vec<_> = (8..12).map(|i| role_route::peer(i, 2, stage)).filter(|&s| s != sender).collect();
            assert_eq!(order[0], payer);
            assert_eq!(order[1..].iter().copied().collect::<BTreeSet<_>>().len(), 2);
            assert!(!order[1..].contains(&payer));
            assert_eq!(role_route::collector(2, stage), Some(payer));
        }
    }
}
