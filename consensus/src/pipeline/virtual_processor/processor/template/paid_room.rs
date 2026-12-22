//! Local fallback after a *complete* funded packet fails its physical check.
//! No mempool deletion, no change to consensus or to the shared reservation.
//! The caller must validate the projected body under the same virtual read guard.
use kaspa_consensus_core::{
    config::params::Params,
    mass::{MassCalculator, transaction_estimated_serialized_size},
    palw_gc2::shared_court_schedule,
    subnets::{SUBNETWORK_ID_NATIVE, SUBNETWORK_ID_PALW_LIFECYCLE},
    tx::{PopulatedTransaction, Transaction, TransactionId, TransactionOutpoint, UtxoEntry},
};
use std::collections::HashSet;

pub(super) fn projected(
    params: &Params,
    daa: u64,
    body: &[Transaction],
    is_member: impl Fn(&Transaction) -> bool,
    mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> Option<(Vec<Transaction>, HashSet<TransactionId>)> {
    if !shared_court_schedule::selected(params, daa) {
        return None;
    }
    let allowance = shared_court_schedule::supply_for_params_at(params, daa).ordinary;
    let calc = MassCalculator::new(
        params.mass_per_tx_byte,
        params.mass_per_script_pub_key_byte,
        params.mass_per_sig_op,
        params.storage_mass_parameter,
    );
    plan(body, is_member, allowance, |tx| {
        let entries = tx.inputs.iter().map(|i| lookup(&i.previous_outpoint)).collect::<Option<Vec<_>>>()?;
        let base = calc.calc_non_contextual_masses(tx);
        let contextual = calc.calc_contextual_masses(&PopulatedTransaction::new(tx, entries))?;
        let bytes = transaction_estimated_serialized_size(tx);
        let verify = tx.inputs.iter().try_fold(bytes, |n, i| n.checked_add(u64::from(i.sig_op_count)))?;
        Some([0, bytes, base.compute_mass, base.transient_mass, contextual.storage_mass, verify])
    })
}

fn plan(
    body: &[Transaction],
    is_member: impl Fn(&Transaction) -> bool,
    mut remaining: [u64; 6],
    mut cost: impl FnMut(&Transaction) -> Option<[u64; 6]>,
) -> Option<(Vec<Transaction>, HashSet<TransactionId>)> {
    // Examine even rows we might defer. A conflicting spend, a child in
    // either order, an unrelated duty or an unknown input forbids trimming.
    let ids: HashSet<_> = body.iter().map(Transaction::id).collect();
    if ids.len() != body.len() || remaining[1..].contains(&0) {
        return None;
    }
    let mut spent = HashSet::new();
    let mut packet = false;
    let mut deferred = HashSet::new();
    for tx in body {
        if tx.inputs.is_empty()
            || tx.inputs.iter().any(|i| ids.contains(&i.previous_outpoint.transaction_id) || !spent.insert(i.previous_outpoint))
        {
            return None;
        }
        if tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && is_member(tx) {
            packet = true;
            continue;
        }
        if tx.subnetwork_id != SUBNETWORK_ID_NATIVE || !tx.payload.is_empty() || tx.gas != 0 || tx.outputs.is_empty() {
            return None;
        }
        let charge = cost(tx)?;
        if charge.iter().zip(remaining).any(|(&n, left)| n > left) {
            deferred.insert(tx.id());
        } else {
            for (left, n) in remaining.iter_mut().zip(charge) {
                *left -= n;
            }
        }
    }
    // Never shave the protected allowance to make an over-budget
    // packet pass. There must be actual excess before any substitution.
    if !packet || deferred.is_empty() {
        return None;
    }
    let projected = body.iter().filter(|tx| !deferred.contains(&tx.id())).cloned().collect();
    Some((projected, deferred))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        Hash64,
        tx::{TransactionInput, TransactionOutput},
    };

    fn transfer(n: u64) -> Transaction {
        Transaction::new(
            0,
            vec![TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(n), 0), vec![1], 0, 1)],
            vec![TransactionOutput::new(1000, Default::default())],
            n,
            SUBNETWORK_ID_NATIVE,
            0,
            vec![],
        )
    }

    fn packet() -> Transaction {
        let mut tx = transfer(9);
        tx.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
        tx.payload = vec![9];
        tx.finalize();
        tx
    }

    #[test]
    fn keeps_packet_and_fee_order_and_refills_after_a_large_transfer() {
        let body = [transfer(1), packet(), transfer(2), transfer(3)];
        for axis in 1..6 {
            let mut cap = [100; 6];
            cap[axis] = 2;
            let (projected, held) = plan(
                &body,
                |tx| tx.lock_time == 9,
                cap,
                |tx| {
                    let mut cost = [1; 6];
                    if tx.lock_time == 2 {
                        cost[axis] = 2;
                    }
                    Some(cost)
                },
            )
            .unwrap();
            assert_eq!(projected.iter().map(|tx| tx.lock_time).collect::<Vec<_>>(), [1, 9, 3]);
            assert_eq!(held, HashSet::from([body[2].id()]));
        }
    }
    #[test]
    fn no_shaving_ordinary_allowance_or_eviction_of_other_duties() {
        let body = [transfer(1), packet()];
        assert!(plan(&body, |_| true, [1; 6], |_| Some([1; 6])).is_none());
        assert!(plan(&body, |_| false, [1; 6], |_| Some([2; 6])).is_none());
        assert!(plan(&body, |_| true, [1; 6], |_| None).is_none());
        assert!(plan(&[transfer(1)], |_| true, [1; 6], |_| Some([2; 6])).is_none());
        for mut non_payment in [transfer(2), packet()] {
            non_payment.payload = vec![2];
            non_payment.finalize();
            assert!(plan(&[transfer(1), packet(), non_payment], |tx| tx.payload == [9], [1; 6], |_| Some([2; 6])).is_none());
        }
    }
    #[test]
    fn dependencies_and_conflicts_survive_neither_order_even_on_excess_rows() {
        for parent in [packet(), transfer(1)] {
            for prev in [parent.inputs[0].previous_outpoint, TransactionOutpoint::new(parent.id(), 0)] {
                let mut other = transfer(2);
                other.inputs[0].previous_outpoint = prev;
                other.finalize();
                let mut rows = vec![parent.clone(), other];
                if parent.subnetwork_id == SUBNETWORK_ID_NATIVE {
                    rows.push(packet());
                }
                for _ in 0..2 {
                    assert!(plan(&rows, |_| true, [1; 6], |_| Some([2; 6])).is_none());
                    rows.reverse();
                }
            }
        }
    }
}
