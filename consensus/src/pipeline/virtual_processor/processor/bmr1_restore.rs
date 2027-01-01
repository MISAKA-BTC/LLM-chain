//! Same-point funding checks on cold start/import. No history sweep belongs
//! in the normal per-block path. Never treat a failed store read as an exit.
use super::super::VirtualStateProcessor;
use crate::{
    consensus::reader_store_io_error,
    model::stores::{
        utxo_set::{DbUtxoSetStore, UtxoSetStoreReader},
        virtual_state::VirtualState,
    },
};
use kaspa_consensus_core::{
    Hash64,
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_state_v2::{PalwChainStateV2, PalwConsensusObjectV2, PalwStateV2Error, palw_bond_burn_obligation_v2},
    tx::{TransactionOutpoint, UtxoEntry},
    utxo::utxo_diff::UtxoDiff,
};
use kaspa_database::prelude::StoreResultExt;
use std::{io, sync::atomic::Ordering};

#[path = "gc2_material_inputs.rs"]
pub(super) mod material;
#[path = "bmr1_restore/minimal_supplier.rs"]
mod minimal_supplier;

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

pub(super) fn state_error(error: PalwStateV2Error) -> io::Error {
    match error {
        PalwStateV2Error::NativeResource(reason) => io::Error::new(io::ErrorKind::WouldBlock, reason),
        PalwStateV2Error::NativeContextUnavailable(_) => io::Error::new(io::ErrorKind::WouldBlock, error),
        _ => io::Error::new(io::ErrorKind::InvalidData, error),
    }
}

pub(super) fn selected_entry(
    point: &TransactionOutpoint, diff: Option<&UtxoDiff>,
    read: impl FnOnce(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
) -> io::Result<Option<UtxoEntry>> {
    let current = read(point)?;
    let Some(diff) = diff else { return Ok(current) };
    // The reverse diff alone cannot tell whether a virtual withdrawal was
    // actually installed. Check both halves of the same stored publication.
    if (diff.remove.contains_key(point) || diff.add.contains_key(point)) && current.as_ref() != diff.add.get(point) {
        return Err(invalid("restored virtual UTXO differs from its committed acceptance diff"));
    }
    diff.entry_before(point, |_| Ok(current))
}

fn check_virtual_exit(
    point: &TransactionOutpoint, diff: &UtxoDiff, locked_at_acceptance: impl FnOnce() -> io::Result<bool>,
) -> io::Result<()> {
    let Some(prior) = diff.remove.get(point) else { return Ok(()) };
    if let Some(replacement) = diff.add.get(point) {
        // A different accepting child can change DAA, never the funding output.
        if prior.amount != replacement.amount || prior.script_public_key != replacement.script_public_key
            || prior.is_coinbase != replacement.is_coinbase
        {
            return Err(invalid("virtual reacceptance changed the BMR1 funding output"));
        }
    } else if locked_at_acceptance()? {
        return Err(invalid("virtual acceptance spends locked BMR1 principal"));
    }
    Ok(())
}

fn check_principal(
    collateral: u64, slashed: u64, locked: bool, carrier_owner: Option<Hash64>, selected: Option<&UtxoEntry>, tip_daa: u64,
) -> io::Result<()> {
    // Slash debits the native balance immediately. The original outpoint
    // keeps the gross amount until its exit destroys the accumulated debit.
    let principal = collateral.checked_add(slashed).ok_or_else(|| invalid("BMR1 gross principal overflows"))?;
    let Some(entry) = selected else {
        return if locked { Err(invalid("locked BMR1 funding outpoint is absent")) } else { Ok(()) };
    };
    if entry.amount < principal || entry.block_daa_score > tip_daa {
        return Err(invalid("BMR1 outpoint cannot cover original collateral at the selected point"));
    }
    // A native registration fixes this script. Genesis instead binds the
    // configured premine outpoint and can use a separate custody key.
    if carrier_owner.is_some_and(|owner| entry.is_coinbase || entry.script_public_key != p2pkh_mldsa87_spk(&owner.as_bytes())) {
        return Err(invalid("BMR1 funding output differs from its registered carrier"));
    }
    Ok(())
}

fn selected_reader<'a>(
    store: &'a DbUtxoSetStore, virtual_state: Option<&'a VirtualState>,
) -> impl Fn(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>> + Copy + 'a {
    move |point: &TransactionOutpoint| {
        selected_entry(point, virtual_state.map(|v| &v.utxo_diff), |key| {
            UtxoSetStoreReader::get(store, key).optional().map_err(reader_store_io_error)
                .map(|entry| entry.map(|row| row.as_ref().clone()))
        })
    }
}

// A missing or contradictory receipt belongs to the pinned view only.
// Check the import epoch even on failure before reporting a source hold.
fn finish_supplier_read<T>(result: io::Result<T>, exiting: bool, recheck: impl FnOnce() -> io::Result<()>) -> io::Result<T> {
    if result.as_ref().is_err_and(|error| error.kind() == io::ErrorKind::Interrupted) {
        return result;
    }
    if exiting {
        return Err(io::ErrorKind::Interrupted.into());
    }
    recheck()?;
    result
}

