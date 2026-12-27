//! Original inference uses the admitted Job's inputs. A wallet hint or a
//! restored local journal is not a substitute for the current selected UTXO.
use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_state_v2::{PalwChainStateV2, fast_jobs::AcceptedJobOfferV1},
};

#[derive(Clone, Copy)]
pub(super) struct Inputs {
    points: [TransactionOutpoint; 4],
    original_amount: u64,
    review_cap: u64,
    reward: u64,
    miner: u64,
    payer: Hash64,
    generation: u64,
}

// Collateral can back several separately admitted liabilities. A fee input
// cannot pay another Job or double as either Bond.
fn distinct(points: [TransactionOutpoint; 4], mut other_fees: impl Iterator<Item = TransactionOutpoint>) -> bool {
    !points[1..].contains(&points[0]) && !points[2..].contains(&points[1]) && !other_fees.any(|point| points.contains(&point))
}

impl Inputs {
    pub(super) fn read(
        state: &PalwChainStateV2,
        index: usize,
        jobs: &[AcceptedJobOfferV1],
        payer: &[u8],
        generation: Option<u64>,
    ) -> io::Result<Option<Self>> {
        let job = &jobs[index];
        let Some(review) = job.offer.review else { return Ok(None) };
        let original = &job.offer.original_fee;
        let reward = job.offer.job.quote.funding_bond;
        let points = [original.input, review.fee_input, reward.0, review.miner_bond.0];
        let peers = jobs
            .iter()
            .enumerate()
            .filter(|(i, r)| *i != index && !r.original_fee_released && r.original_fee_paid.is_none())
            .flat_map(|(_, r)| std::iter::once(r.offer.original_fee.input).chain(r.offer.review.map(|review| review.fee_input)));
        if original.payer_key.as_slice() != payer || !distinct(points, peers) {
            return Ok(None);
        }
        let (Some(reward), Some(miner)) = (state.bond(&reward), state.bond(&review.miner_bond)) else { return Ok(None) };
        Ok(Some(Self {
            points,
            original_amount: job.fee_source_amount,
            review_cap: review.fee_maximum_sompi,
            reward: reward.collateral,
            miner: miner.collateral,
            payer: job.fee_payer,
            generation: generation.ok_or(io::ErrorKind::WouldBlock)?,
        }))
    }

    pub(super) fn check(
        &self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
        usage: &impl Fn([TransactionOutpoint; 4], u64) -> io::Result<OriginalUse>,
    ) -> io::Result<OriginalUse> {
        let (_, daa) = native.palw_tb1_candidate_clock(tip)?;
        let current = || original_turn::current_view(native, tip, epoch, Some(self.generation));
        if original_turn::source(self.funded(native, params, daa), Some(self.generation), current)?.is_none() {
            return Ok(OriginalUse::Hold);
        }
        let decision = usage(self.points, daa)?;
        current()?;
        Ok(decision)
    }

