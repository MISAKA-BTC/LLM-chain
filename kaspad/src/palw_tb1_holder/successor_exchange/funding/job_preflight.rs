//! Price a V3 Job before spending its finite three-owner signing action.
//! A quote is neither a reservation nor permission to relay a transaction.
use super::{
    JobFunding, PacketCost, action_id,
    autonomy_policy::{Policy, SourceClass, probe_job_inputs, reservation},
    check_role_source, invalid,
};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::Config,
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    palw_fast_final600::offer::JobOfferV1,
    tx::{TransactionOutpoint, UtxoEntry},
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair;
use std::{io, path::Path};

pub(super) struct QuotedSource {
    action: Hash64,
    point: TransactionOutpoint,
    entry: UtxoEntry,
    class: SourceClass,
    // A V3 quote always pins the selected and virtual views, including
    // when the payer explicitly named this source instead of reusing change.
    view: (Hash64, u64, u64),
}

impl QuotedSource {
    fn check_publication(&self, native: &dyn ConsensusApi) -> io::Result<()> {
        let (tip, epoch, generation) = self.view;
        super::super::handover_votes::current(native, tip, epoch)?;
        if native.is_consensus_in_transitional_ibd_state()
            || native.get_checked_sink_v1().map_err(io::Error::other)? != tip
            || native.palw_producer_read_generation_v1() != Some(generation)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }

    fn check_coin(&self, native: &dyn ConsensusApi, unavailable: &impl Fn(TransactionOutpoint) -> bool) -> io::Result<()> {
        check_role_source(native, self.point, &self.entry, unavailable)?;
        if native.get_checked_selected_utxo_entry_v1(self.point)?.as_ref() != Some(&self.entry) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }

    fn check_live(&self, native: &dyn ConsensusApi, unavailable: &impl Fn(TransactionOutpoint) -> bool) -> io::Result<()> {
        self.check_publication(native)?;
        self.check_coin(native, unavailable)?;
        self.check_publication(native)
    }

    // Only an unreserved draft may yield the remaining pricing turn to a
    // different Job. A transient failure of the publication itself, discovery
    // or the journal must never look like a local coin conflict.
    fn ready_for_trial(
        &self,
        native: &dyn ConsensusApi,
        unavailable: &impl Fn(TransactionOutpoint) -> bool,
        fresh_trial: bool,
    ) -> io::Result<bool> {
        if !fresh_trial {
            return self.check_live(native, unavailable).map(|()| true);
        }
        self.check_publication(native)?;
        let ready = match self.check_coin(native, unavailable) {
            Ok(()) => true,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => false,
            Err(error) => return Err(error),
        };
        self.check_publication(native)?;
        Ok(ready)
    }