impl VirtualStateProcessor {
    pub(super) fn check_court_custody_v1(
        &self, state: &kaspa_consensus_core::palw_native_resource_v1::NativeChainStateV1,
        store: &DbUtxoSetStore, virtual_state: Option<&VirtualState>,
    ) -> io::Result<Option<serde_json::Value>> {
        let selected = selected_reader(store, virtual_state);
        // This preliminary read can open a paid tip before the full
        // supplier rewind starts. Pin it independently, including errors.
        let inputs = if let Some(tip) = state.last_point()
            && self.native_redemption_params_v33.enforces_minimal_supplier_custody()
            && state.qf1_material_payment(tip.block).is_some()
            && state.minimal_supplier_custody_active(&self.native_redemption_params_v33, tip.block)?
            && state.minimal_supplier_reply_at_tip(tip.block)?.is_some()
        {
            let view = self.palw_historical_view_capture_v1()?;
            view.check_minimal_activation_import_point_v1(tip.block)?;
            let read = material::check_tip(self, state, selected);
            finish_supplier_read(read, self.is_consensus_exiting.load(Ordering::Acquire), || {
                self.check_palw_historical_capture_v1(&view)
            })?
        } else {
            material::check_tip(self, state, selected)?
        };
        self.check_retained_gc2_court_v1(state, inputs, virtual_state.map(|v| &v.utxo_diff), selected)
    }

