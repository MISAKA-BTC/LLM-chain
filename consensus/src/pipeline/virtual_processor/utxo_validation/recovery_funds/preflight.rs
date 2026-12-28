//! Read-only §11.6 projection. An available input is never a fee receipt.
//! The direct journal requires carrier == accepting. A later DAG acceptance
//! needs its own authenticated, reversible operation before charging anything.
use super::*;
use kaspa_consensus_core::{
    config::{genesis::PALW_T12_GENESIS, params::PqEnforcementMode},
    network::NetworkType,
    pq_accounts::native::recovery_fee::{IsolatedCarrier, isolated_carrier},
};

fn enabled(params: &Params, daa: u64) -> bool {
    params.net.network_type == NetworkType::Devnet
        && params.genesis.hash != PALW_T12_GENESIS.hash
        && matches!(params.pq_enforcement, PqEnforcementMode::Consensus)
        && daa >= params.pq_activation_daa_score
        && params.native_pq_launch().is_some_and(|p| p.activation_daa <= daa && p.activation_daa != u64::MAX)
}

fn frame(tx: &Transaction) -> bool {
    isolated_carrier(tx).is_some_and(IsolatedCarrier::uses_v2_funds)
}

#[derive(Default)]
pub(in crate::pipeline::virtual_processor::utxo_validation) struct Checks {
    // Body indices, not txids. Sibling carriers may have identical txids.
    rows: SmallVec<[(usize, bool); 1]>,
}

impl Checks {
    fn collect(params: &Params, txs: &[Transaction], funds: &RecoveryFunds<'_>) -> Result<Self, NativeCoverageV1> {
        let mut checks = Self::default();
        for (i, tx) in txs.iter().enumerate().skip(1).filter(|(_, tx)| frame(tx)) {
            let available = match funds.inputs(params, tx, None) {
                Ok(()) => true,
                Err(TxRuleError::LocalNativeCapacityUnavailable(fault)) => return Err(fault),
                Err(_) => false,
            };
            checks.rows.push((i, available));
        }
        Ok(checks)
    }

    pub(in crate::pipeline::virtual_processor::utxo_validation) fn ordinary(&self, index: usize) -> bool {
        // Neither a refused payment nor a funded-but-unsigned transition
        // can use the normal selected-parent SkipScriptChecks optimization.
        self.rows.binary_search_by_key(&index, |row| row.0).is_err()
    }

    pub(in crate::pipeline::virtual_processor::utxo_validation) fn count(&self) -> usize {
        self.rows.len()
    }
}

// Private direct replay requests the projection synchronously on its own
// validation thread. No global cache, cross-thread handoff or UTXO admission.
// Dropping the scope also discards an interrupted or failed projection.
struct Capture {
    parent: BlockHash,
    accepting: BlockHash,
    index: usize,
    root: BlockHash,
    result: Option<std::io::Result<CheckedInputs>>,
}
std::thread_local! {
    static CAPTURE:std::cell::Cell<Option<Capture>>=const {std::cell::Cell::new(None)};
}
struct CaptureGuard;
impl Drop for CaptureGuard {
    fn drop(&mut self) {
        CAPTURE.with(|s| s.set(None));
    }
}

// Ordinary native verification refuses this carrier before parallel input
// validation. Check same-body collisions against the actual candidate too.
fn no_competing_input(txs: &[Transaction], index: usize) -> bool {
    let Some(payment) = txs.get(index) else { return false };
    let points: HashSet<_> = payment.inputs.iter().map(|i| i.previous_outpoint).collect();
    txs.iter().enumerate().filter(|(i, _)| *i != index).all(|(_, tx)| {
        tx.id() != payment.id()
            && tx.inputs.iter().all(|i| !points.contains(&i.previous_outpoint) && i.previous_outpoint.transaction_id != payment.id())
    })
}

impl CheckedInputs {
    pub(crate) fn capture(
        parent: BlockHash,
        accepting: BlockHash,
        index: usize,
        root: BlockHash,
        walk: impl FnOnce() -> std::io::Result<()>,
    ) -> std::io::Result<Self> {
        use std::io::ErrorKind;
        if index == 0 || parent == accepting {
            return Err(ErrorKind::InvalidData.into());
        }
        CAPTURE.with(|slot| {
            if let Some(active) = slot.take() {
                slot.set(Some(active));
                return Err(ErrorKind::WouldBlock.into());
            }
            let _guard = CaptureGuard;
            slot.set(Some(Capture { parent, accepting, index, root, result: None }));
            walk()?;
            slot.take().and_then(|c| c.result).unwrap_or_else(|| Err(ErrorKind::WouldBlock.into()))
        })
    }