    pub(super) fn checked(
        &self,
        native: &dyn ConsensusApi,
        action: Hash64,
        unavailable: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<(TransactionOutpoint, UtxoEntry, SourceClass)> {
        if self.action != action {
            return Err(invalid("Job quote does not match carrier action"));
        }
        self.check_live(native, unavailable)?;
        Ok((self.point, self.entry.clone(), self.class))
    }
}

pub(super) fn conflicted(offer: &JobOfferV1, spent: &dyn Fn(TransactionOutpoint) -> bool) -> bool {
    spent(offer.job.quote.funding_bond.0)
        || spent(offer.original_fee.input)
        || offer.review.is_some_and(|r| spent(r.fee_input) || spent(r.miner_bond.0))
}

// Fee roots dedicated to future keys are not necessarily visible to the
// transaction pool or the selected ledger. Check before spending a Job action.
fn intake_conflicted(
    offer: &JobOfferV1,
    spent: &dyn Fn(TransactionOutpoint) -> bool,
    dedicated: impl Fn(TransactionOutpoint) -> bool,
) -> bool {
    conflicted(offer, &|point| dedicated(point) || spent(point))
}

fn job_inputs(offer: &JobOfferV1) -> io::Result<[TransactionOutpoint; 4]> {
    let review = offer.review.ok_or_else(|| invalid("resident Job lacks its review contract"))?;
    Ok([offer.original_fee.input, review.fee_input, offer.job.quote.funding_bond.0, review.miner_bond.0])
}

// A merge can introduce an input not yet present on the selected parent,
// or remove an input still shown on that parent. Neither suffices to commit
// a new V3 Job. The caller pins the publication across the complete read.
pub(super) fn selected_inputs(native: &dyn ConsensusApi, points: [TransactionOutpoint; 4]) -> io::Result<bool> {
    for point in points {
        let Some(coin) = native.get_checked_virtual_utxo_entry_v1(point)? else { return Ok(false) };
        if native.get_checked_selected_utxo_entry_v1(point)? != Some(coin) {
            return Ok(false);
        }
    }
    Ok(true)
}

impl JobFunding<'_> {
    pub(in crate::palw_tb1_holder::successor_exchange) fn selected_inputs(
        native: &dyn ConsensusApi,
        offer: &JobOfferV1,
    ) -> io::Result<bool> {
        // Neither a retained packet nor a signing callback may downgrade
        // a pending read to permission to change the original inputs.
        selected_inputs(native, job_inputs(offer)?)
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn conflicts(&self, offer: &JobOfferV1) -> bool {
        intake_conflicted(offer, self.spent, |point| {
            self.fees.policy.as_ref().is_some_and(|p| p.dedicated_key_input(point))
                || crate::palw_tb1_holder::fee_scope::key_in_use(self.config.params.genesis.hash, point)
        })
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn quote(
        &mut self,
        root: &Path,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        daa: Option<u64>,
        worker: Hash64,
        trial: Hash64,
        fresh_trial: bool,
        offer: &JobOfferV1,
        protected: impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<bool> {
        // A rejected trial must never leave a previous offer priced.
        self.selected = None;
        if !daa.is_some_and(|d| self.config.params.resident_service_v3_active_at(d)) {
            return Ok(true);
        }
        if offer.version != 2 || offer.review.is_none() {
            return Err(invalid("resident V3 Job requires its review contract"));
        }
        if !self.fees.resident_job_policies.contains(&worker) || self.conflicts(offer) {
            return Ok(false);
        }
        let fees = &mut *self.fees;
        let policy = fees.policy.as_mut().ok_or_else(|| invalid("resident Job lacks signed monetary authority"))?;
        let points = job_inputs(offer)?;
        let action = action_id(self.config.params.genesis.hash, worker, &format!("job-{trial}"))?;
        if policy.has_reservation(action) {
            return Err(invalid("SigningStateUncertain: unsigned Job already has a carrier reservation"));
        }
        if !daa.is_some_and(|d| policy.admission_window().contains(&d)) || !policy.job_inputs_unreserved(points) {
            return Ok(false);
        }
        let ready = if fresh_trial {
            probe_job_inputs(native, tip, epoch, points)?
        } else {
            selected_inputs(native, points)?
        };
        if !ready {
            return Ok(false);
        }
        // Same wire layout as JobOfferV1::payload. Only the length affects
        // carrier pricing. Never persist or sign this temporary buffer.
        let payload = offer.payload([&[0; MLDSA87_SIGNATURE_LEN]; 3])?;
        let unavailable = |point| points.contains(&point) || (self.spent)(point) || protected(point);
        let Some(quote) =
            policy.quote_job_carrier(root, native, self.config, tip, epoch, action, payload, &fees.payer, fees.cap, &unavailable)?
        else {
            return Ok(false);
        };
        if !quote.ready_for_trial(native, &unavailable, fresh_trial)? {
            return Ok(false);
        }
        self.selected = Some(quote);
        Ok(true)
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn recheck(
        &self,
        native: &dyn ConsensusApi,
        offer: &JobOfferV1,
    ) -> io::Result<()> {
        if let Some(quote) = &self.selected {
            let points = job_inputs(offer)?;
            if self.conflicts(offer)
                || !self.fees.policy.as_ref().is_some_and(|policy| policy.job_inputs_unreserved(points))
                || !selected_inputs(native, points)?
            {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            quote.check_live(native, &self.spent)?;
        }
        Ok(())
    }
}

impl Policy {
    pub(super) fn quote_job_carrier(
        &mut self,
        root: &Path,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        epoch: u64,
        action: Hash64,
        payload: Vec<u8>,
        payer: &MLDSA87KeyPair,
        cap: u64,
        unavailable: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<Option<QuotedSource>> {
        if self.has_reservation(action) {
            return Err(invalid("SigningStateUncertain: unsigned Job already has a carrier reservation"));
        }
        let daa = native.get_virtual_daa_score();
        if !self.admission_window().contains(&daa) {
            return Ok(None);
        }
        // Use the ordinary selector including its authenticated discovery
        // journal. Only actual delivery may reserve funds or sign the carrier.
        let generation = native.palw_producer_read_generation_v1();
        let Some((point, entry, class)) =
            self.select_ordinary(root, native, config, tip, epoch, action, PacketCost::selected_job(&payload, cap), unavailable)?
        else {
            return Ok(None);
        };
        let prepared = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(
            config,
            &payer.verification_key,
            point,
            &entry,
            payload,
            cap,
        )
        .map_err(io::Error::other)?;
        let cost = reservation(action, &[], &[(point, entry.clone())], class, &prepared, tip, epoch, daa)?;
        if !self.job_budget_available(&cost) {
            return Ok(None);
        }
        self.check_unsigned_cost(&cost)?;
        let view = (tip, epoch, generation.ok_or(io::ErrorKind::WouldBlock)?);
        // The caller checks the priced source before retaining it. Only that
        // caller knows whether the original Job intent is already frozen.
        Ok(Some(QuotedSource { action, point, entry, class, view }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Inputs {
        entry: UtxoEntry,
        missing: Option<TransactionOutpoint>,
        virtual_only: Option<TransactionOutpoint>,
        moved: Option<TransactionOutpoint>,
    }

    impl ConsensusApi for Inputs {
        fn get_checked_virtual_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
            Ok((self.missing != Some(point)).then(|| self.entry.clone()))
        }

        fn get_checked_selected_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
            let mut entry = self.entry.clone();
            if self.moved == Some(point) {
                entry.block_daa_score += 1;
            }
            Ok((self.virtual_only != Some(point)).then_some(entry))
        }
    }

    #[test]
    fn each_job_fee_or_bond_conflicts_with_a_future_key_or_a_new_spend() {
        use borsh::BorshDeserialize;
        use kaspa_consensus_core::{
            palw_fast_final600::offer::{OriginalFeeV1, StaticJobV1},
            palw_minimal_review_v1::MinimalReviewJobTermsV1,
        };
        // Only exercise input routing, not the native admission contract.
        let h = Hash64::from_u64_word;
        let point = |index| TransactionOutpoint::new(h(1), index);
        let mut zero = io::Cursor::new(vec![0u8; 65536]);
        let mut original_fee = OriginalFeeV1::deserialize_reader(&mut zero).unwrap();
        original_fee.input = point(1);
        let mut review = MinimalReviewJobTermsV1::deserialize_reader(&mut zero).unwrap();
        review.fee_input = point(2);
        review.miner_bond.0 = point(3);
        let mut job = StaticJobV1::deserialize_reader(&mut zero).unwrap();
        job.quote.funding_bond.0 = point(4);
        let mut offer = JobOfferV1 {
            version: 2,
            network: h(2),
            profile: h(3),
            lease: h(4),
            source_anchor: h(5),
            cycle_sequence: 1,
            job,
            original_fee,
            review: Some(review),
        };
        assert!(!intake_conflicted(&offer, &|_| false, |p| p == point(5)));
        for input in [1, 2, 3, 4].map(point) {
            assert!(intake_conflicted(&offer, &|_| false, |p| p == input));
            assert!(intake_conflicted(&offer, &|p| p == input, |_| false));
        }
        offer.version = 1;
        offer.review = None;
        assert!(intake_conflicted(&offer, &|_| false, |p| p == point(1)));
        assert!(intake_conflicted(&offer, &|_| false, |p| p == point(4)));
        assert!(!intake_conflicted(&offer, &|_| false, |p| p == point(2) || p == point(3)));
    }

    #[test]
    fn resident_offer_needs_both_fees_and_bonds_on_the_same_parent() {
        let h = Hash64::from_u64_word;
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&h(1).as_bytes());
        let points = [1, 2, 3, 4].map(|i| TransactionOutpoint::new(h(i), 0));
        let mut inputs = Inputs {
            entry: UtxoEntry::new(12345, script, 19, false),
            missing: None,
            virtual_only: None,
            moved: None,
        };
        for point in points {
            inputs.virtual_only = Some(point);
            assert!(!selected_inputs(&inputs, points).unwrap());
            inputs.virtual_only = None;
            inputs.missing = Some(point);
            assert!(!selected_inputs(&inputs, points).unwrap());
            inputs.missing = None;
            inputs.moved = Some(point);
            assert!(!selected_inputs(&inputs, points).unwrap());
            inputs.moved = None;
            assert!(selected_inputs(&inputs, points).unwrap());
        }
    }

    struct CarrierView {
        coin: UtxoEntry,
        error: io::ErrorKind,
        generation: std::sync::atomic::AtomicU64,
        ibd: bool,
    }

    impl ConsensusApi for CarrierView {
        fn get_sink(&self) -> Hash64 {
            Hash64::from_u64_word(77)
        }

        fn is_consensus_in_transitional_ibd_state(&self) -> bool {
            self.ibd
        }

        fn pruning_import_status(
            &self,
        ) -> Result<
            (kaspa_consensus_core::pruning::PruningImportSessionStateV1, bool),
            kaspa_consensus_core::errors::pruning::PruningImportError,
        > {
            Ok((Default::default(), true))
        }

        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(self.generation.load(std::sync::atomic::Ordering::SeqCst))
        }

        fn palw_locked_bond_outpoints_checked_v3(
            &self,
        ) -> Result<Vec<TransactionOutpoint>, kaspa_consensus_core::palw_state_v2::PalwStateV2Error> {
            Ok(Vec::new())
        }

        fn get_checked_virtual_utxo_entry_v1(&self, _: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
            Ok(Some(self.coin.clone()))
        }

        fn get_checked_selected_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
            if point.index == 1 {
                return Err(self.error.into());
            }
            Ok(Some(self.coin.clone()))
        }
    }

    fn carrier() -> (CarrierView, QuotedSource) {
        let h = Hash64::from_u64_word;
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&h(1).as_bytes());
        let view = CarrierView {
            coin: UtxoEntry::new(12345, script, 19, false),
            error: io::ErrorKind::WouldBlock,
            generation: std::sync::atomic::AtomicU64::new(10),
            ibd: false,
        };
        let quote = QuotedSource {
            action: h(4),
            point: TransactionOutpoint::new(h(8), 1),
            entry: view.coin.clone(),
            class: SourceClass::SpendableNative,
            view: (view.get_sink(), 0, 10),
        };
        (view, quote)
    }

    #[test]
    fn only_fresh_carrier_conflicts_yield_to_an_independent_draft() {
        let (mut view, first) = carrier();
        let (_, mut second) = carrier();
        second.action = Hash64::from_u64_word(5);
        second.point.index = 2;
        let free = |_| false;
        assert!(!first.ready_for_trial(&view, &free, true).unwrap());
        assert!(!second.ready_for_trial(&view, &|point| point == second.point, true).unwrap());
        assert!(second.ready_for_trial(&view, &free, true).unwrap());
        assert_eq!(first.ready_for_trial(&view, &free, false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(first.checked(&view, first.action, &free).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        view.error = io::ErrorKind::InvalidData;
        assert_eq!(first.ready_for_trial(&view, &free, true).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_busy_carrier_never_masks_a_changed_publication_or_import() {
        let (mut view, mut quote) = carrier();
        let original = quote.view;
        for stale in [(Hash64::default(), 0, 10), (original.0, 1, 10), (original.0, 0, 9)] {
            quote.view = stale;
            assert_eq!(
                quote.ready_for_trial(&view, &|_| panic!("stale quote probed"), true).unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
        }
        quote.view = original;
        view.ibd = true;
        assert_eq!(quote.ready_for_trial(&view, &|_| true, true).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        view.ibd = false;
        let raced = |_| {
            view.generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            true
        };
        assert_eq!(quote.ready_for_trial(&view, &raced, true).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
}
