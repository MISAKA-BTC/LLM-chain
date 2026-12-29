//! Retained external carriers are reopened against their accepting block,
//! not the block that happened to transport them. No archive is required
//! below the authenticated pruning checkpoint.
use super::*;
use crate::{
    pipeline::virtual_processor::processor::gc2_history_checked_v1::{CarrierFloorV1, check_history_header_v1},
};
use kaspa_consensus_core::{
    market_external_v1 as v1, market_external_v2::Payment,
    palw_native_resource_v1::NativeDemandLeaseV1,
};

#[derive(Default)]
pub(super) struct Events {
    floor: Option<CarrierFloorV1>,
    points: Vec<(u64, BlockHash, Option<NativeDemandLeaseV1>)>,
}

impl Events {
    // Rows strictly above the replay floor have mandatory body, UTXO
    // and acceptance archives. Equal DAA is not evidence of the same block.
    fn remember(&mut self, vp: &VirtualStateProcessor, hash: BlockHash, daa: Option<u64>, earliest: u64) -> io::Result<bool> {
        if vp.is_consensus_exiting.load(Ordering::Acquire) { return Err(ErrorKind::Interrupted.into()); }
        if self.floor.is_none() { self.floor = Some(vp.carrier_floor_v1()?); }
        let (floor, floor_daa, floor_blue) = self.floor.as_ref().expect("carrier floor installed").point;
        let Some(h) = vp.headers_store.get_header(hash).optional().map_err(reader_store_io_error)? else {
            if floor != vp.genesis.hash && earliest <= floor_daa { return Ok(false); }
            return Err(pending("retained market acceptance header missing"));
        };
        check_history_header_v1(&h, hash)?;
        required(daa.is_none_or(|d| d == h.daa_score) && h.daa_score >= earliest, "external acceptance clock changed")?;
        if hash == floor || h.blue_score < floor_blue { return Ok(false); }
        required(h.blue_score > floor_blue, "external settlement conflicts with the pruning point")?;
        let lease = reserve_native_requests_v1(4 * size_of::<(u64, BlockHash, Option<NativeDemandLeaseV1>)>() as u64).map_err(pending)?;
        self.points.try_reserve(1).map_err(pending)?;
        self.points.push((h.blue_score, hash, lease));
        Ok(true)
    }

    pub(super) fn finish(mut self, vp: &VirtualStateProcessor, mut tip: BlockHash) -> io::Result<()> {
        let Some(mut floor) = self.floor else { return Ok(()) };
        // A single reverse walk, even when many orders share a payment block.
        self.points.sort_unstable_by_key(|p| p.0);
        while let Some((blue, expected, _)) = self.points.last() {
            if vp.is_consensus_exiting.load(Ordering::Acquire) { return Err(ErrorKind::Interrupted.into()); }
            let header = vp.headers_store.get_header(tip).map_err(reader_store_io_error)?;
            check_history_header_v1(&header, tip)?;
            if header.blue_score <= *blue {
                required(header.blue_score == *blue && tip == *expected, "external payment is not on the selected branch")?;
                self.points.pop();
                continue;
            }
            tip = floor.parent(vp, tip)?;
            let prior = vp.headers_store.get_header(tip).map_err(reader_store_io_error)?;
            required(prior.blue_score < header.blue_score, "non-descending external payment history")?;
        }
        floor.check(vp)
    }

    pub(super) fn lock(&mut self, vp: &VirtualStateProcessor, cash: &Cash<'_>, p: v1::LockPolicy, row: &v1::LockRow) -> io::Result<()> {
        if !self.remember(vp, row.block, Some(row.daa), row.daa)? { return Ok(()); }
        carrier(vp, cash, row.block, row.daa, row.intent_tx, |tx| {
            required(tx.tx.inputs[0].previous_outpoint.transaction_id == row.source_tx && p.open(tx)? == row.request,
                "external lock V1 differs from signed funding")
        })
    }