    pub(super) fn check_restored_custody_v1(
        &self, state: &PalwChainStateV2, store: &DbUtxoSetStore, virtual_state: Option<&VirtualState>,
    ) -> io::Result<()> {
        // The selected state can be several replayed deltas past the audited
        // snapshot. Reconcile the original split, pending rows and burn here.
        state.check_bmr1_recoveries_v1().map_err(state_error)?;
        if let Some(params) = self.palw_state_params_v2.as_ref() {
            state.check_restored_reporter_payments_v1(params).map_err(state_error)?;
        }
        let tip = state.last_point().ok_or_else(|| invalid("restored custody lacks its native point"))?;
        let selected = selected_reader(store, virtual_state);
        state.check_restored_minimal_job_fees_v1(&self.native_redemption_params_v33, |point| {
            if self.is_consensus_exiting.load(Ordering::Acquire) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "minimal Job fee restore interrupted"));
            }
            selected(point)
        })?;
        minimal_supplier::check(self, state, virtual_state, selected)?;
        self.check_gc2_retired_court_coins_v3(state, virtual_state.map(|v| &v.utxo_diff), selected)?;
        // Restore the selected point, not a later virtual spend. The same
        // check runs before pruning import, cold reopen and recovery install.
        kaspa_consensus_core::palw_positive_assignment_funds_v2::SelectedFundingV2::check_restored_custody_v2(
            state,
            |point| {
                if self.is_consensus_exiting.load(Ordering::Acquire) {
                    return Err(io::Error::new(io::ErrorKind::Interrupted, "Assignment funding restore interrupted"));
                }
                selected(point)
            },
            |row| self.check_selected_assignment_material_v2(state, row),
        )?;
        if self.palw_bond_params_v2.is_some() {
            let duty_gate = |daa| self.palw_audit_2026_09_23_at(daa) || self.palw_kernel_opv_fence().is_some();
            for (key, bond) in state.bonds_iter() {
                if self.is_consensus_exiting.load(Ordering::Acquire) {
                    return Err(io::Error::new(io::ErrorKind::Interrupted, "BMR1 restore interrupted"));
                }
                // A bond can secure pre-BMR1 duties or a first admission before
                // any purpose lot exists. The native lock still needs its UTXO.
                let genesis = self.palw_genesis_objects_v2.iter().any(|object| {
                    matches!(object, PalwConsensusObjectV2::BondRegistered { bond: registered, .. } if registered == key)
                });
                let locked = |daa| self.palw_v2_bond_is_locked(state, key, bond, daa, duty_gate(daa))
                    .map_err(|why| state_error(why.into_state_error_v1()));
                let backing = selected(&key.0)?;
                check_principal(
                    bond.collateral, palw_bond_burn_obligation_v2(bond), locked(tip.daa_score)?,
                    (!genesis).then_some(bond.payout_payload), backing.as_ref(), tip.daa_score,
                )?;
                if let Some(v) = virtual_state {
                    // A withdrawal may become valid between the selected
                    // point and the virtual accepting block.
                    check_virtual_exit(&key.0, &v.utxo_diff, || locked(v.daa_score))?;
                }
            }
        }

        // In particular, spent change may be legitimately absent. A DB
        // failure must not be used to satisfy an absence check.
        let mut read_error = None;
        let checked = state.check_moe3_maturity_utxos(self.genesis.hash, |point| {
            if read_error.is_some() { return None; }
            match selected(&point) {
                Ok(row) => row,
                Err(error) => { read_error = Some(error); None }
            }
        });
        if let Some(error) = read_error { return Err(error); }
        checked.map_err(state_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (TransactionOutpoint, Hash64, UtxoEntry) {
        let owner = Hash64::from_u64_word(1);
        let entry = UtxoEntry::new(100, p2pkh_mldsa87_spk(&owner.as_bytes()), 20, false);
        (TransactionOutpoint::new(Hash64::from_u64_word(2), 0), owner, entry)
    }

    #[test]
    fn supplier_source_holds_only_apply_to_the_same_import_generation() {
        use crate::pipeline::virtual_processor::processor::palw_historical_state_v1::{HistoryGenerationChanged, missing_history_v1};
        use kaspa_consensus_core::errors::consensus::HistoryReadV1 as H;
        let missing = || Err::<u64, _>(missing_history_v1("supplier child delta missing"));
        let changed = || Err(io::Error::new(io::ErrorKind::WouldBlock, HistoryGenerationChanged));
        let kind = |result: io::Result<u64>| VirtualStateProcessor::history_read_kind_v1(&result.unwrap_err());
        for observation in [Ok(7), missing(), Err(invalid("mixed supplier view"))] {
            assert_eq!(kind(finish_supplier_read(observation, false, changed)), H::GenerationChanged);
        }
        assert_eq!(kind(finish_supplier_read(missing(), false, || Ok(()))), H::Source);
        assert_eq!(kind(finish_supplier_read(missing(), true, || unreachable!())), H::Interrupted);
        assert_eq!(kind(finish_supplier_read(Err(io::ErrorKind::Interrupted.into()), false, || unreachable!())), H::Interrupted);
        assert_eq!(finish_supplier_read(Ok(7), false, || Ok(())).unwrap(), 7);
    }

    #[test]
    fn bmr1_restore_uses_gross_funding_and_preserves_retired_history() {
        let (_, owner, entry) = fixture();
        check_principal(60, 40, true, Some(owner), Some(&entry), 20).unwrap();
        check_principal(60, 30, true, Some(owner), Some(&entry), 20).unwrap();
        assert!(check_principal(60, 41, true, Some(owner), Some(&entry), 20).is_err());
        assert!(check_principal(u64::MAX, 1, false, None, None, 20).is_err());
        assert!(check_principal(0, 100, true, Some(owner), None, 20).is_err());
        check_principal(0, 100, false, Some(owner), None, 20).unwrap();
        assert!(check_principal(60, 40, true, Some(owner), Some(&entry), 19).is_err());
        assert!(check_principal(60, 40, true, Some(Hash64::from_u64_word(8)), Some(&entry), 20).is_err());
        let premine = UtxoEntry { is_coinbase: true, ..entry };
        assert!(check_principal(60, 40, true, Some(owner), Some(&premine), 20).is_err());
        check_principal(60, 40, true, None, Some(&premine), 20).unwrap();
    }

    #[test]
    fn bmr1_restore_distinguishes_virtual_exit_from_missing_or_corrupt_utxo() {
        let (point, _, entry) = fixture();
        let mut diff = UtxoDiff::default();
        diff.remove.insert(point, entry.clone());
        assert_eq!(selected_entry(&point, Some(&diff), |_| Ok(None)).unwrap().as_ref(), Some(&entry));
        assert!(check_virtual_exit(&point, &diff, || Ok(true)).is_err());
        check_virtual_exit(&point, &diff, || Ok(false)).unwrap();
        assert!(selected_entry(&point, Some(&diff), |_| Ok(Some(entry.clone()))).is_err());
        let failure = selected_entry(&point, Some(&diff), |_| Err(io::ErrorKind::WouldBlock.into())).unwrap_err();
        assert_eq!(failure.kind(), io::ErrorKind::WouldBlock);
        let reverse = diff.to_reversed();
        assert_eq!(selected_entry(&point, Some(&reverse), |_| Ok(Some(entry.clone()))).unwrap(), None);
        assert!(selected_entry(&point, Some(&reverse), |_| Ok(None)).is_err());
        assert_eq!(selected_entry(&point, None, |_| Ok(Some(entry.clone()))).unwrap(), Some(entry));
    }

    #[test]
    fn bmr1_restore_accepts_reorg_daa_replacement_without_new_principal() {
        let (point, _, entry) = fixture();
        let mut diff = UtxoDiff::default();
        let next = UtxoEntry { block_daa_score: 21, ..entry.clone() };
        diff.remove.insert(point, entry.clone());
        diff.add.insert(point, next.clone());
        check_virtual_exit(&point, &diff, || Ok(true)).unwrap();
        assert_eq!(selected_entry(&point, Some(&diff), |_| Ok(Some(next.clone()))).unwrap(), Some(entry));
        assert!(selected_entry(&point, Some(&diff), |_| Ok(Some(UtxoEntry { amount: 101, ..next.clone() }))).is_err());
        diff.add.insert(point, UtxoEntry { amount: 101, ..next });
        assert!(check_virtual_exit(&point, &diff, || Ok(false)).is_err());
    }
}
