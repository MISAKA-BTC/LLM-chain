//! Check the nominated fee coin under the exact publication of a live C
//! debit. An address index supplies candidates only, never an exemption.
use super::super::{auth_limits::DelayedSources, selected_funding::Source};
use super::*;
use crate::{
    model::stores::{
        stake_bonds::StakeBondsStoreReader,
        virtual_state::{VirtualState, VirtualStateStoreReader},
    },
    pipeline::virtual_processor::utxo_validation::UtxoProcessingContext,
};
use kaspa_consensus_core::{
    mldsa87_primitives::p2pkh_mldsa87_payload, palw_positive_source_read_v2::PositiveSourceChargeV2, palw_state_v2::PalwChainStateV2,
    tx::UtxoEntry, utxo::utxo_diff::ImmutableUtxoDiff,
};

fn ordinary_coin(coin: &UtxoEntry, now: u64, maturity: u64) -> bool {
    coin.amount != 0
        && p2pkh_mldsa87_payload(&coin.script_public_key).is_some()
        && now.checked_sub(coin.block_daa_score).is_some_and(|age| !coin.is_coinbase || age >= maturity)
}

impl VirtualStateProcessor {
    pub(crate) fn positive_source_fee_coin_v2(
        self: &Arc<Self>,
        parent: Hash64,
        request: RequestId,
        result: ResultId,
        unit: u64,
        point: TransactionOutpoint,
    ) -> Result<(PositiveSourceViewIdV2, PositiveSourcePaymentV2, Option<UtxoEntry>), E> {
        let (read, payment, _) =
            self.selected_source_v2(result, Some((request, Some(unit))), Some(parent), None)?.ok_or(E::Missing)?;
        let p = payment.ok_or(E::Missing)?;
        if !matches!(p.charge, PositiveSourceChargeV2::Earned { payment: None, .. }) || p.current.is_none() {
            return Err(E::Binding);
        }
        let (generation, warm) = self.lkg_virtual_state.load_versioned();
        let params = self.palw_state_params_v2.as_ref().ok_or(E::Inactive)?;
        let (tip, state) = self.palw_v2_reader_state(params).map_err(|_| E::Unavailable)?.ok_or(E::Unavailable)?;
        if generation != read.view.generation || tip != parent || state.state_root() != read.view.state_root {
            return Err(E::StaleView);
        }
        let fee =
            if Some(point) == p.current || point == p.original { None } else { self.source_fee_at(&warm, parent, &state, point)? };
        read.check_selected()?;
        Ok((read.view, p, fee))
    }

    fn source_fee_at(
        &self,
        warm: &VirtualState,
        parent: Hash64,
        state: &PalwChainStateV2,
        point: TransactionOutpoint,
    ) -> Result<Option<UtxoEntry>, E> {
        let params = &self.native_redemption_params_v33;
        let now = warm.daa_score;
        let coin = {
            let stores = self.virtual_stores.read();
            let live = stores.state.get().map_err(|_| E::Unavailable)?;
            stores
                .state
                .checked_funding_parent(&live, params.isolated_gc2_profile(), parent, || self.palw_committed_root_v1(state))
                .map_err(|_| E::Unavailable)?;
            // A virtual-only creation or replacement must first be selected.
            if live.utxo_diff.added().contains_key(&point) || live.utxo_diff.removed().contains_key(&point) {
                return Ok(None);
            }
            let Some(coin) = stores.utxo_set.get(&point).optional().map_err(|_| E::Unavailable)? else { return Ok(None) };
            if !ordinary_coin(&coin, now, params.coinbase_spend_maturity()) {
                return Ok(None);
            }
            coin
        };
        // Use exactly the virtual acceptance order, including delayed GC2
        // siblings. Do not grant an exception for a booking or settlement.
        let (tip, order) = self.template_source_order(warm, None).map_err(|_| E::Unavailable)?;
        if tip != parent {
            return Err(E::StaleView);
        }
        let mut ctx = match order {
            DelayedSources::Gc2(order) => UtxoProcessingContext::new_gc2((&warm.ghostdag_data).into(), warm.multiset.clone(), order),
            DelayedSources::Ordinary(_) => UtxoProcessingContext::new((&warm.ghostdag_data).into(), warm.multiset.clone()),
        };
        self.populate_selected_funding(&mut ctx, Some(state), Source::Virtual(now)).map_err(|_| E::Unavailable)?;
        let dns = if self.dns_params.is_some() {
            self.stake_bonds_store.read().get(&point).optional().map_err(|_| E::Unavailable)?
        } else {
            None
        };
        if !self.ordinary_source_fee_allowed(&ctx, state, now, point, &coin, dns.as_deref(), warm.accepted_tx_ids.first().copied())? {
            return Ok(None);
        }
        Ok(Some((*coin).clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk;
    #[test]
    fn source_fee_requires_native_value_and_the_full_unanchored_coinbase_age() {
        let mut c = UtxoEntry::new(7, p2pkh_mldsa87_spk(&[3; 64]), 90, true);
        assert!(!ordinary_coin(&c, 89, 10));
        assert!(!ordinary_coin(&c, 99, 10));
        assert!(ordinary_coin(&c, 100, 10));
        c.is_coinbase = false;
        assert!(!ordinary_coin(&c, 89, 10));
        assert!(ordinary_coin(&c, 90, 10));
        c.amount = 0;
        assert!(!ordinary_coin(&c, 90, 10));
        c.amount = 1;
        c.script_public_key = Default::default();
        assert!(!ordinary_coin(&c, 90, 10));
    }
}