    pub(super) fn payout(&mut self, vp: &VirtualStateProcessor, cash: &Cash<'_>, p: PayoutPolicy, row: &LockRow) -> io::Result<()> {
        if self.remember(vp, row.block, Some(row.daa), row.daa)? {
            carrier(vp, cash, row.block, row.daa, row.intent_tx, |tx| {
                required(tx.tx.inputs[0].previous_outpoint == Point::new(row.source_tx, row.source_index)
                    && tx.tx.inputs[1].previous_outpoint == Point::new(row.fee_tx, row.fee_index)
                    && tx.calculated_fee == row.fee && p.open(tx)? == row.request, "external lock differs from signed funding")
            })?;
        }
        let Some(pay) = row.paid else { return Ok(()) };
        let first = row.daa.checked_add(1).ok_or_else(|| invalid("external protection clock overflow"))?;
        required(pay.daa >= first && pay.prefix.block != row.block && pay.prefix.block != pay.block, "external payout predates protection")?;
        let retained = self.remember(vp, pay.block, Some(pay.daa), pay.daa)?;
        let prefix = self.remember(vp, pay.prefix.block, None, first)?;
        let opening = vp.headers_store.get_header(pay.prefix.block).optional().map_err(reader_store_io_error)?;
        if let Some(h) = &opening {
            let accepted = vp.headers_store.get_header(pay.block).optional().map_err(reader_store_io_error)?;
            required(accepted.is_none_or(|accepted| h.blue_score < accepted.blue_score)
                && protected_clock(row.daa, h.daa_score, pay.daa)
                && vp.native_redemption_params_v33.market_external_payout_policy(h.daa_score) == Some(p),
                "external payment did not open the signed protected prefix")?;
        }
        if prefix || self.floor.as_ref().is_some_and(|f| f.point.0 == pay.prefix.block) {
            required(vp.gc2_palw_inner_root_checked_v1(pay.prefix.block)? == pay.prefix.root,
                "external payment changed the signed protected state root")?;
        }
        if retained {
            carrier(vp, cash, pay.block, pay.daa, pay.tx, |tx| {
                verify_payment(tx, p, row, pay)?;
                if let Some(h) = &opening {
                    required(tx.entries.iter().all(|e| e.block_daa_score < h.daa_score), "payout spent unprotected fee or escrow")?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }
}

fn protected_clock(lock: u64, opening: u64, payment: u64) -> bool {
    lock < opening && opening <= payment
}

fn verify_payment(tx: &ValidatedTransaction<'_>, p: PayoutPolicy, row: &LockRow, pay: Payment) -> io::Result<()> {
    let signed = p.open_payout(tx, &LockRow { paid: None, ..*row })?;
    required(tx.tx.inputs[1].previous_outpoint == Point::new(pay.fee_tx, pay.fee_index)
        && tx.calculated_fee == pay.fee && signed.prefix == pay.prefix, "external payment differs from the signed receipt")
}

// Both inputs had to precede a protected ancestor at acceptance.
// Neither may originate in the accepting prefix, be recreated there,
// or stand in for the other input after a fork.
struct Debits {
    points: [Point; 2],
    coins: [Option<UtxoEntry>; 2],
    accepting_daa: u64,
}
impl Debits {
    fn new(points: [Point; 2], accepting_daa: u64) -> io::Result<Self> {
        required(points[0] != points[1], "external fee and principal share an input")?;
        Ok(Self { points, coins: [None, None], accepting_daa })
    }
    fn observe(&mut self, index: usize, removed: bool, coin: UtxoEntry) -> io::Result<()> {
        let slot = self.coins.get_mut(index).ok_or_else(|| invalid("unknown external debit"))?;
        required(removed && slot.is_none() && coin.block_daa_score < self.accepting_daa,
            "external debit duplicated, recreated or outside its original clock")?;
        *slot = Some(coin);
        Ok(())
    }
    fn take(&mut self, point: Point) -> io::Result<UtxoEntry> {
        self.points.iter().position(|p| *p == point).and_then(|i| self.coins[i].take())
            .ok_or_else(|| invalid("external carrier lacks its original UTXO debit"))
    }
}

fn matching_origin(
    accepted: &kaspa_consensus_core::acceptance_data::AcceptanceData,
    id: BlockHash, source: BlockHash, index: u32,
) -> io::Result<()> {
    let mut matches = accepted.iter().flat_map(|group| {
        group.accepted_transactions.iter().map(move |entry| (entry.transaction_id, group.block_hash, entry.index_within_block))
    }).filter(|row| row.0 == id);
    required(index != 0 && matches.next() == Some((id,source,index)) && matches.next().is_none(),
        "external transaction differs from authenticated acceptance")
}

fn carrier(
    vp: &VirtualStateProcessor, cash: &Cash<'_>, at: BlockHash, daa: u64, id: BlockHash,
    check: impl FnOnce(&ValidatedTransaction<'_>) -> io::Result<()>,
) -> io::Result<()> {
    let rules = vp.native_redemption_params_v33.palw_tx_profile_at(daa).ok_or_else(|| invalid("external policy inactive"))?;
    let maximum = rules.market.max_io_bytes;
    let (source, index) = vp.acceptance_data_store.with_accepted_archive_v2(at, maximum, |view| {
        let mut origin = None;
        let mut duplicate = false;
        view.visit_origins_v2(|_, (hash, entry)| {
            if entry.transaction_id == id {
                duplicate = origin.replace((hash, entry.index_within_block)).is_some();
            }
            duplicate
        }).map_err(reader_store_io_error)?;
        required(!duplicate, "duplicate external carrier acceptance")?;
        origin.ok_or_else(|| invalid("external carrier missing from its acceptance"))
    }).map_err(reader_store_io_error)??;
    let block = vp.restored_body_v1(source)?;
    let tx = block.transactions.get(index as usize).ok_or_else(|| invalid("external carrier index out of range"))?;
    required(tx.id() == id, "external carrier differs from the accepted transaction id")?;
    let owner_len = p2pkh_mldsa87_spk(&[0; 64]).script().len();
    let _lease = reserve_native_requests_v1(2 * (size_of::<UtxoEntry>() + owner_len * 2) as u64).map_err(pending)?;
    let [principal, fee] = tx.inputs.as_slice() else { return Err(invalid("external input count changed")) };
    let debits = Debits::new([principal.previous_outpoint, fee.previous_outpoint], daa)?;
    let link = vp.with_accepted_link_inner_v1(at, |link, accepted| {
        matching_origin(accepted, id, source, index)?;
        Ok(link)
    })?;
    let signed = vp.reopen_debits_v3(link, daa, Some(maximum), debits,
        |d, removed, point, entry| {
            use kaspa_database::prelude::StoreError;
            let Some(i) = d.points.iter().position(|p| *p == point) else { return Ok(()) };
            if entry.script_public_key.script().len() != owner_len {
                return Err(StoreError::DataInconsistency("external funding is not a native owner script".into()));
            }
            d.observe(i, removed, entry).map_err(|e| StoreError::DataInconsistency(e.to_string()))
        },
        |mut d| populate(tx, |point| d.take(point)),
    )?;
    check(&signed).map_err(|e| match e.kind() {
        ErrorKind::InvalidInput | ErrorKind::PermissionDenied => invalid("external carrier signature or ownership changed"),
        _ => e,
    })?;
    for input in &tx.inputs {
        cash.retired(input.previous_outpoint)?;
    }
    if let Some(change) = tx.outputs.get(1) {
        cash.retained(id, 1, daa, &change.script_public_key, Some(change.value))?;
    } else {
        cash.retired(Point::new(id, 1))?;
    }
    Ok(())
}

#[test]
fn external_restore_protection_must_postdate_lock_but_may_share_payment_daa() {
    assert!(!protected_clock(10, 10, 11));
    assert!(protected_clock(10, 11, 11));
    assert!(protected_clock(10, 11, 12));
    assert!(!protected_clock(10, 12, 11));
}

#[test]
fn restored_external_debits_require_two_distinct_older_inputs_and_no_recreation() {
    let h = BlockHash::from_u64_word;
    let a = Point::new(h(1), 0);
    let b = Point::new(h(1), 1);
    let coin = |daa, n| UtxoEntry::new(n, p2pkh_mldsa87_spk(&h(7).as_bytes()), daa, false);
    assert!(Debits::new([a, a], 13).is_err());
    let mut d = Debits::new([a, b], 13).unwrap();
    assert!(d.observe(0, false, coin(11, 50)).is_err());
    assert!(d.observe(0, true, coin(13, 50)).is_err());
    assert!(d.observe(1, true, coin(14, 7)).is_err());
    d.observe(1, true, coin(12, 7)).unwrap();
    assert!(d.take(a).is_err());
    d.observe(0, true, coin(11, 50)).unwrap();
    assert!(d.observe(0, true, coin(11, 50)).is_err());
    assert!(d.observe(1, false, coin(12, 7)).is_err());
    assert_eq!(d.take(a).unwrap(), coin(11, 50));
    assert_eq!(d.take(b).unwrap(), coin(12, 7));
    assert!(d.take(b).is_err());
}

#[test]
fn external_replay_binds_the_ordinal_to_one_accepted_contributor() {
    use kaspa_consensus_core::acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData};
    let h = BlockHash::from_u64_word;
    let group = |i| MergesetBlockAcceptanceData {
        block_hash: h(i),
        accepted_transactions: vec![AcceptedTxEntry { transaction_id: h(9), index_within_block: 4 }],
    };
    let mut entries = vec![group(1)];
    matching_origin(&entries, h(9), h(1), 4).unwrap();
    assert!(matching_origin(&entries, h(9), h(2), 4).is_err());
    assert!(matching_origin(&entries, h(9), h(1), 5).is_err());
    entries.push(group(2));
    assert!(matching_origin(&entries, h(9), h(1), 4).is_err());
}