    fn observe(
        params: &Params,
        funds: &RecoveryFunds<'_>,
        txs: &[Transaction],
        checks: &Checks,
        parent: BlockHash,
        accepting: BlockHash,
        root: impl Fn() -> BlockHash,
    ) {
        use std::io::ErrorKind;
        CAPTURE.with(|slot| {
            let Some(mut active) = slot.take() else { return };
            if active.accepting == accepting && active.parent == parent {
                active.result = Some(match checks.rows.as_slice() {
                    [(index, true)]
                        if *index == active.index
                            && active.result.is_none()
                            && root() == active.root
                            && no_competing_input(txs, *index) =>
                    {
                        funds.retain(params, &txs[*index], *index).map_err(|e| match e {
                            TxRuleError::LocalNativeCapacityUnavailable(_) | TxRuleError::MissingTxOutpoints => {
                                ErrorKind::WouldBlock.into()
                            }
                            _ => ErrorKind::InvalidData.into(),
                        })
                    }
                    _ => Err(ErrorKind::InvalidData.into()),
                });
            }
            slot.set(Some(active));
        })
    }
}

impl VirtualStateProcessor {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::pipeline::virtual_processor::utxo_validation) fn recovery_preflight(
        &self,
        ctx: &UtxoProcessingContext<'_>,
        parent: &impl UtxoView,
        bonds: &ActiveBondView,
        projected: Option<&ActiveBondView>,
        state: Option<&PalwChainStateV2>,
        header: Option<&Header>,
        carrier: BlockHash,
        daa: u64,
        txs: &[Transaction],
        rewards: &mut Option<market_exit::ExitGate>,
    ) -> Result<Checks, NativeCoverageV1> {
        let params = &self.native_redemption_params_v33;
        if !enabled(params, daa) || !txs.iter().skip(1).any(frame) {
            return Ok(Checks::default());
        }
        let missing = || NativeCoverageV1::unsupported::<Self>("isolated recovery preflight", "selected funding scope unavailable");
        let Some((selected, accepting, score)) = ctx.recovery_funding_point else {
            // A virtual or producer pass has no real accepting position.
            // Do not wait for a missing ledger or admit a standalone fee.
            return Ok(Checks { rows: txs.iter().enumerate().skip(1).filter(|(_, tx)| frame(tx)).map(|(i, _)| (i, false)).collect() });
        };
        if selected != ctx.selected_parent()
            || daa != score
            || state.is_none()
            || header.is_some_and(|h| h.hash != accepting || h.daa_score != daa || carrier != h.hash)
        {
            return Err(missing());
        }

        // Use the post-declaration view already borrowed by the merge walk.
        // Own-body checks also have to include every declaration in this body.
        let rebuilt;
        let dns = if let (None, Some(view)) = (header, projected) {
            view
        } else {
            let body = self.funding_body(selected)?;
            let order = self.funding_order(ctx, daa);
            rebuilt = self.declared_bonds(bonds, daa, &body, &order, if header.is_some() { txs } else { &[] })?;
            &rebuilt
        };
        if rewards.is_none()
            && let Some(policy) = params.palw_tx_profile_at(daa)
        {
            let coins = parent.compose(&ctx.mergeset_diff);
            if txs.iter().skip(1).filter(|tx| frame(tx)).flat_map(|tx| &tx.inputs).any(|input| {
                coins
                    .get(&input.previous_outpoint)
                    .is_some_and(|entry| entry.is_coinbase && params.palw_tx_profile_at(entry.block_daa_score).is_some())
            }) {
                let gc2 = params.isolated_gc2_profile().filter(|p| p.active_at(daa));
                *rewards = Some(market_exit::ExitGate::prepare(self, selected, state, gc2, policy.market.max_blocks)?);
            }
        }
        let funds = RecoveryFunds::from_prefix(ctx, accepting, daa, parent, dns, rewards.as_ref());
        let checks = Checks::collect(params, txs, &funds)?;
        if let Some(native) = state
            && header.is_some()
            && carrier == accepting
        {
            CheckedInputs::observe(params, &funds, txs, &checks, selected, accepting, || native.state_root());
        }
        trace!(
            "isolated recovery funding only: carrier={} accepting={} daa={} available={} total={}",
            carrier,
            accepting,
            daa,
            checks.rows.iter().filter(|r| r.1).count(),
            checks.count()
        );
        Ok(checks)
    }
}

