//! Read-only DNS spend protection. Never publish this conservative set as
//! accepted mutations. A later raw unbond cannot release a prior declaration.
use super::*;
use kaspa_consensus_core::block::BlockTransactionsV3;

fn add(view: &mut ActiveBondView, body: &[Transaction], daa: u64, (floor, period): (u64, u64)) {
    // Unbond authorization has no bearing on Inserts.
    let mut changes = bond_mutations_from_accepted_txs(body, daa, floor, period, false);
    changes.retain(|change| matches!(change, BondMutation::Insert(..)));
    view.apply(&changes);
}

fn project<E>(
    parent: &ActiveBondView,
    daa: u64,
    floors: (u64, u64),
    selected: &[Transaction],
    siblings: impl Iterator<Item = Result<BlockTransactionsV3, E>>,
    own: &[Transaction],
) -> Result<ActiveBondView, E> {
    let mut view = parent.clone();
    add(&mut view, selected, daa, floors);
    for body in siblings {
        add(&mut view, &body?, daa, floors);
    }
    if !own.is_empty() {
        add(&mut view, own, daa, floors);
    }
    Ok(view)
}

impl VirtualStateProcessor {
    pub(super) fn funding_order(&self, ctx: &UtxoProcessingContext<'_>, daa: u64) -> Vec<BlockHash> {
        if let Some(order) = ctx.gc2_order() {
            order.blocks().iter().skip(1).copied().collect()
        } else {
            self.acceptance_ordered_mergeset_without_selected_parent(&ctx.ghostdag_data, daa)
        }
    }

    pub(super) fn funding_body(&self, hash: BlockHash) -> Result<BlockTransactionsV3, NativeCoverageV1> {
        let missing = || NativeCoverageV1::unsupported::<Self>("native funding", "mergeset body or coinbase unavailable");
        let body = self.block_transactions_store.get(hash).map_err(|_| missing())?;
        if body.is_empty() {
            return Err(missing());
        }
        Ok(body)
    }

    pub(super) fn declared_bonds(
        &self,
        parent: &ActiveBondView,
        daa: u64,
        selected: &[Transaction],
        order: &[BlockHash],
        own: &[Transaction],
    ) -> Result<ActiveBondView, NativeCoverageV1> {
        project(parent, daa, self.dns_bond_floors(), selected, order.iter().map(|&hash| self.funding_body(hash)), own)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        constants::TX_VERSION,
        dns_finality::{DNS_PAYLOAD_VERSION_V1, StakeBondPayload},
        subnets::SUBNETWORK_ID_STAKE_BOND,
    };

    fn bond(id: u64, amount: u64) -> Transaction {
        let owner = BlockHash::from_u64_word(id);
        let payload = StakeBondPayload {
            version: DNS_PAYLOAD_VERSION_V1,
            owner_pubkey_hash: owner,
            validator_pubkey_hash: owner,
            validator_pubkey: vec![1; 2592],
            amount,
            activation_daa_score: 1,
            unbonding_period_blocks: 1,
            owner_reward_spk_payload: [1; 64],
        };
        Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_STAKE_BOND, 0, borsh::to_vec(&payload).unwrap())
    }

    #[test]
    fn streamed_view_matches_whole_scope_including_duplicates_and_floors() {
        let parent = ActiveBondView::new();
        let selected = [bond(1, 25)];
        let sibling = [bond(2, 20), bond(3, 19)];
        let own = [bond(4, 30)];
        let read = [sibling.to_vec(), selected.to_vec()].into_iter().map(|v| Ok::<_, ()>(BlockTransactionsV3::from(v)));
        let view = project(&parent, 84, (20, 400), &selected, read, &own).unwrap();
        let mut reference = parent.clone();
        let all = [&selected[..], &sibling, &selected, &own].concat();
        add(&mut reference, &all, 84, (20, 400));
        assert_eq!(view, reference);
        for tx in [&selected[0], &sibling[0], &own[0]] {
            let point = TransactionOutpoint::new(tx.id(), 0);
            let record = view.get(&point).unwrap();
            assert_eq!((record.activation_daa_score, record.unbonding_period_blocks), (84, 400));
            assert!(parent.get(&point).is_none());
        }
        assert!(view.get(&TransactionOutpoint::new(sibling[1].id(), 0)).is_none());
    }

    #[test]
    fn missing_sibling_never_returns_partial_view() {
        let parent = ActiveBondView::new();
        let mut reads = 0;
        let bodies = (0..3).map(|i| {
            reads += 1;
            if i == 1 { Err(i) } else { Ok(BlockTransactionsV3::from(vec![bond(i + 1, 20)])) }
        });
        assert_eq!(project(&parent, 84, (1, 1), &[bond(9, 30)], bodies, &[]), Err(1));
        assert_eq!(reads, 2);
        assert_eq!(parent, ActiveBondView::new());
    }
}