    fn funded(&self, native: &dyn ConsensusApi, params: &Params, daa: u64) -> io::Result<Option<()>> {
        for (i, point) in self.points.iter().copied().enumerate() {
            let Some(entry) = native.get_checked_virtual_utxo_entry_v1(point)? else { return Ok(None) };
            if native.get_checked_selected_utxo_entry_v1(point)?.as_ref() != Some(&entry) {
                return Ok(None);
            }
            if i < 2
                && (p2pkh_mldsa87_payload(&entry.script_public_key) != Some(self.payer)
                    || entry.is_coinbase
                        && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                            entry.block_daa_score,
                            daa,
                            params.coinbase_spend_maturity(),
                            None,
                        ))
            {
                return Ok(None);
            }
            if match i {
                0 => entry.amount != self.original_amount,
                1 => entry.amount <= self.review_cap,
                2 => entry.amount < self.reward,
                _ => entry.amount < self.miner,
            } {
                return Ok(None);
            }
        }
        Ok(Some(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        errors::pruning::PruningImportError, mldsa87_primitives::p2pkh_mldsa87_spk, pruning::PruningImportSessionStateV1,
        tx::UtxoEntry,
    };

    struct View {
        coins: [UtxoEntry; 4],
        missing: Option<u32>,
        spent: Option<u32>,
        unavailable: Option<io::ErrorKind>,
        generation: u64,
        daa: u64,
    }
    impl ConsensusApi for View {
        fn get_sink(&self) -> Hash64 {
            Hash64::from_u64_word(20)
        }
        fn is_consensus_in_transitional_ibd_state(&self) -> bool {
            false
        }
        fn pruning_import_status(&self) -> Result<(PruningImportSessionStateV1, bool), PruningImportError> {
            Ok((Default::default(), true))
        }
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(self.generation)
        }
        fn palw_tb1_candidate_clock(&self, tip: Hash64) -> io::Result<(u64, u64)> {
            assert_eq!(self.get_sink(), tip);
            Ok((8, self.daa))
        }
        fn get_checked_virtual_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
            Ok((self.spent != Some(point.index)).then(|| self.coins[point.index as usize].clone()))
        }
        fn get_checked_selected_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
            if let Some(kind) = self.unavailable { return Err(kind.into()); }
            Ok((self.missing != Some(point.index)).then(|| self.coins[point.index as usize].clone()))
        }
    }

    #[test]
    fn independent_original_rechecks_selected_virtual_maturity_and_generation() {
        let params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        let h = Hash64::from_u64_word;
        let inputs = Inputs {
            points: [0, 1, 2, 3].map(|i| TransactionOutpoint::new(h(1), i)),
            original_amount: 10,
            review_cap: 9,
            reward: 10,
            miner: 10,
            payer: h(2),
            generation: 7,
        };
        let script = p2pkh_mldsa87_spk(&inputs.payer.as_bytes());
        let mut view = View {
            coins: [0, 1, 2, 3].map(|i| UtxoEntry::new(10, script.clone(), 50, i == 0)),
            missing: None,
            spent: None,
            unavailable: None,
            generation: 7,
            daa: 50 + params.coinbase_spend_maturity(),
        };
        let epoch = view.pruning_import_status().unwrap().0.epoch;
        let check = |v: &View| inputs.check(v, &params, v.get_sink(), epoch, &|_, _| Ok(OriginalUse::Fresh));
        assert_eq!(check(&view).unwrap(), OriginalUse::Fresh);
        for i in 0..4 {
            view.missing = Some(i);
            assert_eq!(check(&view).unwrap(), OriginalUse::Hold);
            view.missing = None;
            view.spent = Some(i);
            assert_eq!(check(&view).unwrap(), OriginalUse::Hold);
            view.spent = None;
            view.coins[i as usize].amount -= 1;
            assert_eq!(check(&view).unwrap(), OriginalUse::Hold);
            view.coins[i as usize].amount += 1;
        }
        view.daa -= 1;
        assert_eq!(check(&view).unwrap(), OriginalUse::Hold);
        view.daa += 1;
        assert_eq!(check(&view).unwrap(), OriginalUse::Fresh);
        assert_eq!(inputs.check(&view, &params, view.get_sink(), epoch, &|_, _| Ok(OriginalUse::Hold)).unwrap(), OriginalUse::Hold);
        // A local payment decision is never treated as an unavailable coin.
        let fail = |_, _| Err(io::ErrorKind::NotFound.into());
        assert_eq!(inputs.check(&view, &params, view.get_sink(), epoch, &fail).unwrap_err().kind(), io::ErrorKind::NotFound);
        view.unavailable = Some(io::ErrorKind::InvalidData);
        assert_eq!(check(&view).unwrap_err().kind(), io::ErrorKind::InvalidData);
        view.unavailable = Some(io::ErrorKind::WouldBlock);
        assert_eq!(inputs.check(&view, &params, view.get_sink(), epoch, &|_, _| panic!("missing UTXO")).unwrap(), OriginalUse::Hold);
        view.generation += 1;
        assert_eq!(check(&view).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        view.unavailable = None;
        view.missing = Some(1);
        assert_eq!(check(&view).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        view.missing = None;
        assert_eq!(check(&view).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn shared_collateral_does_not_allow_reusing_another_jobs_payment() {
        let [a, b, c, d] = [0, 1, 2, 3].map(|i| TransactionOutpoint::new(Hash64::from_u64_word(11), i));
        assert!(distinct([a, b, c, c], [d].into_iter()));
        assert!(!distinct([a, b, c, d], [b].into_iter()));
        assert!(!distinct([a, b, c, d], [c].into_iter()));
        assert!(!distinct([a, a, c, d], std::iter::empty()));
        assert!(!distinct([a, c, c, d], std::iter::empty()));
    }
}