#[cfg(test)]
pub(super) fn check_projection(params: &Params, tx: &Transaction, funds: &RecoveryFunds<'_>, expected: Option<bool>) {
    assert!(frame(tx));
    // Index zero is reserved for coinbase. Two identical frame ids must
    // stay separate even when a body spans multiple parallel windows.
    let mut ordinary = tx.clone();
    ordinary.inputs[0].signature_script.clear();
    let body = [ordinary.clone(), tx.clone(), ordinary, tx.clone()];
    let checks = Checks::collect(params, &body, funds);
    let Some(expected) = expected else {
        assert!(checks.is_err());
        return;
    };
    let checks = checks.unwrap();
    assert_eq!(&checks.rows[..], &[(1, expected), (3, expected)]);
    assert!(!checks.ordinary(1) && checks.ordinary(2) && !checks.ordinary(3));
}

#[test]
fn sparse_checks_keep_original_indices_across_rayon_windows() {
    let mut checks = Checks::default();
    checks.rows.extend([(1, true), (128, false), (129, true), (258, false)]);
    let tx = Transaction::new(0, vec![], vec![], 0, kaspa_consensus_core::subnets::SUBNETWORK_ID_NATIVE, 0, vec![]);
    let body = vec![tx; 260];
    let (rows, ()) = ordered_body(
        &body,
        |index, tx| checks.ordinary(index).then(|| ValidatedTransaction { tx, entries: vec![], calculated_fee: 0 }),
        || (),
        |_, _| {},
        |_, _| {},
    );
    assert_eq!(
        rows.iter().map(|(_, i)| *i).collect::<Vec<_>>(),
        (1..260u32).filter(|i| ![1, 128, 129, 258].contains(i)).collect::<Vec<_>>()
    );
}

#[test]
fn private_capture_never_reuses_a_missing_nested_or_failed_walk() {
    use std::io::ErrorKind;
    let h = BlockHash::from_u64_word;
    let capture = |f: fn() -> std::io::Result<()>| CheckedInputs::capture(h(1), h(2), 1, h(3), f).err().unwrap().kind();
    assert_eq!(capture(|| Ok(())), ErrorKind::WouldBlock);
    assert_eq!(
        capture(|| {
            let h = BlockHash::from_u64_word;
            assert!(matches!(CheckedInputs::capture(h(1),h(2),1,h(3),||panic!()),Err(e) if e.kind()==ErrorKind::WouldBlock));
            Err(ErrorKind::Interrupted.into())
        }),
        ErrorKind::Interrupted
    );
    assert_eq!(capture(|| Ok(())), ErrorKind::WouldBlock);
    assert!(CheckedInputs::capture(h(1), h(2), 0, h(3), || panic!()).is_err());
}

#[cfg(test)]
pub(super) fn check_retained(params: &Params, tx: &Transaction, funds: &RecoveryFunds<'_>) -> CheckedInputs {
    let Source::Current(live) = &funds.0 else { panic!() };
    let root = BlockHash::from_u64_word(77);
    let coinbase = Transaction::new(0, vec![], vec![], 0, kaspa_consensus_core::subnets::SUBNETWORK_ID_NATIVE, 0, vec![]);
    let body = [coinbase, tx.clone()];
    let checks = Checks::collect(params, &body, funds).unwrap();
    let capture = |repeats: usize, expected: BlockHash| {
        CheckedInputs::capture(live.parent, live.accepting, 1, expected, || {
            for _ in 0..repeats {
                CheckedInputs::observe(params, funds, &body, &checks, live.parent, live.accepting, || root);
            }
            Ok(())
        })
    };
    assert!(capture(2, root).is_err());
    assert!(capture(1, BlockHash::from_u64_word(78)).is_err());
    let mut conflict = tx.clone();
    conflict.inputs[0].previous_outpoint.transaction_id = BlockHash::from_u64_word(79);
    conflict.finalize();
    assert!(!no_competing_input(&[body[0].clone(), tx.clone(), conflict], 1));
    capture(1, root).unwrap()
}
