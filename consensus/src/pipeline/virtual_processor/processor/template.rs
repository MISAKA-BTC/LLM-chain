//! **`VirtualStateProcessor`: template methods** — moved out of `processor.rs` (2026-10-13, a behaviour-preserving split: the methods are the same; each keeps the reach it had).

use super::*;

mod common_role;
mod elected_key;
mod role_release;
mod schedule_publication;
mod g14_packet;
mod market_window;
mod paid_room;
#[cfg(test)]
mod service_filter_tests;
mod work_packet;

/// Kept in candidate order only for this validation pass. Each alternative
/// selector and each refill gets its own freshly checked rows.
pub(super) struct TemplateAdmission {
    fee: u64,
    funded_buy: bool,
    supplier: Option<Box<minimal_supplier::Leg>>,
}

/// Applies only to local selection. The accepted-order fold authenticates
/// the actual carrier independently, including on replay of remote blocks.
fn defer_book_order(tx: &Transaction, annex: bool, exec_tx: bool) -> bool {
    annex && !exec_tx
        && tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        && tx.payload.starts_with(kaspa_consensus_core::palw_state_v2::moe3_order::batch::TAG)
}

/// Selection has ended. A local deferral must leave the mempool alone and
/// preserve the exact fee order of every remaining transaction.
pub(super) fn defer_packet_rows(txs: &mut Vec<Transaction>, fees: &mut Vec<u64>, defer: impl Fn(&Transaction) -> bool) {
    assert_eq!(fees.len(), txs.len(), "template fee follows selected transaction");
    let mut index = 0;
    let mut retained = 0;
    txs.retain(|tx| {
        let keep = !defer(tx);
        if keep {
            fees[retained] = fees[index];
            retained += 1;
        }
        index += 1;
        keep
    });
    fees.truncate(retained);
}

/// Drop only losing service carriers before charging the remaining background.
/// A single winning ID needs no pass over the body. Keep the original ID-based
/// semantics even if a selector supplies repeated IDs.
fn defer_service_rows(
    txs: &mut Vec<Transaction>,
    fees: &mut Vec<u64>,
    candidates: &std::collections::BTreeSet<kaspa_consensus_core::tx::TransactionId>,
    winner: Option<kaspa_consensus_core::tx::TransactionId>,
) {
    if candidates.is_empty() || (candidates.len() == 1 && candidates.first().copied() == winner) {
        return;
    }
    defer_packet_rows(txs, fees, |tx| Some(tx.id()) != winner && candidates.contains(&tx.id()));
}

pub(super) fn template_parent_fault_v1(why: PalwWeighFaultV2) -> RuleError {
    use kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1 as F;
    RuleError::LocalNativeStateContextUnavailable(match why {
        PalwWeighFaultV2::NoOpinion => F::HistoryUnavailable,
        PalwWeighFaultV2::StoreUnreadable => F::StoreUnreadable,
        PalwWeighFaultV2::NativeCapacityUnavailable => F::CapacityUnavailable,
    })
}

// The shared selector also prepares unsigned transactions for a permit
// holder. Only the final BASE/heartbeat template waits for recovery. A
// market EXEC will be restamped by exec_lane_adapt_block_template, with its
// own signed slot and clock floor. Never apply this to a generic template.
fn base_recovery_stamp<E>(
    proposed: u64, base: bool, market_1: bool, exec_tx: bool, floor: impl FnOnce() -> Result<u64, E>,
) -> Result<u64, E> {
    if base && !(market_1 && exec_tx) {
        Ok(proposed.max(floor()?))
    } else {
        Ok(proposed)
    }
}

impl VirtualStateProcessor {
    pub(super) fn check_prefix_template(&self, daa: u64) -> Result<(), RuleError> {
        if let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile() {
            profile.check_local_prefix_candidate(daa, false)?;
        }
        Ok(())
    }

    fn template_declared_algo(&self, daa: u64) -> u8 {
        kaspa_consensus_core::pow_layer0::required_algo_id_for_mode(
            self.palw_required_algo_id,
            self.pow_palw_ollama_activation.is_active(daa),
            self.pow_palw_activation.is_active(daa),
            self.pow_blake2b_sha3_activation.is_active(daa),
        )
    }

    /// A template with no transactions still crosses the bootstrap boundary.
    /// Resolve its OWN selected-parent context before a selector can evict any
    /// carrier, and on the alternate prebuilt-transaction entry as well. Local
    /// history/store/capacity refusal is never a transaction or peer verdict.
    pub(super) fn palw_source_bootstrap_template_preflight_v1(
        &self,
        virtual_state: &VirtualState,
        prepared: &super::template_parent_snapshot_v1::PreparedTemplateParentV1,
    ) -> Result<(), RuleError> {
        use kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1 as Fault;
        let Some(fence) = self.palw_selected_source_bootstrap_v1.as_ref().filter(|f| {
            f.at != kaspa_consensus_core::config::params::ForkActivation::never()
                && f.at.is_active(virtual_state.daa_score)
                && virtual_state.daa_score > f.policy.freeze_cutoff_daa
        }) else {
            return Ok(());
        };
        let parent = virtual_state.ghostdag_data.selected_parent;
        prepared.checked.map_err(|why| {
            RuleError::LocalNativeStateContextUnavailable(match why {
                // This legacy snapshot API retains the resource classification
                // but has no exact Coverage to attach; do not fabricate one.
                PalwWeighFaultV2::NativeCapacityUnavailable => Fault::CapacityUnavailable,
                PalwWeighFaultV2::NoOpinion => Fault::HistoryUnavailable,
                PalwWeighFaultV2::StoreUnreadable => Fault::StoreUnreadable,
            })
        })?;
        let state = &prepared.state.as_ref().ok_or(RuleError::LocalNativeStateContextUnavailable(Fault::HistoryUnavailable))?.1;
        let own =
            self.palw_source_bootstrap_own_context_v1(state, parent, virtual_state.daa_score, &fence.policy).map_err(
                |why| match why {
                    Fault::Capacity(coverage) => RuleError::LocalNativeCapacityUnavailable(coverage),
                    other => RuleError::LocalNativeStateContextUnavailable(other),
                },
            )?;
        if own.is_none() {
            return Err(RuleError::LocalNativeStateContextUnavailable(Fault::HistoryUnavailable));
        }
        Ok(())
    }

    pub(super) fn native_carriage_for_template_snapshot_v22(
        &self,
        virtual_state: &VirtualState,
        prepared: &super::template_parent_snapshot_v1::PreparedTemplateParentV1,
    ) -> Option<kaspa_consensus_core::palw_native_carrier_index_v22::NativeCarriageSnapshotV22> {
        let extras = self.palw_kernel_route_extras_at(virtual_state.daa_score)?;
        let mass = extras.native_carriage_mass?;
        let service = extras.native_carriage_service?;
        let queue = extras.native_final.as_ref().map(|f| f.policy.queue_policy.clone());
        let parent = virtual_state.ghostdag_data.selected_parent;
        let parent_daa = self.headers_store.get_daa_score(parent).ok()?;
        let (at, state) = prepared.state.as_ref()?;
        if *at != parent {
            return None;
        }
        let snapshot = kaspa_consensus_core::palw_native_carrier_index_v22::NativeCarriageSnapshotV22::from_consumer_state(
            virtual_state.daa_score,
            parent_daa,
            Arc::clone(state),
            mass,
            service,
        )
        .ok()?;
        match queue {
            Some(policy) => snapshot.with_queue_policy_v30(policy).ok(),
            None => Some(snapshot),
        }
    }

    pub fn native_carriage_snapshot_v22(
        &self,
    ) -> Option<kaspa_consensus_core::palw_native_carrier_index_v22::NativeCarriageSnapshotV22> {
        let state = self.virtual_stores.read().state.get().ok()?;
        let extras = self.palw_kernel_route_extras_at(state.daa_score)?;
        extras.native_carriage_mass?;
        extras.native_carriage_service?;
        let pruning = self.template_parent_pruning_guard_v1();
        let prepared = self.prepare_template_parent_v1(&state).ok()?;
        let current = self.virtual_stores.read().state.get().ok()?;
        if !Arc::ptr_eq(&state, &current) || self.check_prepared_template_parent_v1(&prepared).is_err() {
            return None;
        }
        drop(pruning);
        self.native_carriage_for_template_snapshot_v22(&state, &prepared)
    }

    pub(super) fn validate_block_template_transactions_in_parallel<V: UtxoView + Sync>(
        &self,
        txs: &[Transaction],
        virtual_state: &VirtualState,
        utxo_view: &V,
    ) -> Vec<TxResult<TemplateAdmission>> {
        self.thread_pool
            .install(|| txs.par_iter().map(|tx| self.validate_block_template_transaction(tx, virtual_state, &utxo_view)).collect())
    }

    pub(super) fn validate_block_template_transaction(
        &self,
        tx: &Transaction,
        virtual_state: &VirtualState,
        utxo_view: &impl UtxoView,
    ) -> TxResult<TemplateAdmission> {
        // No need to validate the transaction in isolation since we rely on the mining manager to submit transactions
        // which were previously validated through `validate_mempool_transaction_and_populate`, hence we only perform
        // in-context validations
        self.transaction_validator.validate_tx_in_header_context_with_args(
            tx,
            virtual_state.daa_score,
            virtual_state.past_median_time,
        )?;
        // **The 2026-09-23 Position route matrix, P-B3, at the template** (the review's MEDIUM
        // point): the mempool asked the lifecycle gate when the carrier entered, and the class can
        // regress between that and this template (Held tracks load and panel drawability). Asked
        // again here, a refused carrier is `InvalidInBlockTemplate` — the mining manager evicts it —
        // rather than mined into a fold that drops it. Node-local like the mempool check: a block
        // another node mines is judged by the fold alone. `None` below the audit fence (testnet-11).
        let funded_buy = self.palw_mempool_market_refusal(tx, virtual_state.daa_score, utxo_view)
            .map_err(kaspa_consensus_core::errors::tx::TxRuleError::PalwModelMarketNotEligible)?;
        // **MSK-26A: never lead a template with a DNS slashing/precommit evidence that is not genuine
        // at the tip** — the mining manager evicts it (P-B3 pattern). Node policy, not a block rule.
        if let Some(refusal) = self.palw_slashing_evidence_mempool_refusal(tx, virtual_state.daa_score) {
            return Err(kaspa_consensus_core::errors::tx::TxRuleError::PalwSlashingEvidenceNotGenuine(refusal));
        }
        use kaspa_consensus_core::errors::tx::TxRuleError;
        let daa = virtual_state.daa_score;
        let bond_gate = self.palw_mempool_bond_gate(daa).map_err(PalwLocalTransitionFaultV1::into_tx_rule_error_v1)?;
        if let Some(gate) = bond_gate.as_ref() {
            let profile = self.native_redemption_params_v33.isolated_gc2_profile_at(daa);
            let parent = if profile.is_some() {
                self.gc2_virtual_ledger_tip_v1(virtual_state).map_err(TxRuleError::LocalNativeCapacityUnavailable)?
            } else {
                virtual_state.ghostdag_data.selected_parent
            };
            gate.check_ledger_tip_v2(parent)?;
            if profile.is_some_and(|p| p.manifest().version == 2) {
                self.check_gc2_relay_lock(tx, utxo_view, virtual_state.ghostdag_data.blue_score, daa, parent, gate)?;
            }
        }
        let source = bond_gate.as_ref().and_then(|gate| gate.case_source_parent.as_ref()).map(|(parent, state)| (*parent, &***state));
        self.reserve_local_assignment_auth_v2(tx, daa, source)?;
        let registry = self.native_registry(daa, source.map(|(_, state)| state)).map_err(TxRuleError::LocalNativeCapacityUnavailable)?;
        let ValidatedTransaction { calculated_fee, entries, .. } =
            // `None`: mempool/template single-tx context, not mergeset acceptance (bond spend-gate inert here).
            self.validate_native_input_context(tx, utxo_view, virtual_state.daa_score, registry, TxValidationFlags::Full, None)?;
        // Untagged escrow spends can predate activation in the mempool.
        // Reuse the just-verified inputs. Tagged requests are checked against
        // the protected publication outside the virtual UTXO guard.
        if let Some(profile) = self.native_redemption_params_v33.palw_tx_profile_at(virtual_state.daa_score)
            && market_window::unmarked_escrow_spend(&profile, tx, &entries)
        {
            return Err(kaspa_consensus_core::errors::tx::TxRuleError::PalwModelMarketNotEligible(
                "external escrow requires an authorized market request".into(),
            ));
        }
        if let Some(gate) = bond_gate.as_ref()
            && gate.escrow.touches_lock_v2(tx)
        {
            self.check_local_escrow_v2(
                tx,
                entries.iter(),
                utxo_view,
                daa,
                &gate.escrow,
                source,
                super::super::utxo_validation::palw_bond_burn_owed(tx, &gate.burns),
            )?;
        }
        // **ADR-0152 H-1 at the template** (P2-9 review, finding 5): the tip moves after admission —
        // the first accusation of a claim opens its session and every other one becomes a drop — so
        // the gate is asked again here, and a refused carrier is `InvalidInBlockTemplate`: the mining
        // manager evicts it rather than leading a template with it. `None` below R-core+.
        if let Some(refusal) = self.palw_mempool_h1_carrier_refusal(tx, virtual_state.daa_score) {
            return Err(kaspa_consensus_core::errors::tx::TxRuleError::PalwH1CarrierRefused(refusal));
        }
        if let Some(refusal) = self.palw_mempool_kernel_route_refusal(tx, virtual_state.daa_score) {
            return Err(kaspa_consensus_core::errors::tx::TxRuleError::PalwKernelRouteRefused(refusal));
        }
        let supplier = self.checked_supplier_leg(tx, daa, source, entries.first(), utxo_view)?.map(Box::new);
        Ok(TemplateAdmission { fee: calculated_fee, funded_buy, supplier })
    }

    pub(super) fn latest_ready_epoch_for_template_snapshot(&self, virtual_state: &VirtualState) -> Option<u64> {
        let dns_params = self.dns_params.as_ref()?;
        ready_epoch_from_tip_blue_score(
            virtual_state.ghostdag_data.blue_score,
            dns_params.attestation_epoch_length_blue_score,
            dns_params.attestation_lag_blue_score,
        )
    }

    pub fn build_block_template(
        &self,
        miner_data: MinerData,
        tx_selector: Box<dyn TemplateTransactionSelector>,
        build_mode: TemplateBuildMode,
        // kaspa-pq EVM Lane v0.4 (§15 step 6 / §16): the node's own payload
        // candidates + declared EVM coinbase. Assembled into the template
        // payload by `evm_template_fields`; ignored pre-activation.
        evm_template_data: kaspa_consensus_core::evm::EvmTemplateData,
    ) -> Result<BlockTemplate, RuleError> {
        self.build_block_template_with_selector_provider(miner_data, build_mode, evm_template_data, None, move |_, _| Ok(tx_selector))
    }

    pub fn build_block_template_with_selector_factory(
        &self,
        miner_data: MinerData,
        tx_selector_factory: &dyn TemplateTransactionSelectorFactory,
        build_mode: TemplateBuildMode,
        evm_template_data: kaspa_consensus_core::evm::EvmTemplateData,
    ) -> Result<BlockTemplate, RuleError> {
        self.build_block_template_with_selector_provider(miner_data, build_mode, evm_template_data, Some(tx_selector_factory), |latest_ready_epoch, native| {
            tx_selector_factory.try_build_selector_with_native_carriage(latest_ready_epoch, native)
        })
    }

    /// **ADR-0060 Decision 1: adapt a standard template into the heartbeat lane's shape.**
    ///
    /// The mining manager's template is the bonded attempt lane's — algo-6, the global bits, a
    /// full-subsidy coinbase, a `palw_commitment` the caller was going to fill. A heartbeat
    /// block differs in exactly the lane facts, and in nothing else: the algo id, the lane's own
    /// bits (the same window arithmetic validation runs), an EMPTY commitment (there is no
    /// attempt — that is the lane), and a coinbase payload declaring ZERO subsidy (Decision 1.4;
    /// the merkle root moves with it). The transactions, parents, pruning point, reward
    /// outputs, EVM fields and the committed parent state root all stand — a heartbeat block is
    /// an ordinary block in every other respect, which is the point: bond registrations ride it.
    ///
    /// Returns the template plus the EARLIEST timestamp (ms) the slot rule admits. When that is
    /// in the future the caller must wait and rebuild — a block ground early is refused with
    /// `HeartbeatTooEarly` by every validating node. The lane facts are computed from the
    /// CURRENT virtual POV; if the virtual moves between this call and submission the block is
    /// refused and the caller simply rebuilds, the same staleness contract every template has.
    pub fn heartbeat_adapt_block_template(&self, mut template: BlockTemplate) -> Result<(BlockTemplate, u64), RuleError> {
        use kaspa_consensus_core::palw_heartbeat_v1 as hb;
        let virtual_state = self.virtual_stores.read().state.get().unwrap();
        self.check_prefix_template(virtual_state.daa_score.max(template.block.header.daa_score))?;
        // **Refuse when the lane is not open, rather than hand back a block every peer rejects.**
        //
        // This is a public API. The daemon gates the miner on the same fence, but a caller that
        // did not would otherwise get a well-formed algo-8 template, grind it, submit it, and be
        // told `UnknownPowAlgoId` — work burned against a rule this node could answer before the
        // first hash. Answering with the validator's own error keeps the two sides saying one
        // thing.
        if !self.palw_heartbeat_lane.is_some_and(|fence| fence.is_active(virtual_state.daa_score)) {
            return Err(RuleError::UnknownPowAlgoId(hb::PALW_HEARTBEAT_ALGO_ID));
        }
        // **The SAME one-block-deep question validation asks** (ADR-0066 Decision 2): the selected
        // parent's timestamp and lane, and nothing else. Construction and validation must read one
        // answer or the template refuses itself — and the old shared answer was a chain walk that
        // terminated on a node-local fact, so a pruned node and an archival one built templates
        // the other rejected.
        let parent = self
            .headers_store
            .get_header(virtual_state.ghostdag_data.selected_parent)
            .map_err(|_| RuleError::MissingParents(vec![virtual_state.ghostdag_data.selected_parent]))?;
        // The slot: at or after the selected parent's timestamp plus the interval its lane sets —
        // through the SAME function `pre_pow_validation` calls, with the same two fence answers.
        // ADR-0138 §3c changed that interval, and a template built on the old one would be refused
        // by the node that built it: past the anchor clock validation grants the recovery cadence
        // where the parent paces no clock, while the old call still stamped the nominal hour, which
        // the future-drift rule then rejects outright.
        // **ADR-0142: past `palw_clock_cursor` the slot RULE retires — and the slot does not.**
        //
        // The selected-parent rule is gone, but a beat still earns the chain a DAA only at or past
        // the cursor, and this used to answer `earliest = now` regardless. The miner took that at
        // its word and ground a beat the moment one slot was taken: measured on the live and
        // private t12, 74% of blocks were heartbeats and 11% of beats got a tick, each of the other
        // 89% adding a blue score and a relay for nothing. So `earliest` is the cursor's next
        // slot, read from the SAME decision the DAA score is computed from (`DaaWindow::clock`,
        // i.e. `palw_clock_step_v1`) for THIS template's own parents — not the virtual's, which may
        // have moved since the template was built.
        let clock_cursor_governs = self.palw_clock_cursor.is_some_and(|fence| fence.is_active(virtual_state.daa_score));
        let anchor_clock_active = self.palw_anchor_clock.is_some_and(|fence| fence.is_active(virtual_state.daa_score));
        let parent_advances_daa = crate::processes::difficulty::palw_lane_advances_daa_v1(
            parent.pow_algo_id,
            parent.daa_score,
            self.palw_anchor_clock,
            self.palw_single_lottery,
            self.palw_receipt_rows_unpriced,
        );
        let earliest = if clock_cursor_governs {
            // Past the cursor: the template's own timestamp, or the next slot if that is later — the
            // shape the slot rule's answer always had (`Ok` → the template's time, `Err` → the
            // boundary), so a caller that waits for `earliest` waits for exactly the slot.
            let slot = self.palw_clock_step_for_parents(template.block.header.direct_parents())?.next_slot_ms();
            template.block.header.timestamp.max(slot.unwrap_or(0))
        } else {
            match hb::check_heartbeat_slot_v2(
                parent.timestamp,
                parent.pow_algo_id,
                anchor_clock_active,
                parent_advances_daa,
                template.block.header.timestamp,
            ) {
                Ok(()) => template.block.header.timestamp,
                Err(early) => early.last_heartbeat_timestamp.saturating_add(early.interval_ms),
            }
        };
        let earliest = earliest.max(self.tx_template_recovery_floor(template.selected_parent_hash, template.block.header.daa_score)?);
        let built_at = template.block.header.timestamp;
        template.block.header.timestamp = built_at.max(earliest);
        // **A stamp the builder did not execute against is a commitment for another block.** On an
        // EVM-active network the builder ran the lane against ITS timestamp; stamped later, the
        // beat carried the old `evm_commitment_root` and every node disqualified it from the chain
        // — the node's own beat, on testnet-12, whose lane is active from DAA 0 in every default
        // `kaspad` build. Found while diagnosing the 2026-09-24 merge battery: H1 began stamping
        // beats for the cursor's slot, and before it this path never moved a testnet-12 stamp.
        if template.block.header.timestamp != built_at {
            self.heartbeat_recommit_evm_for_stamp(&mut template, built_at)?;
        }
        template.block.header.pow_algo_id = hb::PALW_HEARTBEAT_ALGO_ID;
        template.block.header.palw_commitment = vec![];
        // **`bits` are left exactly as the global calculation set them** (ADR-0066 Decision 1).
        // This line used to overwrite them with the lane's own retarget, which is the write that
        // fed the lane's price into the global difficulty window and made a heartbeat-only chain
        // unrecoverable. The lane's price is a constant in `StateLayer0::new` now, and the header
        // this template produces is an ordinary difficulty row.
        // Decision 1.4: the declared subsidy is what descendants read into the reward fan-out —
        // zero is what makes the lane fee-only and the ADR-0059 supply exact.
        let blue_score = template.block.header.blue_score;
        // **RFC-0008 v2: a heartbeat covers the lane the template's state already accepted.** The anchor trailer rides the template's
        // coinbase (the virtual accepted the covered EXEC blocks, so the block built on it must say which heads it covers); the
        // re-serialisation below keeps it, or the beat would commit a UTXO state for blocks it does not name. Read only past the fence:
        // below it (and where it is not armed) the miner data is exactly the template's, a trailer in a miner's tag being its bytes.
        let exec_v2 = self.palw_exec_v2_active_at(template.block.header.daa_score);
        let mut preview = Default::default();
        self.set_tb1_heartbeat_marker(&mut template, &virtual_state, &mut preview)?;
        if template.miner_data.extra_data.is_empty()
            && let Some(policy) = self.exec_schedule_policy_at(template.block.header.daa_score)
            && !self.tb1_role_occupies_marker(&template)
        {
            // Publishing is optional. Missing quorum, retained evidence or a ready plan
            // defers this marker while the native heartbeat and Court clock advance.
            match self.schedule_certificate_template_marker(&template, &virtual_state, &policy, preview) {
                Ok(Some(marker)) => template.miner_data.extra_data.extend_from_slice(&marker),
                Ok(None) => (),
                Err(reason) => kaspa_core::debug!("SCHEDULE publication deferred at {}: {reason}", template.selected_parent_hash),
            }
        }
        template.reserve_current_coinbase_change_v2().map_err(RuleError::LocalNativeCapacityUnavailable)?;
        let coinbase = &mut template.block.transactions[0];
        let miner_data = match kaspa_consensus_core::palw_exec_v2_anchor::palw_exec_v2_anchor_split(&coinbase.payload)
            .ok()
            .filter(|_| exec_v2)
            .and_then(|(_, anchor)| anchor)
            .and_then(|anchor| {
                kaspa_consensus_core::palw_exec_v2_anchor::palw_exec_v2_anchor_append(&template.miner_data.extra_data, &anchor).ok()
            }) {
            Some(extra) => MinerData::new(template.miner_data.script_public_key.clone(), extra),
            None => template.miner_data.clone(),
        };
        let zeroed = kaspa_consensus_core::coinbase::CoinbaseData { blue_score, subsidy: 0, miner_data };
        coinbase.payload = self.coinbase_manager.serialize_coinbase_payload(&zeroed).map_err(|why| match why {
            kaspa_consensus_core::errors::coinbase::CoinbaseError::LocalNativeCapacityUnavailable(why) => {
                RuleError::LocalNativeCapacityUnavailable(why)
            }
            why => RuleError::BadCoinbasePayload(why),
        })?;
        coinbase.finalize();
        template.block.header.hash_merkle_root = calc_hash_merkle_root(template.block.transactions.iter());
        template.block.header.finalize();
        if self.native_redemption_params_v33.isolated_gc2_profile_at(template.block.header.daa_score).is_some()
            || self.native_redemption_params_v33.isolated_maturity_rules_at(template.block.header.daa_score).is_some()
        {
            // This lane has no PALW own work by definition. Nonce PoW remains
            // the miner's next step; the full projection publishes no state.
            template = self.finalize_maturity_signed_template_v1(template, &mut |header| {
                debug_assert_eq!(header.pow_algo_id, hb::PALW_HEARTBEAT_ALGO_ID);
                debug_assert!(header.palw_commitment.is_empty());
            })?;
        }
        Ok((template, earliest))
    }

    /// The wall clock the template builder reads. Production: `unix_now()`, always. A test may substitute a simulated clock
    /// (`template_clock`); there is no way to do so in a non-test build.
    pub(super) fn template_now(&self) -> u64 {
        #[cfg(test)]
        {
            let simulated = self.template_clock.load(std::sync::atomic::Ordering::Relaxed);
            if simulated != 0 {
                return simulated;
            }
        }
        unix_now()
    }

    /// **ADR-0125: re-shape a standard template into a round block.**
    ///
    /// The mining manager's template carries transactions selected against the virtual UTXO state;
    /// a round block keeps them and changes everything the lane decides:
    ///
    /// * **parents** — the round tips whose round is older than this one and whose anchor lies on
    ///   the sink's selected chain up to the sink's selected parent, newest round first, while the
    ///   mergeset stays inside the lane's rule and the parent limit; plus that anchor itself when no
    ///   chosen tip already hangs from it (naming it beside such a tip would name an ancestor of a
    ///   parent). With no tip to extend, the anchor alone;
    /// * **GHOSTDAG, DAA score, bits, median time and pruning point** — recomputed for those
    ///   parents, exactly as the header stage will;
    /// * **timestamp** — the start of the round, or one past the median time if that is later; a
    ///   round the median time has already passed is refused;
    /// * **algo 10**, an empty `palw_commitment` (the caller signs after solving), zero state and
    ///   overlay roots, an empty EVM payload, and a coinbase declaring zero subsidy to `payout` with
    ///   no outputs — a round block is never a chain block, so nothing reads the roots or outputs.
    pub fn round_adapt_block_template(
        &self,
        template: BlockTemplate,
        round: u64,
        payout: kaspa_consensus_core::tx::ScriptPublicKey,
    ) -> Result<BlockTemplate, RuleError> {
        self.exec_lane_adapt_block_template(template, Some(round), payout)
    }

    pub(super) fn build_block_template_with_selector_provider<F>(
        &self,
        miner_data: MinerData,
        build_mode: TemplateBuildMode,
        evm_template_data: kaspa_consensus_core::evm::EvmTemplateData,
        selector_factory: Option<&dyn TemplateTransactionSelectorFactory>,
        tx_selector_provider: F,
    ) -> Result<BlockTemplate, RuleError>
    where
        F: FnOnce(
            Option<u64>,
            Option<kaspa_consensus_core::palw_native_carrier_index_v22::NativeCarriageSnapshotV22>,
        ) -> Result<Box<dyn TemplateTransactionSelector>, RuleError>,
    {
        //
        // TODO (relaxed): additional tests
        //

        // Sample the local cut once. Never consult a producer clock on
        // the block acceptance path or grant an extra refill after expiry.
        let exec_tx = selector_factory.is_some_and(|factory| factory.is_exec_tx_template());
        let exec_deadline = selector_factory.and_then(|factory| factory.realtime_exec_deadline());
        let check_budget = |drops: &[kaspa_consensus_core::block::AttestationTemplateDrop]| {
            if exec_deadline.is_some_and(|end| std::time::Instant::now() >= end) {
                return Err(RuleError::LocalExecTemplateExpired.with_attestation_template_drops(drops));
            }
            Ok(())
        };
        check_budget(&[])?;
        // Capture owned state, then warm WITHOUT a virtual/PALW store guard.
        let pruning = self.template_parent_pruning_guard_v1();
        let warm_virtual = self.virtual_stores.read().state.get().unwrap();
        self.check_prefix_template(warm_virtual.daa_score)?;
        let prepared = self.prepare_template_parent_v1(&warm_virtual).map_err(template_parent_fault_v1)?;
        drop(pruning);
        check_budget(&[])?;
        self.check_t12_pq_preview_parent(
            warm_virtual.daa_score,
            prepared.state.as_ref().filter(|_| prepared.checked.is_ok()).map(|(hash, state)| (*hash, &***state)),
        ).map_err(PalwLocalTransitionFaultV1::into_rule_error_v1)?;
        self.palw_source_bootstrap_template_preflight_v1(&warm_virtual, &prepared)?;
        let (auth_prefix, permits) = self.template_auth_prefix(
            &warm_virtual, prepared.state.as_ref().filter(|_| prepared.checked.is_ok()).map(|(hash, state)| (*hash, &***state)),
        )?;
        // Historical native state restoration is forbidden under virtual_read.
        // Warm only bounded registered slot contexts; full Original verification
        // still consumes the selector's one shared 32-check budget below.
        check_budget(&[])?;
        let mut warmed_rows = None;
        let gc2_original_contexts = if self.native_redemption_params_v33.isolated_gc2_profile_at(warm_virtual.daa_score).is_some() {
            let parent = self.gc2_template_security_parent(&warm_virtual).map_err(RuleError::LocalNativeCapacityUnavailable)?;
            // Keep the same candidate IDs for warm-up and review, even if
            // another winner arrives while the anchor is being restored.
            let rows = warmed_rows.insert(selector_factory.map(|factory| factory.funded_original_candidates()).unwrap_or_default());
            check_budget(&[])?;
            match prepared.state.as_ref() {
                Some((_, state)) => Some(self.gc2_warm_original_contexts_v1(state, parent, rows.iter().map(|tx| tx.as_ref()))
                    .map_err(RuleError::LocalNativeCapacityUnavailable)?),
                None => None,
            }
        } else { None };
        // Resolve the selected ancestry once, outside virtual_read. A
        // missing view defers only fresh offers, including selector refills.
        check_budget(&[])?;
        let hold_new_job = {
            use kaspa_consensus_core::palw_tb1::common_role::handover::generation::key_intake;
            let params = &self.native_redemption_params_v33;
            let daa = warm_virtual.daa_score;
            key_intake::enabled(params, daa)
                && (prepared.checked.is_err() || prepared.state.as_ref().is_none_or(|(tip, state)| {
                    warm_virtual.ghostdag_data.selected_parent != *tip
                        || state.last_point().is_none_or(|point| point.block != *tip)
                        || !matches!(state.fast_job_shared_capacity_hold(params, daa), Ok(None))
                        || !matches!(self.with_carrier_history(state, |history|
                            key_intake::protected_at(params, state, history, daa)), Ok(None))
                }))
        };
        // KEY06 may reopen a historical derivation. Resolve only the elected
        // origin here, before the virtual read guard. The same Arc and
        // prepared parent are checked again before any result is used.
        let role_marker_free = exec_deadline.is_none()
            && kaspa_consensus_core::palw_tb1::common_role::funded::marker_available(&miner_data.extra_data);
        let elected_keys = if let Some(factory) = selector_factory
            && prepared.checked.is_ok()
            && role_marker_free
            && let Some((tip, state)) = prepared.state.as_ref()
            && warm_virtual.ghostdag_data.selected_parent == *tip
        {
            self.warm_elected_keys(factory, state, *tip, warm_virtual.daa_score,
                warm_virtual.ghostdag_data.blue_score, auth_prefix.clone())
        } else {
            Vec::new()
        };
        check_budget(&[])?;
        let mut provisional_market = self.market_template_window_until_v1(&warm_virtual, exec_deadline);
        check_budget(&[])?;
        let pruning = self.template_parent_pruning_guard_v1();
        self.seed_template_sink_reader_v1(&warm_virtual, &prepared).map_err(template_parent_fault_v1)?;
        // Pin the paid-action scan to the same immutable virtual generation
        // as selection. Do not read historical stores under virtual_read.
        check_budget(&[])?;
        let release_window = prepared.state.as_ref().filter(|_| prepared.checked.is_ok()).and_then(|(tip, state)| {
            let daa = warm_virtual.daa_score;
            let params = &self.native_redemption_params_v33;
            if !params.palw_tb1_common_roles_active_at(daa) || warm_virtual.ghostdag_data.selected_parent != *tip {
                return None;
            }
            self.with_carrier_history(state, |history| {
                role_release::Window::selected(
                    params,
                    state,
                    history,
                    *tip,
                    warm_virtual.ghostdag_data.blue_score,
                    daa,
                    &warm_virtual.accepted_tx_ids,
                )
            })
        });
        check_budget(&[])?;
        let freeze_window = prepared.state.as_ref().filter(|_| prepared.checked.is_ok()).and_then(|(tip, state)| {
            let daa = warm_virtual.daa_score;
            if !self.native_redemption_params_v33.palw_tb1_common_roles_active_at(daa)
                || warm_virtual.ghostdag_data.selected_parent != *tip {
                return None;
            }
            self.with_carrier_history(state, |history| {
                common_role::FreezeWindow::selected(&self.native_redemption_params_v33, state, *tip, warm_virtual.ghostdag_data.blue_score, daa, history)
            })
        });
        check_budget(&[])?;
        let selected_joint = prepared.state.as_ref().filter(|_| prepared.checked.is_ok()).and_then(|(tip,state)| {
            use kaspa_consensus_core::palw_tb1::{common_role::handover::generation::edge_contract::anchor::observed_joint,
                vss_public::joint_fee};
            let params=&self.native_redemption_params_v33;
            let daa=warm_virtual.daa_score;
            if params.palw_tb1_generation?.edge_commitments.is_none() || !params.palw_tb1_common_roles_active_at(daa)
                || warm_virtual.parents.as_slice()!=[*tip] {return None;}
            let joint=self.with_carrier_history(state, |history|observed_joint::at_parent(params,state,history,*tip,
                warm_virtual.ghostdag_data.blue_score,daa)).ok()?;
            let digest=joint.commitment();
            joint_fee::edge_unpaid(*tip,digest,joint.ready_blue(),
                |id| self.headers_store.get_blue_score(id).map_err(std::io::Error::other),
                |id| self.ghostdag_store.get_selected_parent(id).map_err(std::io::Error::other),
                |id| self.acceptance_data_store.get(id).map_err(std::io::Error::other),
                |id| self.block_transactions_store.get(id).map_err(std::io::Error::other),
            ).ok()?.then_some(digest)
        });
        check_budget(&[])?;
        let unpaid_joint = prepared.state.as_ref().filter(|_| prepared.checked.is_ok()).and_then(|(tip, state)| {
            use kaspa_consensus_core::palw_tb1::vss_public::{joint_fee, successor_ready::CommonVssEpoch};
            let daa = warm_virtual.daa_score;
            if !self.native_redemption_params_v33.palw_tb1_common_roles_active_at(daa)
                || warm_virtual.parents.as_slice() != [*tip] {
                return None;
            }
            let epoch = CommonVssEpoch::from_state(state).ok()??;
            let [exec, panel, _] = &epoch.plan.rounds;
            let ready = exec.vss_and_freeze_blue[4].max(panel.vss_and_freeze_blue[4]);
            let blue = warm_virtual.ghostdag_data.blue_score;
            if blue <= ready || blue >= exec.vss_and_freeze_blue[5] || daa >= exec.release_from_daa
                || state.tb1_common_joint_ready(epoch.assignment).ok()?.is_some() {
                return None;
            }
            // An already signed Joint may have arrived late. Apply the same
            // selected-parent contract as marker construction, including the
            // observation edge before EXEC, on both initial draw and refill.
            // Fresh-signature policy must not reinterpret historical drafts.
            kaspa_consensus_core::palw_tb1::common_role::handover::generation::receipt::check_paid(
                &self.native_redemption_params_v33, state, &epoch, blue, daa,
            ).ok()?;
            joint_fee::history_unpaid(*tip, epoch.assignment, ready,
                |id| self.headers_store.get_blue_score(id).map_err(std::io::Error::other),
                |id| self.ghostdag_store.get_selected_parent(id).map_err(std::io::Error::other),
                |id| self.acceptance_data_store.get(id).map_err(std::io::Error::other),
                |id| self.block_transactions_store.get(id).map_err(std::io::Error::other),
            ).ok()?.then_some(epoch.assignment)
        });
        check_budget(&[])?;
        let virtual_read = self.virtual_stores.read();
        let virtual_state = virtual_read.state.get().unwrap();
        if !Arc::ptr_eq(&warm_virtual, &virtual_state) {
            return Err(template_parent_fault_v1(PalwWeighFaultV2::NoOpinion));
        }
        self.check_prepared_template_parent_v1(&prepared).map_err(template_parent_fault_v1)?;
        drop(pruning);
        // State and UTXOs/bonds remain one coherent generation throughout
        // selection. No parent loader runs while this guard is held.
        let virtual_utxo_view = &virtual_read.utxo_set;

        // kaspa-pq DNS-finality (E3/§6.2): capture the template's as-of-selected-parent
        // bond view INSIDE the same read lock as `virtual_state`, BEFORE the selection
        // loop, so each selected `StakeAttestationShard` tx can be classified for
        // §B.4 eligibility AT SELECTION TIME (instead of the old late `retain` that ran
        // after selection/validation and could not refill). The template extends the
        // current tip, so the bond set as-of its selected parent is the `StakeBonds`
        // store snapshot (= state at the sink) — `initial_active_bond_view`. Reused
        // below for the reward fan-out + overlay commitment (one coherent generation).
        // Inert (every tx `KeepNonShard`) below the activation gate, so non-overlay nets
        // are byte-identical to before.
        let template_bond_view = self.initial_active_bond_view();
        let latest_ready_epoch = self.latest_ready_epoch_for_template_snapshot(&virtual_state);
        let native = self.native_carriage_for_template_snapshot_v22(&virtual_state, &prepared);
        check_budget(&[])?;
        let mut tx_selector = tx_selector_provider(latest_ready_epoch, native.clone())?;
        check_budget(&[])?;
        let mut txs = tx_selector.select_transactions();
        check_budget(&[])?;
        let mut calculated_fees = Vec::with_capacity(txs.len());
        // kaspa-pq DNS-finality (§6.5): per-reason drop counters for diagnostics.
        let mut shards_seen = 0usize;
        let mut shards_kept = 0usize;
        let mut dropped_bond_inactive = 0usize;
        let mut dropped_id_mismatch = 0usize;
        let mut dropped_bad_sig = 0usize;
        let mut dropped_malformed = 0usize;
        // kaspa-pq DNS-finality (audit v24 H-5): the dropped shards (id + hygiene kind)
        // returned to the mining manager so it can evict terminal drops and quarantine
        // transient ones — otherwise a dropped shard stays in the mempool and is
        // re-selected into every subsequent template forever (the live-testnet stall).
        let mut dropped_attestation_shards: Vec<kaspa_consensus_core::block::AttestationTemplateDrop> = Vec::new();
        // Classify one selected tx for the template. `true` ⇒ keep (push to txs +
        // calculated_fees in lockstep); `false` ⇒ reject back to the selector (it will
        // refill from the next candidate) and DO NOT push, so `txs` and `calculated_fees`
        // stay 1:1. A `Drop` is counted by reason. A `KeepNonShard`/`KeepEligible` is kept.
        let classify_keep = |this: &Self,
                             tx: &Transaction,
                             shards_seen: &mut usize,
                             shards_kept: &mut usize,
                             dropped_bond_inactive: &mut usize,
                             dropped_id_mismatch: &mut usize,
                             dropped_bad_sig: &mut usize,
                             dropped_malformed: &mut usize,
                             dropped_attestation_shards: &mut Vec<kaspa_consensus_core::block::AttestationTemplateDrop>|
         -> bool {
            use crate::pipeline::virtual_processor::utxo_validation::{AttestationDropReason, AttestationShardDecision};
            match this.classify_attestation_shard_for_template(tx, &template_bond_view, virtual_state.daa_score) {
                AttestationShardDecision::KeepNonShard => true,
                AttestationShardDecision::KeepEligible { .. } => {
                    *shards_seen += 1;
                    *shards_kept += 1;
                    true
                }
                AttestationShardDecision::Drop { reason, bond, epoch } => {
                    *shards_seen += 1;
                    match reason {
                        AttestationDropReason::BondNotActiveAtTarget => *dropped_bond_inactive += 1,
                        AttestationDropReason::ValidatorIdMismatch => *dropped_id_mismatch += 1,
                        AttestationDropReason::BadSignature => *dropped_bad_sig += 1,
                        // Below-fence-only (audit #4 relocated); counted with malformed — the
                        // shard is intrinsically unusable as-is, same hygiene class.
                        AttestationDropReason::NonZeroValidatorSetCommitment => *dropped_malformed += 1,
                        AttestationDropReason::DnsRetired | AttestationDropReason::MalformedPayload => *dropped_malformed += 1,
                    }
                    dropped_attestation_shards.push(kaspa_consensus_core::block::AttestationTemplateDrop {
                        tx_id: tx.id(),
                        kind: reason.template_drop_kind(),
                    });
                    debug!(
                        "[attestation-template] dropping ineligible shard tx {} (reason={:?}, bond={}, epoch={})",
                        tx.id(),
                        reason,
                        bond.transaction_id,
                        epoch
                    );
                    false
                }
            }
        };

        let mut invalid_transactions = HashMap::new();
        // kaspa-pq DNS-finality (E3): shards dropped by the classifier (eligible-filter),
        // tracked separately from validation-`invalid_transactions` so the
        // `is_successful`/`InvalidTransactionsInNewBlock` decision is unaffected — a
        // dropped-but-valid shard is a refill, not a template failure.
        let mut dropped_shard_ids: std::collections::HashSet<kaspa_consensus_core::tx::TransactionId> =
            std::collections::HashSet::new();
        // **P-B1: one payout-queue budget across the template's market carriers.** A carrier that
        // does not fit alone was refused by `validate_block_template_transaction` (and is evicted);
        // one that fits alone but not after the carriers already kept is only deferred: its slot is
        // freed for the refill and it stays in the pool for a later template. `None` below the fence.
        let mut market_budget = self.palw_template_market_budget(virtual_state.daa_score);
        let mut market_deferred = 0usize;
        let mut awaiting_exec = 0usize;
        let mut market_deferred_ids: std::collections::HashSet<kaspa_consensus_core::tx::TransactionId> =
            std::collections::HashSet::new();
        let active_book = self.native_redemption_params_v33.palw_market_book_at(virtual_state.daa_score);
        let market_annex = self.native_redemption_params_v33.isolated_gc2_profile_at(virtual_state.daa_score)
            .is_some_and(|profile| profile.exec_annex_at(virtual_state.daa_score));
        let mut market_room_for = |tx: &Transaction, paid: bool| -> bool {
            // Initial and refill selections defer before charging either
            // provisional orders or payouts. Keep the transaction in the pool.
            if defer_book_order(tx, market_annex, exec_tx) {
                awaiting_exec += 1;
                return false;
            }
            let mut reserve_payout = || {
                let Some(budget) = market_budget.as_mut() else { return true };
                budget.admit_authenticated(tx, paid).is_ok()
            };
            if kaspa_consensus_core::palw_state_v2::moe3_order::provisional::is_order(tx)
                && let Some(window) = &mut provisional_market
            {
                // A deferred payout cannot hold the last provisional slot
                // needed by the next cancellation or refill candidate.
                return window.as_mut().is_some_and(|w| {
                    w.reserve_template_order_if(tx, self.genesis.hash, virtual_state.daa_score, active_book, reserve_payout)
                });
            }
            reserve_payout()
        };
        let batch_point = self.palw_v2_template_point(&virtual_state);
        let batch_active = self.palw_lifecycle_kind_fences.batch_court_in_force_at(batch_point.daa_score);
        let batch_material_schedule = self.palw_material_schedule_v3(batch_point.daa_score);
        let plain_output = self
            .palw_lifecycle_kind_fences
            .batch_plain_output_v2_at(virtual_state.daa_score)
            .filter(|policy| policy.active_at(batch_point.daa_score));
        let batch_slot_due = |tx: &Transaction| {
            use kaspa_consensus_core::palw_batch_court_v1::carriage::{
                BATCH_COURT_CARRIER_MAGIC_V1, BATCH_PLAIN_OUTPUT_CARRIER_MAGIC_V2,
            };
            if tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE {
                return true;
            }
            if plain_output.is_some() && tx.payload.starts_with(BATCH_PLAIN_OUTPUT_CARRIER_MAGIC_V2) {
                return prepared.checked.is_ok()
                    && prepared.state.as_ref().is_some_and(|(_, state)| {
                        kaspa_consensus_core::palw_state_v2::palw_batch_plain_output_template_slot_v2(state, tx, &batch_point).is_ok()
                    });
            }
            if !batch_active || !tx.payload.starts_with(BATCH_COURT_CARRIER_MAGIC_V1) {
                return true;
            }
            prepared.checked.is_ok()
                && prepared.state.as_ref().is_some_and(|(_, state)| {
                    batch_material_schedule.is_ok_and(|schedule| {
                        kaspa_consensus_core::palw_state_v2::palw_batch_template_slot_with_schedule_v1(state, tx, &batch_point, schedule)
                            .is_ok()
                    })
                })
        };
        // A Batch carrier outside its booked slot can become eligible on a
        // later template or a reorg. Defer it without evicting it from the pool.
        let mut batch_deferred_ids = std::collections::HashSet::new();
        // Node admission accepts one primary lifecycle marker per block. Keep the
        // first carrier that fits this template and leave every later primary
        // marker in the pool for a subsequent block. Release, VSS and Ready stay.
        let marker_daa = virtual_state.daa_score;
        let marker_gate = (self.private_moe2_registration_from.is_some_and(|from| marker_daa >= from)
            || self.palw_tb1_bootstrap_plan_at(marker_daa).is_some()
            || self.palw_mad2_plan_at(marker_daa).is_some())
            && (self.native_redemption_params_v33.public_model_profile_at(marker_daa).is_some()
                || self.palw_tb1_panel_policy_at(marker_daa).is_some());
        let marker_flags = (
            self.palw_mad2_plan_at(marker_daa).is_some(),
            self.palw_common_admission_active_at(marker_daa),
            self.palw_qf1_public_material_active_at(marker_daa),
            self.native_redemption_params_v33.public_model_profile_at(marker_daa).is_some(),
            self.native_redemption_params_v33.palw_split_filing_policy_at(marker_daa).is_some(),
        );
        let mut primary_kept = false;
        let mut paid_primary_kept = false;
        // Common ROLE keys and their handover are singletons even beside
        // non-primary lifecycle rows. Preserve selection across refills.
        use kaspa_consensus_core::palw_state_v2::tb1_booking_carrier as booking;
        let booking_parent = booking::enabled(&self.native_redemption_params_v33, marker_daa)
            .then_some(virtual_state.ghostdag_data.selected_parent);
        let mut role_selection = common_role::RoleSelection::new(
            self.native_redemption_params_v33.palw_tb1_common_roles_active_at(marker_daa),
        ).with_freeze(freeze_window).with_release(release_window).with_booking(booking_parent).with_selected_joint(selected_joint);
        // Reuse the checked state captured for this virtual generation. Do
        // not restore historical state under the virtual store read guard.
        let role_parent: Option<&PalwChainStateV2> = prepared.state.as_ref()
            .filter(|_| prepared.checked.is_ok()).map(|(_, state)| &***state);
        // A reorg may change both the selected consent and the fee UTXO.
        // A miss defers only this transaction and cannot claim the singleton.
        let defer_role_payment = |tx: &Transaction| {
            if hold_new_job && tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
                && kaspa_consensus_core::palw_fast_final600::offer::is_payload(&tx.payload)
            {
                return true;
            }
            use kaspa_consensus_core::palw_tb1::common_role::funded;
            let params = &self.native_redemption_params_v33;
            use kaspa_consensus_core::palw_tb1::common_role::intent;
            funded::relevant(tx) && funded::active(params, marker_daa)
                && !role_parent.is_some_and(|state| {
                    // A prior assignment without a pre-draw lock keeps its
                    // original carriage contract across the policy boundary.
                    let available = role_marker_free || (!intent::is_control(&tx.payload)
                        && funded::elected_key_hint(tx).is_none_or(|key|
                            matches!(state.tb1_role_key_lock(key.assignment), Ok(None))));
                    available && (!intent::is_control(&tx.payload)
                        || intent::pending_at(params, state, batch_point.blue_score, marker_daa, &tx.payload))
                        && funded::permits(params, state, marker_daa, tx,
                            |point| virtual_utxo_view.get(point)).unwrap_or(false)
                })
        };
        let mut marker_deferred_ids = std::collections::HashSet::new();
        let minimal_active = self.native_redemption_params_v33.palw_fast_final600_at(marker_daa).is_some();
        let primary_tag = |tx: &kaspa_consensus_core::tx::Transaction| -> Option<[u8; 8]> {
            if minimal_active {
                if let Some(tag) = kaspa_consensus_core::palw_tb1::candidate_carriage::minimal_transition_tag(tx) { return Some(*tag); }
            }
            if !marker_gate {
                return None;
            }
            kaspa_consensus_core::palw_tb1::candidate_carriage::transaction_primary_tag(
                tx, marker_flags.0, marker_flags.1, marker_flags.2, marker_flags.3, marker_flags.4,
            ).copied()
        };
        let primary_tx = |tx: &kaspa_consensus_core::tx::Transaction| primary_tag(tx).is_some();
        // Check the whole carrier. An empty close needs no Court turn, and a
        // multi-slot close cannot fit merely because one turn is still free.
        // Only an EXEC close needs the Court reservation scan. Share that
        // read across refills of this immutable parent and marker DAA only.
        let shared_calendar = std::cell::LazyCell::new(|| prepared.state.as_ref().and_then(|(_, state)| {
            let params = &self.native_redemption_params_v33;
            params.palw_post_final_policy_at(marker_daa)
                .and_then(|policy| policy.deferred_award)
                .filter(|policy| marker_gate && policy.from_daa <= marker_daa)
                .zip(params.palw_winner_court_clock.filter(|clock| marker_daa >= clock.from_daa))
                .and_then(|(shared, clock)| shared.marker_calendar(params, clock).ok())
                .map(|(period, width)| (state, period, width, state.remaining_winner_marker_turns(marker_daa, period, width).unwrap_or(0)))
        }));
        let exec_waiting = |tx: &kaspa_consensus_core::tx::Transaction| {
            use kaspa_consensus_core::palw_tb1::exec_close_carrier::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier};
            primary_tag(tx) == Some(*EXEC_CLOSE_CARRIER_TAG) && (*shared_calendar).is_some_and(|(state, period, width, free)|
                !ExecCloseCarrier::template_phases_fit(&tx.payload, state, &self.native_redemption_params_v33,
                    virtual_state.ghostdag_data.blue_score, marker_daa, period, width, free).unwrap_or(false))
        };
        let court_off_turn = |kept: &[kaspa_consensus_core::tx::Transaction], extra: &[kaspa_consensus_core::tx::Transaction]| {
            use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
            use kaspa_consensus_core::palw_tb1::candidate_carriage::is_court_transport_tag;
            prepared.state.as_ref().is_some_and(|(_, state)| {
                let has_court = kept.iter().chain(extra.iter()).any(|tx| primary_tag(tx).is_some_and(|tag| is_court_transport_tag(&tag)));
                has_court && Moe2AwardReference::from_transactions(kept.iter().chain(extra.iter())).is_ok_and(|reference| {
                    !state.qf1_marker_turn_at(reference.claim, marker_daa)
                        || state.court_marker_held_by_other(reference.claim, marker_daa)
                })
            })
        };
        let hold_court = |tx: &kaspa_consensus_core::tx::Transaction, defer: bool| {
            use kaspa_consensus_core::palw_tb1::candidate_carriage::is_court_transport_tag;
            // The award reference stays. Final and the award use it, and it is
            // not the block's primary marker.
            defer && primary_tag(tx).is_some_and(|tag| is_court_transport_tag(&tag))
        };
        // Every retained body must fit its source partition, including refill
        // selections. Refusal leaves the meter unchanged and keeps the tx in
        // the pool for a later body.
        let mut tokenizer_budget =
            self.palw_lifecycle_kind_fences.tokenizer_registration_v1_at(virtual_state.daa_score).map(|policy| {
                kaspa_consensus_core::palw_tokenizer_registration_carriage_v1::TokenizerRegistrationSourceWorkV1::new(*policy)
                    .expect("validated tokenizer source policy")
            });
        let mut plain_output_budget = plain_output.map(|policy| policy.source_meter_v2());
        let mut tokenizer_deferred_ids = std::collections::HashSet::new();
        // Each alternative is a different candidate block. Only the chosen
        // batch's meter continues into refill and the EVM payload. A bad
        // signature or a later service deferral does not release its slot.
        let new_meter = || auth_prefix.clone();
        let reserve_source = |rows: &mut Vec<Transaction>, selector: &mut dyn TemplateTransactionSelector,
                              meter: &mut Option<kaspa_consensus_core::pq_accounts::auth_limits::Block>| {
            if let Some(meter) = meter {
                rows.retain(|tx| {
                    if self.reserve_template_and_supplier_auth(meter, role_parent, tx, virtual_state.daa_score) { return true; }
                    selector.reject_selection_for_refill(tx.id());
                    false
                });
            }
        };
        let mut source_auth = new_meter();
        reserve_source(&mut txs, &mut *tx_selector, &mut source_auth);
        let mut tokenizer_room_for = |tx: &Transaction| {
            tokenizer_budget.as_mut().is_none_or(|meter| meter.charge_v1(tx).is_ok())
                && plain_output_budget.as_mut().is_none_or(|meter| meter.charge_v2(tx).is_ok())
        };
        check_budget(&[])?;
        let mut results = self.validate_block_template_transactions_in_parallel(&txs, &virtual_state, &virtual_utxo_view);
        check_budget(&[])?;
        use kaspa_consensus_core::pq_accounts::auth_limits::{Block as AuthBlock, TemplateProbes};
        let mut template_probes = TemplateProbes::default();
        let mut book_supplier_reply = |txs: &[Transaction], results: &[TxResult<TemplateAdmission>], prefix: Option<&AuthBlock>| {
            prepared.state.as_ref().filter(|_| marker_gate).and_then(|(_, state)| {
                let valid = txs.iter().zip(results).filter_map(|(tx, result)| result.is_ok().then_some(tx));
                kaspa_consensus_core::palw_tb1::panel_material::scheduled_supplier_reply_with_checks(
                    &self.native_redemption_params_v33, state, marker_daa, valid, |point| virtual_utxo_view.get(point),
                    |tx| template_probes.permit(prefix, tx),
                )
            })
        };
        let mut booked_reply = book_supplier_reply(&txs, &results, source_auth.as_ref());
        // Funded Original auxiliaries are not standalone template choices.
        use kaspa_consensus_core::{
            palw_state_v2::PalwChainStateV2,
            palw_tb1::qf1_original_carrier::{self, template_packet::FundedOriginalTemplatePacket},
        };
        let paid_params = &self.native_redemption_params_v33;
        let mut original_packet_gate = marker_gate
            && paid_params.palw_local_evidence_policy_at(marker_daa).is_some()
            && paid_params.palw_post_final_policy_at(marker_daa).is_some_and(|policy| policy.deferred_award.is_some());
        let mut original_packet = None;
        if original_packet_gate && booked_reply.is_none() && prepared.checked.is_ok()
            && let Some((_, state)) = prepared.state.as_ref()
        {
            let parent = match gc2_original_contexts.as_ref() {
                Some(cache) => cache.selected_parent(),
                None if paid_params.isolated_gc2_profile_at(marker_daa).is_none() => virtual_state.ghostdag_data.selected_parent,
                None => return Err(RuleError::LocalNativeCapacityUnavailable(
                    kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                        "GC2 Original template", "missing warmed semantic context"))),
            };
            let read_close = |close| {
                let state: &PalwChainStateV2 = state;
                let certificate = state.execution_certificate_block(close).ok()??;
                if ![close, certificate].into_iter().all(|anchor|
                    self.gc2_is_chain_ancestor_of_v1(anchor, parent).ok() == Some(true))
                {
                    return None;
                }
                let block = self.qf1_source_block_at(state, close).ok()?;
                kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, close).ok()?;
                Some(block)
            };
            let choose_packet = |valid: &[&Transaction]| {
                self.with_carrier_history(state, |history| qf1_original_carrier::template_packet::select_with_history(
                    valid.iter().copied(), paid_params, state, batch_point.blue_score, marker_daa,
                    read_close, |point| virtual_utxo_view.get(point),
                    |close, reference, original| self.gc2_original_packet_from_warmed_v1(state,
                        gc2_original_contexts.as_ref()?, close, reference, original).ok(),
                    Some(history),
                ))
            };
            let valid: Vec<_> = txs.iter().zip(&results).filter_map(|(tx, result)| result.is_ok().then_some(tx)).collect();
            let primary = valid.iter().copied().find(|tx| primary_tx(tx));
            if primary.is_some_and(|tx| tx.payload.starts_with(qf1_original_carrier::TAG)) {
                original_packet = choose_packet(&valid);
                if original_packet.is_none()
                    && qf1_original_carrier::template_packet::has_legacy_original_contract(&valid, paid_params, state, read_close)
                {
                    original_packet_gate = false;
                }
            }
            // The ordinary batch decides which lifecycle stage goes first.
            // A shortlist can supply missing rows for that same Original, or
            // introduce one when no primary was drawn. It cannot replace the
            // winning primary or steal a booked material reply.
            if original_packet_gate && original_packet.is_none()
                && primary.is_none_or(|tx| tx.payload.starts_with(qf1_original_carrier::TAG))
                && let Some(factory) = selector_factory
            {
                let candidates = warmed_rows.unwrap_or_else(|| factory.funded_original_candidates());
                check_budget(&[])?;
                let mut candidates: Vec<_> = candidates
                    .iter()
                    .filter(|tx| primary.is_none_or(|original| {
                        !tx.payload.starts_with(qf1_original_carrier::TAG) || tx.id() == original.id()
                    }))
                    .map(|tx| tx.as_ref().clone())
                    .collect();
                if let Some(mut meter) = new_meter() {
                    candidates.retain(|tx| self.reserve_template_and_supplier_auth(&mut meter, role_parent, tx, virtual_state.daa_score));
                }
                let checked = self.validate_block_template_transactions_in_parallel(&candidates, &virtual_state, &virtual_utxo_view);
                let valid: Vec<_> = candidates.iter().zip(&checked).filter_map(|(tx, result)| result.is_ok().then_some(tx)).collect();
                if let Some(packet) = choose_packet(&valid)
                    && primary.is_none_or(|tx| packet.contains(tx))
                    && let Some(mut supplied) = factory.build_selector_with_funded_original(latest_ready_epoch, native.as_ref(), &packet)
                {
                    check_budget(&[])?;
                    let mut supplied_txs = supplied.select_transactions();
                    let mut proposed = new_meter();
                    reserve_source(&mut supplied_txs, &mut *supplied, &mut proposed);
                    check_budget(&[])?;
                    let supplied_results = self.validate_block_template_transactions_in_parallel(&supplied_txs, &virtual_state, &virtual_utxo_view);
                    let valid: Vec<_> = supplied_txs.iter().zip(&supplied_results).filter_map(|(tx, result)| result.is_ok().then_some(tx)).collect();
                    let primary = valid.iter().copied().find(|tx| primary_tx(tx));
                    if primary.is_some_and(|tx| packet.contains(tx) && tx.payload.starts_with(qf1_original_carrier::TAG))
                        && packet.all_members_present(&valid)
                        && book_supplier_reply(&supplied_txs, &supplied_results, proposed.as_ref()).is_none()
                    {
                        tx_selector = supplied;
                        txs = supplied_txs;
                        source_auth = proposed;
                        results = supplied_results;
                        original_packet = Some(packet);
                    }
                }
                // The optional selector can also be absent on a timed-out pool read.
                check_budget(&[])?;
            }
        }

        // A paid common EXEC owns its program disclosures and all selected
        // PANEL payees. Pool arrival order cannot turn its auxiliaries into
        // independently mined lifecycle rows.
        use kaspa_consensus_core::palw_tb1::exec_close_carrier::template_packet::{
            self as exec_packet_policy, ExecTemplateRole, PaidExecTemplatePacket,
        };
        let mut exec_packet_gate = marker_gate
            && paid_params.palw_tb1_common_roles_active_at(marker_daa)
            && paid_params.palw_ticket_qualified_panel_active_at(marker_daa);
        let mut exec_packet = None;
        if exec_packet_gate && booked_reply.is_none() && prepared.checked.is_ok()
            && let Some((_, state)) = prepared.state.as_ref()
        {
            let parent = virtual_state.ghostdag_data.selected_parent;
            let choose_packet = |valid: &[&Transaction]| {
                exec_packet_policy::select_paid_exec_packet(
                    valid.iter().copied(), paid_params, state, parent, batch_point.blue_score, marker_daa,
                    |point| virtual_utxo_view.get(point),
                    |group| self.template_paid_exec_group_eligible(&batch_point, parent, state, group),
                )
            };
            let valid: Vec<_> = txs.iter().zip(&results).filter_map(|(tx, result)| result.is_ok().then_some(tx)).collect();
            let primary = valid.iter().copied().find(|tx| primary_tx(tx));
            if primary.is_some_and(|tx| exec_packet_policy::has_legacy_nonpaid_exec(tx, paid_params)) {
                exec_packet_gate = false;
            } else if let Some(close) = primary.filter(|tx| exec_packet_policy::exec_template_role(tx) == Some(ExecTemplateRole::Close)) {
                let same_close: Vec<_> = valid.iter().copied().filter(|tx| {
                    exec_packet_policy::exec_template_role(tx) != Some(ExecTemplateRole::Close) || tx.id() == close.id()
                }).collect();
                exec_packet = choose_packet(&same_close).filter(|packet| packet.contains(close));
            }
            // Keep the ordinary winner, booked material pair and adopted
            // native service priority. Supply only this close's missing roles,
            // or introduce a close when no primary was drawn.
            if exec_packet_gate && exec_packet.is_none() && original_packet.is_none()
                && primary.is_none_or(|tx| exec_packet_policy::exec_template_role(tx) == Some(ExecTemplateRole::Close))
                && let Some(factory) = selector_factory
            {
                let candidates = factory.paid_exec_candidates();
                check_budget(&[])?;
                let mut candidates: Vec<_> = candidates.iter().filter(|tx| primary.is_none_or(|close| {
                    exec_packet_policy::exec_template_role(tx) != Some(ExecTemplateRole::Close) || tx.id() == close.id()
                })).map(|tx| tx.as_ref().clone()).collect();
                // The first ordinary close may be beyond the index's local
                // shortlist. Its priority still owns the missing auxiliaries.
                if let Some(close) = primary
                    && !candidates.iter().any(|tx| tx.id() == close.id())
                {
                    candidates.push(close.clone());
                }
                if let Some(mut meter) = new_meter() {
                    candidates.retain(|tx| self.reserve_template_and_supplier_auth(&mut meter, role_parent, tx, virtual_state.daa_score));
                }
                let checked = self.validate_block_template_transactions_in_parallel(&candidates, &virtual_state, &virtual_utxo_view);
                let valid: Vec<_> = candidates.iter().zip(&checked).filter_map(|(tx, result)| result.is_ok().then_some(tx)).collect();
                if let Some(packet) = choose_packet(&valid)
                    && primary.is_none_or(|tx| packet.contains(tx))
                    && let Some(mut supplied) = factory.build_selector_with_paid_exec(latest_ready_epoch, native.as_ref(), &packet)
                {
                    check_budget(&[])?;
                    let mut supplied_txs = supplied.select_transactions();
                    let mut proposed = new_meter();
                    reserve_source(&mut supplied_txs, &mut *supplied, &mut proposed);
                    check_budget(&[])?;
                    let supplied_results = self.validate_block_template_transactions_in_parallel(&supplied_txs, &virtual_state, &virtual_utxo_view);
                    let valid: Vec<_> = supplied_txs.iter().zip(&supplied_results).filter_map(|(tx, result)| result.is_ok().then_some(tx)).collect();
                    let primary = valid.iter().copied().find(|tx| primary_tx(tx));
                    if primary.is_some_and(|tx| packet.contains(tx)
                        && exec_packet_policy::exec_template_role(tx) == Some(ExecTemplateRole::Close))
                        && packet.all_members_present(&valid)
                        && book_supplier_reply(&supplied_txs, &supplied_results, proposed.as_ref()).is_none()
                    {
                        tx_selector = supplied;
                        txs = supplied_txs;
                        source_auth = proposed;
                        results = supplied_results;
                        exec_packet = Some(packet);
                    }
                }
                // The optional selector can also be absent on a timed-out pool read.
                check_budget(&[])?;
            }
        }
        // Keep existing native service, Original, EXEC, Court and in-flight
        // work first. An elected duty may displace ordinary fee traffic and
        // fresh intake only. Rebuild through the selector so the key is
        // charged once, never appended to a full block.
        let mut elected_bond = None;
        if booked_reply.is_none() && original_packet.is_none() && exec_packet.is_none()
            && let (Some(factory), Some(state), Some(first)) = (selector_factory, role_parent, elected_keys.first())
            && txs.iter().zip(&results).all(|(tx, result)| result.is_err() || elected_key::can_yield(tx, first.assignment))
        {
            // This scan is a separate candidate pass. Retain the cost of
            // failed probes and recheck the winning selector independently.
            let mut probes = new_meter();
            for key in &elected_keys {
                check_budget(&[])?;
                let tx = key.tx.as_ref();
                if probes.as_mut().is_some_and(|meter| !self.reserve_template_and_supplier_auth(meter, role_parent, tx, virtual_state.daa_score))
                    || defer_role_payment(tx) || role_selection.deferred_at(tx, role_parent, unpaid_joint)
                    || !state.tb1_mining_duty_backed(key.assignment, usize::from(key.seat), marker_daa,
                        |point| virtual_utxo_view.get(point).map(|entry| entry.amount)).unwrap_or(false)
                    || self.validate_block_template_transaction(tx, &virtual_state, virtual_utxo_view).is_err()
                {
                    continue;
                }
                let Some(mut supplied) = factory.build_selector_with_elected_key(latest_ready_epoch, native.as_ref(), tx)
                    else { continue };
                // At most one alternative full batch validation per template.
                // Losing the exact key or a booked pair preserves the old batch.
                let mut supplied_txs = supplied.select_transactions();
                let mut proposed = new_meter();
                reserve_source(&mut supplied_txs, &mut *supplied, &mut proposed);
                if !key.heads(&supplied_txs) {
                    break;
                }
                let checked = self.validate_block_template_transactions_in_parallel(&supplied_txs, &virtual_state, &virtual_utxo_view);
                if checked.first().is_some_and(|result| result.is_ok())
                    && book_supplier_reply(&supplied_txs, &checked, proposed.as_ref()).is_none()
                {
                    elected_bond = Some(key.bond);
                    tx_selector = supplied;
                    txs = supplied_txs;
                    source_auth = proposed;
                    results = checked;
                }
                break;
            }
        }
        let exec_packet_permits = |tx: &Transaction| {
            !exec_packet_gate || PaidExecTemplatePacket::permits(exec_packet.as_ref(), tx)
        };
        let defer_court_now = court_off_turn(&txs, &[]);
        // These primary markers compete for one slot. Keep their candidate
        // rows charged to the selector until the last refill, when their
        // independently relayed supporting transactions can be authenticated.
        // The first primary still excludes every other transition family.
        let legacy_award = kaspa_consensus_core::coinbase::private_moe2_award_marker(&miner_data.extra_data)
            .is_ok_and(|marker| marker.is_some());
        let conditional = prepared.state.as_ref().is_some_and(|(_, state)| state.gc2_known_conditional_slots());
        let work_gate = self.palw_fow1_public_final_active_at(marker_daa) && (marker_gate || conditional);
        let g14_gate = conditional || (marker_gate && paid_params.palw_bmr1_policy.is_some_and(|p| marker_daa >= p.from_daa));
        let paid_primary = |tx: &Transaction| {
            !legacy_award && prepared.state.is_some()
                && ((g14_gate && g14_packet::reply(tx)) || (work_gate && work_packet::kind(tx).is_some()))
        };
        let original_packet_permits = |tx: &Transaction| {
            !original_packet_gate || FundedOriginalTemplatePacket::permits(original_packet.as_ref(), tx)
        };
        // The paid packet selector may have replaced the initial batch.
        // Only now is it safe to calculate the local hold set. Validate
        // every transaction as usual and reserve no provisional or payout
        // capacity for an exact repeat. A refill is a new batch.
        let deferred_limits = |batch: &[Transaction]| {
            selector_factory.map(|factory| {
                factory.deferred_exec_limits(virtual_state.ghostdag_data.selected_parent, batch)
            }).unwrap_or_default()
        };
        check_budget(&dropped_attestation_shards)?;
        let initial_holds = deferred_limits(&txs);
        check_budget(&dropped_attestation_shards)?;
        let mut supplier_legs = minimal_supplier::Checked::new();
        for (tx, res) in txs.iter().zip(results) {
            match res {
                Err(e) => {
                    invalid_transactions.insert(tx.id(), e);
                    tx_selector.reject_selection(tx.id());
                }
                Ok(TemplateAdmission { fee, funded_buy, supplier }) => {
                    let primary = primary_tx(tx);
                    if !original_packet_permits(tx) || !exec_packet_permits(tx) || exec_waiting(tx) || (booked_reply.is_none() && hold_court(tx, defer_court_now))
                        || elected_bond.is_some_and(|bond| elected_key::spends(tx, bond))
                        || defer_role_payment(tx) || role_selection.deferred_at(tx, role_parent, unpaid_joint)
                        || role_selection.conflicts(tx, booked_reply.is_some() || original_packet.is_some() || exec_packet.is_some())
                        || (primary && primary_kept && !(paid_primary_kept && paid_primary(tx)))
                        || booked_reply.is_some_and(|pair| pair.conflicts(tx, primary)) {
                        marker_deferred_ids.insert(tx.id());
                        tx_selector.reject_selection_for_refill(tx.id());
                    } else if !batch_slot_due(tx) {
                        batch_deferred_ids.insert(tx.id());
                        tx_selector.reject_selection_for_refill(tx.id());
                    } else if initial_holds.contains(&tx.id()) {
                        if let Some(factory) = selector_factory { factory.note_exec_held_order(tx); }
                        market_deferred_ids.insert(tx.id());
                        tx_selector.reject_selection_for_refill(tx.id());
                    } else if !market_room_for(tx, funded_buy) {
                        market_deferred += 1;
                        market_deferred_ids.insert(tx.id());
                        tx_selector.reject_selection_for_refill(tx.id());
                    } else if classify_keep(
                        self,
                        tx,
                        &mut shards_seen,
                        &mut shards_kept,
                        &mut dropped_bond_inactive,
                        &mut dropped_id_mismatch,
                        &mut dropped_bad_sig,
                        &mut dropped_malformed,
                        &mut dropped_attestation_shards,
                    ) {
                        if tokenizer_room_for(tx) {
                            if primary { primary_kept = true; paid_primary_kept = paid_primary(tx); }
                            role_selection.kept(tx);
                            if let Some(leg) = supplier { supplier_legs.insert(tx.id(), *leg); }
                            calculated_fees.push(fee);
                        } else {
                            tokenizer_deferred_ids.insert(tx.id());
                            tx_selector.reject_selection_for_refill(tx.id());
                        }
                    } else {
                        dropped_shard_ids.insert(tx.id());
                        // kaspa-pq audit v26 (H-3): a classifier DROP (valid tx, ineligible
                        // shard) — free its slot for the refill WITHOUT counting it as a
                        // validation rejection that could flip the selector to unsuccessful.
                        tx_selector.reject_selection_for_refill(tx.id());
                    }
                }
            }
        }

        let mut has_rejections = !invalid_transactions.is_empty()
            || !dropped_shard_ids.is_empty()
            || !market_deferred_ids.is_empty()
            || !batch_deferred_ids.is_empty()
            || !tokenizer_deferred_ids.is_empty()
            || !marker_deferred_ids.is_empty();
        if has_rejections {
            txs.retain(|tx| {
                !invalid_transactions.contains_key(&tx.id())
                    && !dropped_shard_ids.contains(&tx.id())
                    && !market_deferred_ids.contains(&tx.id())
                    && !batch_deferred_ids.contains(&tx.id())
                    && !tokenizer_deferred_ids.contains(&tx.id())
                    && !marker_deferred_ids.contains(&tx.id())
            });
        }

        while has_rejections {
            check_budget(&dropped_attestation_shards)?;
            has_rejections = false;
            let mut next_batch = tx_selector.select_transactions();
            reserve_source(&mut next_batch, &mut *tx_selector, &mut source_auth);
            check_budget(&dropped_attestation_shards)?;
            let next_batch_results =
                self.validate_block_template_transactions_in_parallel(&next_batch, &virtual_state, &virtual_utxo_view);
            check_budget(&dropped_attestation_shards)?;
            let defer_court_refill = court_off_turn(&txs, &next_batch);
            if booked_reply.is_none() && original_packet.is_none() && exec_packet.is_none() && marker_gate && !primary_kept && !role_selection.has_exclusive() {
                booked_reply = prepared.state.as_ref().and_then(|(_, state)| {
                    let valid = next_batch.iter().zip(next_batch_results.iter()).filter_map(|(tx, result)| result.is_ok().then_some(tx));
                    let pair = kaspa_consensus_core::palw_tb1::panel_material::scheduled_supplier_reply_with_checks(
                        &self.native_redemption_params_v33, state, marker_daa, txs.iter().chain(valid), |point| virtual_utxo_view.get(point),
                        |tx| template_probes.permit(source_auth.as_ref(), tx),
                    )?;
                    // Refill may add to the kept body, but cannot replace its reference.
                    txs.iter().all(|tx| !pair.conflicts(tx, primary_tx(tx))).then_some(pair)
                });
            }
            let refill_holds = deferred_limits(&next_batch);
            check_budget(&dropped_attestation_shards)?;
            for (tx, res) in next_batch.into_iter().zip(next_batch_results) {
                match res {
                    Err(e) => {
                        invalid_transactions.insert(tx.id(), e);
                        tx_selector.reject_selection(tx.id());
                        has_rejections = true;
                    }
                    Ok(TemplateAdmission { fee, funded_buy, supplier }) => {
                        let primary = primary_tx(&tx);
                        if !original_packet_permits(&tx) || !exec_packet_permits(&tx) || exec_waiting(&tx) || (booked_reply.is_none() && hold_court(&tx, defer_court_refill))
                            || elected_bond.is_some_and(|bond| elected_key::spends(&tx, bond))
                            || defer_role_payment(&tx) || role_selection.deferred_at(&tx, role_parent, unpaid_joint)
                            || role_selection.conflicts(&tx, booked_reply.is_some() || original_packet.is_some() || exec_packet.is_some())
                            || (primary && primary_kept && !(paid_primary_kept && paid_primary(&tx)))
                            || booked_reply.is_some_and(|pair| pair.conflicts(&tx, primary)) {
                            tx_selector.reject_selection_for_refill(tx.id());
                            has_rejections = true;
                        } else if !batch_slot_due(&tx) {
                            tx_selector.reject_selection_for_refill(tx.id());
                            has_rejections = true;
                        } else if refill_holds.contains(&tx.id()) {
                            if let Some(factory) = selector_factory { factory.note_exec_held_order(&tx); }
                            tx_selector.reject_selection_for_refill(tx.id());
                            has_rejections = true;
                        } else if !market_room_for(&tx, funded_buy) {
                            // P-B1: deferred to a later template, not refused (see above).
                            market_deferred += 1;
                            tx_selector.reject_selection_for_refill(tx.id());
                            has_rejections = true;
                        } else if classify_keep(
                            self,
                            &tx,
                            &mut shards_seen,
                            &mut shards_kept,
                            &mut dropped_bond_inactive,
                            &mut dropped_id_mismatch,
                            &mut dropped_bad_sig,
                            &mut dropped_malformed,
                            &mut dropped_attestation_shards,
                        ) {
                            if tokenizer_room_for(&tx) {
                                if primary { primary_kept = true; paid_primary_kept = paid_primary(&tx); }
                                role_selection.kept(&tx);
                                if let Some(leg) = supplier { supplier_legs.insert(tx.id(), *leg); }
                                if let Some(factory) = selector_factory { factory.note_exec_refill_kept(&tx); }
                                txs.push(tx);
                                calculated_fees.push(fee);
                            } else {
                                tx_selector.reject_selection_for_refill(tx.id());
                                has_rejections = true;
                            }
                        } else {
                            // kaspa-pq audit v26 (H-3): classifier DROP during the refill loop —
                            // free the slot but do not count it as a validation rejection.
                            tx_selector.reject_selection_for_refill(tx.id());
                            has_rejections = true;
                        }
                    }
                }
            }
        }

        check_budget(&dropped_attestation_shards)?;
        // A reference may arrive in an earlier refill than its reply.
        // Do not let other work or G14 packages borrow a dedicated leg.
        let retain_supplier_pair = |body: &mut Vec<Transaction>, fees: &mut Vec<u64>| {
            if let Some(competing) = minimal_supplier::competing_references(body, &supplier_legs) {
                defer_packet_rows(body, fees, competing);
            }
            if !minimal_supplier::complete(body, &supplier_legs, |leg, answer, reference| {
                role_parent.is_some_and(|state| minimal_supplier::eligible(
                    paid_params, state, marker_daa, leg, answer, reference))
            }) {
                defer_packet_rows(body, fees, |tx| supplier_legs.contains_key(&tx.id()));
            }
        };
        retain_supplier_pair(&mut txs, &mut calculated_fees);
        // Any later producer constraint that removed one member must
        // remove the entire package, keeping fees aligned and the remaining
        // transactions in the pool for a future template. Refill has ended and
        // the selector only accepts rejections from its most recent batch.
        if let Some((_, state)) = prepared.state.as_ref()
            && kaspa_consensus_core::palw_tb1::split_contract::active(&self.native_redemption_params_v33, marker_daa)
            && kaspa_consensus_core::palw_tb1::release_batch_carrier::has_timed_service(&txs)
        {
            use kaspa_consensus_core::{palw_tb1::release_batch_carrier, subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
                palw_native_carriage_v22::NativeCarriageMassParamsV22, tx::PopulatedTransaction};
            let unavailable = |_| template_parent_fault_v1(PalwWeighFaultV2::StoreUnreadable);
            let mut event_ids = std::collections::BTreeSet::new();
            let mut winner = None;
            let mut other_lifecycle = false;
            let mass = NativeCarriageMassParamsV22::from_consensus_params(&self.native_redemption_params_v33);
            for tx in txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE) {
                let Some((id, purpose, service)) = release_batch_carrier::event_service(state, tx).map_err(unavailable)? else {
                    other_lifecycle = true;
                    continue;
                };
                event_ids.insert(tx.id());
                if winner.is_some() || !state.tb1_service_permits_at(id, purpose, service, batch_point.blue_score, marker_daa).map_err(unavailable)? { continue; }
                let Some(terms) = state.tb1_stage_reservation(id).map_err(unavailable)? else { continue };
                let Some(envelope) = terms.event_carrier_envelope(purpose, service) else { continue };
                if tx.inputs.is_empty() || tx.inputs.len() > envelope.max_inputs as usize { continue; }
                let Some(entries) = tx.inputs.iter().map(|i| virtual_utxo_view.get(&i.previous_outpoint)).collect::<Option<Vec<_>>>() else { continue };
                if mass.check_transaction(&envelope, &PopulatedTransaction::new(tx, entries)).is_ok() { winner = Some((tx.id(), id, purpose, service)); }
            }
            if other_lifecycle { winner = None; }
            if !event_ids.is_empty() {
                defer_service_rows(&mut txs, &mut calculated_fees, &event_ids, winner.map(|w| w.0));
                if let Some((source, id, purpose, service)) = winner {
                    let room = match state.gc2_background_bandwidth(&self.native_redemption_params_v33, &txs,
                        Some(source), |p| virtual_utxo_view.get(p)) {
                        Some([io, transport]) => state.tb1_service_permits_with_background(id, purpose, service,
                            batch_point.blue_score, marker_daa, io, transport).map_err(unavailable)?,
                        None => false,
                    };
                    if !room { defer_packet_rows(&mut txs, &mut calculated_fees, |tx| tx.id() == source); }
                }
            }
        }
        if let Some((parent,state))=prepared.state.as_ref() && state.gc2_has_conditional_services(){
            use kaspa_consensus_core::{palw_state_v2::gc2_dealer_publication as publication,subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
            let previous=state.gc2_conditional_last_served().map_err(|_|template_parent_fault_v1(PalwWeighFaultV2::StoreUnreadable))?;
            let mut candidates=std::collections::BTreeSet::new();let mut winner=None;
            let mut other=false;
            for tx in txs.iter().filter(|tx|tx.subnetwork_id==SUBNETWORK_ID_PALW_LIFECYCLE){
                match publication::conditional_stage_owner(&self.native_redemption_params_v33,state,*parent,tx){
                    Ok(Some((id,stage)))=>{
                        candidates.insert(tx.id());
                        let rank=(previous.is_some_and(|p|id<=p),id,tx.id(),stage);
                        if winner.is_none_or(|w|rank<w){winner=Some(rank);}
                    }
                    Ok(None)=>other=true,
                    Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>return Err(template_parent_fault_v1(PalwWeighFaultV2::StoreUnreadable)),
                    Err(_)=>{candidates.insert(tx.id());}
                }
            }
            if !candidates.is_empty(){
                let keep=winner.filter(|_|!other).map(|(_,_,tx,_)|tx);
                defer_service_rows(&mut txs, &mut calculated_fees, &candidates, keep);
                if let (Some(id),Some((_,reservation,_,stage)))=(keep,winner) && !match state.gc2_background_bandwidth(
                    &self.native_redemption_params_v33,&txs,Some(id),|p|virtual_utxo_view.get(p)){
                        Some(cost)=>state.gc2_stage_with_background_at(reservation,batch_point.blue_score,marker_daa,stage,cost)
                            .map_err(|_|template_parent_fault_v1(PalwWeighFaultV2::StoreUnreadable))?,
                        None=>false,
                    }{
                    defer_packet_rows(&mut txs, &mut calculated_fees, |tx| tx.id() == id);
                }
            }
        }
        // ADR-0109 Decision 1: every lock the virtual set holds is claimed here, unasked — read under
        // the same lock as `virtual_utxo_view`, so `prepare_deposit_claims` below validates each
        // claim against exactly the generation it was read from.
        // EXEC_TX adaptation always discards the EVM payload. Do not load
        // and sort the bridge index for that local unsigned candidate. A
        // caller supplying any actual EVM inputs keeps the ordinary path.
        let evm_template_data = if (exec_tx || exec_deadline.is_some())
            && evm_template_data == kaspa_consensus_core::evm::EvmTemplateData::default()
        {
            evm_template_data
        } else {
            self.with_indexed_deposit_claims(evm_template_data, virtual_state.daa_score)
        };
        let mut evm_template_data = evm_template_data;
        if let Some(meter) = source_auth.as_mut() {
            super::auth_limits::reserve_template_system(meter, &evm_template_data)?;
        }
        if let Some(packet) = original_packet {
            if !packet.complete(&txs) {
                packet.remove_if_incomplete(&mut txs, &mut calculated_fees);
            } else if let Some((_, state)) = prepared.state.as_ref() {
                let fits = |body: &[Transaction]| {
                    packet.physical_template_fits(paid_params, state, batch_point.blue_score, marker_daa, body,
                        |outpoint| virtual_utxo_view.get(outpoint))
                        .map_err(|_| template_parent_fault_v1(PalwWeighFaultV2::StoreUnreadable))
                };
                if !fits(&txs)? {
                    // The physical-size fallback needs to know whether any
                    // optional EVM row could survive. Probe only its head on
                    // a copy. The live meter still owes work and Court checks.
                    let daa = virtual_state.daa_score;
                    let empty_evm = evm_template_data.system_ops.is_empty()
                        && evm_template_data.transactions.first().is_none_or(|raw| {
                            source_auth.as_ref().is_some_and(|meter| meter.clone().reserve_evm_at(raw, self.genesis.hash, daa, daa).is_err())
                        });
                    if empty_evm
                        && let Some((projected, deferred)) = paid_room::projected(
                            paid_params, marker_daa, &txs, |tx| packet.contains(tx), |p| virtual_utxo_view.get(p),
                        )
                        && packet.complete(&projected) && fits(&projected)?
                    {
                        defer_packet_rows(&mut txs, &mut calculated_fees, |tx| deferred.contains(&tx.id()));
                    } else {
                        defer_packet_rows(&mut txs, &mut calculated_fees, |tx| packet.contains(tx));
                    }
                }
            }
        }
        if let Some(packet) = exec_packet {
            packet.remove_if_incomplete(&mut txs, &mut calculated_fees);
        }

        // After all refills, remove stray work disclosures before checking
        // the GC2 background budget. Preserve the reference of a retained
        // reply until its selected duty and required consent are checked.
        if work_gate && let Some((parent, state)) = prepared.state.as_ref() {
            work_packet::retain_complete(
                &mut txs, &mut calculated_fees, &primary_tag, legacy_award,
                |claim| state.qf1_has_post_final_contract(claim) || state.qf1_panel_approval_block(claim).is_some(),
                |kind, source, wire, trigger| self.paid_work_packet_eligible(
                    state, *parent, batch_point.blue_score, marker_daa, kind, source, wire, trigger, source_auth.as_ref(),
                ),
            )?;
        }

        if let Some(meter) = source_auth.as_mut() {
            self.reserve_qf1_recheck(meter, role_parent, &txs)?;
            super::auth_limits::reserve_optional_evm(meter, &mut evm_template_data, self.genesis.hash, virtual_state.daa_score)?;
        }
        let empty_evm = evm_template_data.transactions.is_empty() && evm_template_data.system_ops.is_empty();
        if g14_gate && let Some((parent, state)) = prepared.state.as_ref() {
            // A competing reply may cause many trial projections. Only the
            // unambiguous single group can commit a background change.
            let mut g14_deferred = None;
            let original_length = txs.len();
            g14_packet::retain_complete(
                &mut txs, &mut calculated_fees, &primary_tag,
                |claim| !legacy_award && state.qf1_panel_draw(claim).is_some() && state.qf1_panel_approval_block(claim).is_none(),
                |claim| state.qf1_bmr1_requires_consent(claim),
                |reference, has_consent, body| {
                    use g14_packet::Trial;
                    use kaspa_consensus_core::{palw_bmr1_consent, palw_state_v2::Qf1CourtOutcome};
                    let claim = reference.claim;
                    let Some(draw) = state.qf1_bound_panel_draw(self.palw_network_domain_v2().as_bytes(), claim, *parent)
                    else { return Ok(Trial::Rejected) };
                    if state.qf1_original_receipt(claim) != Some((draw.original_block, draw.deadline))
                        || state.qf1_source_close(claim).is_some_and(|close| close != reference.close)
                        || state.qf1_panel_approval_block(claim).is_some()
                        || state.qf1_court_outcome(claim) != Some(Qf1CourtOutcome::Pending)
                        || state.qf1_hard_end(claim).is_none_or(|end| marker_daa >= end)
                    {
                        return Ok(Trial::Rejected);
                    }
                    let checked = g14_packet::authenticate(
                        &mut template_probes, source_auth.as_ref(), body, has_consent,
                        || draw.check_reply_group(body, marker_daa).is_ok(),
                        || palw_bmr1_consent::verify(state, &draw, body).is_ok(),
                    );
                    if checked != Trial::Accepted { return Ok(checked); }
                    if !self.paid_follow_due(state, reference, batch_point.blue_score, marker_daa,
                        kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::follow::Stage::G14, None)
                        .map_err(|_| template_parent_fault_v1(PalwWeighFaultV2::NoOpinion))? {
                        return Ok(Trial::Rejected);
                    }
                    if !state.gc2_known_conditional_slots() { return Ok(Trial::Accepted); }
                    let fits = |rows: &[Transaction]| {
                        state.gc2_g14_template_fits(paid_params, claim, batch_point.blue_score, marker_daa, rows,
                            |outpoint| virtual_utxo_view.get(outpoint))
                            .map_err(|_| template_parent_fault_v1(PalwWeighFaultV2::StoreUnreadable))
                    };
                    if fits(body)? { return Ok(Trial::Accepted); }
                    if empty_evm && body.len() == original_length
                        && let Some((projected, deferred)) = paid_room::projected(
                            paid_params, marker_daa, body, g14_packet::member, |p| virtual_utxo_view.get(p),
                        )
                        // Only ordinary payments may be deferred. Keep the
                        // authenticated group unchanged under this draw,
                        // parent state and DAA, then reprice the smaller body.
                        && super::auth_limits::same_g14_payloads(body, &projected)
                        && fits(&projected)?
                    {
                        g14_deferred = Some(deferred);
                        return Ok(Trial::Accepted);
                    }
                    Ok(Trial::Rejected)
                },
            )?;
            if let Some(deferred) = g14_deferred {
                defer_packet_rows(&mut txs, &mut calculated_fees, |tx| deferred.contains(&tx.id()));
            }
        }

        if awaiting_exec > 0 {
            debug!("[palw-market] {awaiting_exec} book order(s) deferred for EXEC_TX");
        }
        let capacity_deferred = market_deferred - awaiting_exec;
        if capacity_deferred > 0 {
            debug!("[palw-market] {capacity_deferred} market carrier(s) deferred by provisional or payout capacity");
        }
        // kaspa-pq DNS-finality (§6.5): emit the attestation-template diagnostics once
        // per build when any shard was seen (kept or dropped). Inert (no log) on a chain
        // with no attestation traffic / overlay dormant.
        if shards_seen > 0 {
            info!(
                "[attestation-template] shards seen={} kept={} dropped(bond_inactive={}, id_mismatch={}, bad_sig={}, malformed={})",
                shards_seen, shards_kept, dropped_bond_inactive, dropped_id_mismatch, dropped_bad_sig, dropped_malformed
            );
        }

        // Check whether this was an overall successful selection episode. We pass this decision
        // to the selector implementation which has the broadest picture and can use mempool config
        // and context
        match (build_mode, tx_selector.is_successful()) {
            (TemplateBuildMode::Standard, false) => {
                return Err(RuleError::InvalidTransactionsInNewBlock(invalid_transactions)
                    .with_attestation_template_drops(&dropped_attestation_shards));
            }
            (TemplateBuildMode::Standard, true) | (TemplateBuildMode::Infallible, _) => {}
        }

        // kaspa-pq narrow P0-1: `template_bond_view` was captured at the top of this
        // function INSIDE the same read lock as `virtual_state` (the SAME virtual
        // generation = the template's selected parent), so the §6.2 selection-loop
        // classifier, the reward fan-out, the overlay commitment, and the EVM claim
        // payload all reference one coherent generation — never a later re-read of a
        // possibly-advanced view (the mixed-generation TOCTOU). `virtual_state.daa_score`
        // is exactly the template header's daa_score (see `Header::new_finalized` below).
        // Producer policy only: when local DNS finality is stale, this node emits an
        // empty EVM payload for the template (deposit claims, normal EVM txs, and the
        // EVM coinbase all stay out). Base L1 txs and PoW/GHOSTDAG liveness continue.
        // Block validation deliberately does not reject by reading the current
        // dns_state_store; validity must stay determined by the candidate block and
        // its selected-parent state.
        // ADR-0109 Decision 2: under `Label` the anchor's distance decides nothing here; under `Pause`
        // (the behaviour before ADR-0109) a stale anchor empties the payload.
        let bridge_finality_fresh = self.evm_bridge_finality == kaspa_consensus_core::evm::EvmBridgeFinalityPolicy::Label
            || self.bridge_finality_is_fresh(virtual_state.ghostdag_data.selected_parent);
        let evm_template_data = if bridge_finality_fresh {
            evm_template_data
        } else {
            if !evm_template_data.transactions.is_empty() || !evm_template_data.system_ops.is_empty() {
                warn!(
                    "EVM lane producer paused: DNS finality is unconfirmed or stale at DAA {}; emitting an empty EVM payload this template (txs={}, deposit_claims={})",
                    virtual_state.daa_score,
                    evm_template_data.transactions.len(),
                    evm_template_data.system_ops.len()
                );
            }
            kaspa_consensus_core::evm::EvmTemplateData::default()
        };
        let prepared_claims =
            crate::processes::evm::prepare_deposit_claims(&evm_template_data.system_ops, virtual_utxo_view, virtual_state.daa_score);

        // Snapshot only the requested coins under virtual_read. History
        // restoration and signature checks must run outside that lock.
        let is_booking = |tx: &Transaction| {
            tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
                && tx.payload.starts_with(booking::TAG)
        };
        let booking_snapshot = booking_parent.and_then(|tip| {
            let tx = txs.iter().find(|tx| is_booking(tx))?;
            let inputs = booking::fee_inputs(&tx.payload, tip).ok().and_then(|points| {
                let spent = txs.iter().flat_map(|t| t.inputs.iter().map(|i| i.previous_outpoint))
                    .collect::<std::collections::HashSet<_>>();
                let mut entries = std::collections::HashMap::new();
                for point in points {
                    if spent.contains(&point) || entries.insert(point, virtual_utxo_view.get(&point)?).is_some() {
                        return None;
                    }
                }
                Some(entries)
            });
            Some((tx, inputs))
        });
        let external_inputs = self.external_template_inputs(&virtual_state, &txs, virtual_utxo_view, exec_deadline);
        drop(virtual_read);
        let external_deferred = external_inputs.as_deref()
            .and_then(|inputs| self.deferred_external_requests(&virtual_state, inputs, exec_deadline))
            .ok_or_else(|| RuleError::LocalExecTemplateExpired.with_attestation_template_drops(&dropped_attestation_shards))?;
        drop(external_inputs);
        check_budget(&dropped_attestation_shards)?;

        if let Some((tx, inputs)) = booking_snapshot {
            let pruning = self.template_parent_pruning_guard_v1();
            self.check_prepared_template_parent_v1(&prepared).map_err(template_parent_fault_v1)?;
            let valid = role_parent.zip(inputs).is_some_and(|(state, mut entries)| {
                self.with_carrier_history(state, |history| {
                    booking::verify(&self.native_redemption_params_v33, history, state, &batch_point, tx, |out| {
                        entries.remove(&out).ok_or_else(|| std::io::ErrorKind::InvalidData.into())
                    }).is_ok() && entries.is_empty()
                })
            });
            drop(pruning);
            if !valid { defer_packet_rows(&mut txs, &mut calculated_fees, is_booking); }
        }

        if !external_deferred.is_empty() {
            defer_packet_rows(&mut txs, &mut calculated_fees, |tx| external_deferred.contains(&tx.id()));
        }

        // Later service and market deferrals can remove one member.
        retain_supplier_pair(&mut txs, &mut calculated_fees);
        check_budget(&dropped_attestation_shards)?;
        // Build the template
        self.build_block_template_from_prepared_virtual_state_v1(
            virtual_state,
            prepared,
            permits,
            template_bond_view,
            prepared_claims,
            miner_data,
            txs,
            calculated_fees,
            evm_template_data,
            dropped_attestation_shards,
            exec_tx,
        )
    }

    pub(crate) fn validate_block_template_transactions(
        &self,
        txs: &[Transaction],
        virtual_state: &VirtualState,
        utxo_view: &impl UtxoView,
    ) -> Result<(), RuleError> {
        // Search for invalid transactions
        let mut invalid_transactions = HashMap::new();
        let mut supplier_legs = minimal_supplier::Checked::new();
        for tx in txs.iter() {
            match self.validate_block_template_transaction(tx, virtual_state, utxo_view) {
                Ok(TemplateAdmission { supplier: Some(leg), .. }) => { supplier_legs.insert(tx.id(), *leg); }
                Ok(_) => {}
                Err(e) => { invalid_transactions.insert(tx.id(), e); }
            }
        }
        if !supplier_legs.is_empty() {
            let daa = virtual_state.daa_score;
            let parent = self.gc2_virtual_ledger_tip_v1(virtual_state).map_err(RuleError::LocalNativeCapacityUnavailable)?;
            let gate = self.palw_mempool_bond_gate(daa).map_err(|_| template_parent_fault_v1(PalwWeighFaultV2::NoOpinion))?;
            let (_, state) = gate.as_ref().and_then(|g| g.case_source_parent.as_ref())
                .filter(|(tip, _)| *tip == parent).ok_or_else(|| template_parent_fault_v1(PalwWeighFaultV2::NoOpinion))?;
            if !minimal_supplier::complete(txs, &supplier_legs, |leg, answer, reference| {
                minimal_supplier::eligible(&self.native_redemption_params_v33, state, daa, leg, answer, reference)
            }) {
                for tx in txs.iter().filter(|tx| supplier_legs.contains_key(&tx.id())) {
                    if let Some(input) = tx.inputs.first() {
                        invalid_transactions.insert(tx.id(), kaspa_consensus_core::errors::tx::TxRuleError::SpendsNonReleasableBond(
                            input.previous_outpoint));
                    }
                }
            }
        }
        if !invalid_transactions.is_empty() { Err(RuleError::InvalidTransactionsInNewBlock(invalid_transactions)) } else { Ok(()) }
    }

    pub(crate) fn build_block_template_from_virtual_state(
        &self,
        virtual_state: Arc<VirtualState>,
        // kaspa-pq narrow P0-1: the bond view + deposit-claim snapshot, both
        // captured in the SAME virtual generation as `virtual_state` by the caller
        // (under one read lock) — so the reward fan-out, the overlay commitment and
        // the EVM claim payload all reference one coherent generation.
        template_bond_view: ActiveBondView,
        prepared_claims: crate::processes::evm::PreparedDepositClaims,
        miner_data: MinerData,
        txs: Vec<Transaction>,
        calculated_fees: Vec<u64>,
        // kaspa-pq EVM Lane v0.4 (§15 step 6 / §16): own-payload inputs.
        evm_template_data: kaspa_consensus_core::evm::EvmTemplateData,
        // kaspa-pq DNS-finality (audit v24 H-5): shards the selection-loop classifier dropped,
        // forwarded into the `BlockTemplate` so the mining manager can reconcile the mempool.
        dropped_attestation_shards: Vec<kaspa_consensus_core::block::AttestationTemplateDrop>,
    ) -> Result<BlockTemplate, RuleError> {
        self.check_prefix_template(virtual_state.daa_score)?;
        // Audited callers have dropped their virtual UTXO guard and already
        // own the matching bond/claim snapshot. Alternate POVs remain legal.
        let pruning = self.template_parent_pruning_guard_v1();
        let prepared = self.prepare_template_parent_v1(&virtual_state).map_err(template_parent_fault_v1)?;
        drop(pruning);
        self.palw_source_bootstrap_template_preflight_v1(&virtual_state, &prepared)?;
        let permits = self.check_supplied_template_auth(
            &virtual_state,
            prepared.state.as_ref().filter(|_| prepared.checked.is_ok()).map(|(hash, state)| (*hash, &***state)),
            &txs,
            &evm_template_data,
        )?;
        if txs.iter().any(kaspa_consensus_core::palw_state_v2::moe3_order::provisional::is_order)
            && let Some(mut budget) = self.market_template_window_v1(&virtual_state)
            && !budget.as_mut().is_some_and(|w| {
                txs.iter().all(|tx| w.reserve_template_order_at(
                    tx, self.genesis.hash, virtual_state.daa_score, self.native_redemption_params_v33.palw_market_book_at(virtual_state.daa_score),
                ))
            })
        {
            return Err(RuleError::LocalNativeCapacityUnavailable(
                kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                    "MOE3 supplied template", "order terms outside the active listing or selected suffix unavailable or at capacity",
                )));
        }
        self.build_block_template_from_prepared_virtual_state_v1(
            virtual_state,
            prepared,
            permits,
            template_bond_view,
            prepared_claims,
            miner_data,
            txs,
            calculated_fees,
            evm_template_data,
            dropped_attestation_shards,
            false,
        )
    }

    fn build_block_template_from_prepared_virtual_state_v1(
        &self,
        virtual_state: Arc<VirtualState>,
        prepared: super::template_parent_snapshot_v1::PreparedTemplateParentV1,
        permits: Option<super::auth_limits::TemplatePermitQuote>,
        // kaspa-pq narrow P0-1: the bond view + deposit-claim snapshot, both
        // captured in the SAME virtual generation as `virtual_state` by the caller
        // (under one read lock) — so the reward fan-out, the overlay commitment and
        // the EVM claim payload all reference one coherent generation.
        template_bond_view: ActiveBondView,
        prepared_claims: crate::processes::evm::PreparedDepositClaims,
        miner_data: MinerData,
        mut txs: Vec<Transaction>,
        calculated_fees: Vec<u64>,
        // kaspa-pq EVM Lane v0.4 (§15 step 6 / §16): own-payload inputs.
        evm_template_data: kaspa_consensus_core::evm::EvmTemplateData,
        // kaspa-pq DNS-finality (audit v24 H-5): shards the selection-loop classifier dropped,
        // forwarded into the `BlockTemplate` so the mining manager can reconcile the mempool.
        dropped_attestation_shards: Vec<kaspa_consensus_core::block::AttestationTemplateDrop>,
        exec_tx: bool,
    ) -> Result<BlockTemplate, RuleError> {
        self.check_prefix_template(virtual_state.daa_score)?;
        // [`calc_block_parents`] can use deep blocks below the pruning point for this calculation, so we
        // need to hold the pruning lock.
        let _prune_guard = self.pruning_lock.blocking_read();
        self.check_prepared_template_parent_v1(&prepared).map_err(template_parent_fault_v1)?;
        self.palw_source_bootstrap_template_preflight_v1(&virtual_state, &prepared)?;
        // **The template's stamp, decided before anything is built on it** (`palw_template_stamp_v1`:
        // the median, H5's floor, and the lead cap's construction half). Past median time is the
        // exclusive lower bound for valid block time. **H5 (the clock floor): a template that steps the
        // clock on a beat's grant is stamped at or past the slot it consumes** — the header stage
        // refuses it otherwise (`ClockStepBeforeItsSlot`). Raised here rather than left to the miner
        // because every lane's template can be the step: on testnet-12 the first block of any lane
        // built after a granted beat carries the tick. Decided on the virtual's own clock decision —
        // the one this block's DAA score was computed from. **The lead cap**: such a step stamped past
        // this node's clock plus 132 s is refused by every header stage, so it is refused here.
        let lead_capped = self.palw_clock_lead_cap.is_some_and(|fence| fence.is_active(virtual_state.daa_score));
        let clock = if self.palw_clock_floor.is_some() || lead_capped {
            Some(self.window_manager.block_daa_window(&virtual_state.ghostdag_data)?.clock)
        } else {
            None
        };
        let now = self.template_now();
        let timestamp = self.palw_template_stamp_v1(clock, lead_capped, virtual_state.past_median_time, now)?;
        let timestamp = if let Some(policy) = self.exec_schedule_policy_at(virtual_state.daa_score) {
            let stamp = self.headers_store.get_timestamp(virtual_state.ghostdag_data.selected_parent)
                .map_err(|_| RuleError::MissingParents(vec![virtual_state.ghostdag_data.selected_parent]))?;
            let elapsed = if self.native_redemption_params_v33.palw_tx_profile_at(virtual_state.daa_score).is_some() {
                Some(self.exec_rate_clock_ms(virtual_state.ghostdag_data.selected_parent, &policy).map_err(Self::tx_template_time_error)?)
            } else { policy.rate_clock.elapsed_ms(stamp) };
            let calendar=if self.native_redemption_params_v33.palw_tb1_carriage.is_some_and(|r|r.reserved_control()) {
                let unavailable=|| Self::tx_template_time_error(kaspa_consensus_core::palw_state_v2::exec_carrier::LookupError::Local(
                    kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable));
                let state=self.palw_candidate_state_v2_checked(virtual_state.ghostdag_data.selected_parent).map_err(|_|unavailable())?;
                state.check_control_checkpoint(&self.native_redemption_params_v33).map_err(|_|unavailable())?;
                state.tb1_effective_schedule(&policy).map_err(|_|unavailable())?
            }else{policy.base_calendar()};
            let next = elapsed.and_then(|elapsed| calendar.control_slot(elapsed))
                .and_then(|slot| calendar.next_control_timestamp(slot))
                .ok_or_else(|| RuleError::BadPalwCommitmentShape("no advancing protected SCHEDULE slot".into()))?;
            let tx = self.native_redemption_params_v33.palw_tx_profile_at(virtual_state.daa_score);
            let proposed = base_recovery_stamp(
                timestamp.max(next),
                tx.is_some() && kaspa_consensus_core::palw_tx_profile::is_base(self.template_declared_algo(virtual_state.daa_score)),
                tx.is_some_and(|p| p.t13_market_1.is_some()),
                exec_tx,
                || self.tx_template_recovery_floor(virtual_state.ghostdag_data.selected_parent, virtual_state.daa_score),
            )?;
            if lead_capped && clock.is_some_and(|clock| clock.granted)
                && let Err(latest) = kaspa_consensus_core::palw_clock_cursor_v1::palw_clock_lead_admits_v1(proposed, now) {
                return Err(RuleError::ClockStepTemplateTooFarAhead(proposed, latest, proposed - latest));
            }
            proposed
        } else { timestamp };
        let pruning_point = self.pruning_point_store.read().pruning_point().unwrap();
        let header_pruning_point =
            self.pruning_point_manager.expected_header_pruning_point(virtual_state.ghostdag_data.to_compact()).pruning_point;
        // kaspa-pq Phase 10/11 (ADR-0009 Addendum B §B.4/§B.5): the validator
        // reward fan-out for this template. The template extends the current
        // tip, so the bond set as-of its selected parent is the `StakeBonds`
        // store snapshot (= state at the sink) — `initial_active_bond_view`.
        // Then compute the reward outputs with the SAME
        // `validator_reward_outputs_for_block` the validation path uses, so a
        // block mined from this template reproduces the coinbase byte-for-byte.
        // No-op on every current network (overlay dormant). The bond view is
        // captured by the caller in the template's virtual generation (narrow P0-1)
        // and passed in, not re-read here.
        //
        // kaspa-pq DNS-finality (E3/§6.2): the PRIMARY ineligible-shard drop now
        // happens AT SELECTION TIME in `build_block_template` (with reject/refill +
        // `calculated_fees` lockstep), so by the time this function runs on that path
        // `txs` already carries only eligible shards and the late `retain` finds
        // nothing — `calculated_fees` therefore stays 1:1 with `txs`. The `retain` is
        // retained ONLY for the alternate `test_block_builder` path, which passes a
        // pre-built `txs` (and an empty `calculated_fees`) without going through the
        // selection-loop classifier; there dropping a shard is harmless to fee
        // alignment (no fees are tracked). In debug builds we assert the post-state.
        self.retain_reward_eligible_attestation_shards(&mut txs, &template_bond_view, virtual_state.daa_score);
        // The §6.2 selection loop already aligns the two on the production path; assert
        // that invariant in debug builds (skipped when `calculated_fees` is the test
        // helper's empty sentinel, which legitimately does not track per-tx fees).
        debug_assert!(
            calculated_fees.is_empty() || calculated_fees.len() == txs.len(),
            "calculated_fees ({}) must stay 1:1 with non-coinbase txs ({}) after attestation-shard filtering",
            calculated_fees.len(),
            txs.len()
        );
        // kaspa-pq Phase 13 (ADR-0018 §F+§E): the §F carve + §E validator pool for
        // this template, computed identically to the validation path so a block
        // mined from this template reproduces the coinbase byte-for-byte. `None`/0
        // on every current network (overlay dormant).
        // ADR-0018 §F staged rollout: None (Stage 1) / bootstrap (Stage 2) / full
        // (Stage 3) selected by DAA, identically to the validation path — and past ADR-0126's fence
        // the full split lowered, through the one reader both paths call.
        let carve = self.fee_split_at(virtual_state.daa_score);
        let minimal_sources=self.minimal_source_blocks_v1(&virtual_state.ghostdag_data).map_err(Self::minimal_reward_error_v1)?;
        // **One PALW state, at the selected parent** (mainnet audit H-1 + testnet-11 2026-09-21).
        // The five reads below and the header root all ask about the SAME block the validator
        // reconstructs — virtual's selected parent — not the store tip. Walking from the tip is
        // empty when they agree (the common case, one cached materialization); when they do not,
        // stamping the tip would mine a block this node then disqualifies from virtual.
        let palw_at_selected_parent = prepared.state.as_ref();
        let palw_unentitled_blues = palw_at_selected_parent
            .as_ref()
            .map(|(_, state)| {
                self.palw_v2_unentitled_blues_checked_v1(
                    state,
                    &virtual_state.ghostdag_data,
                    &virtual_state.mergeset_non_daa,
                    &self.palw_v2_template_point(&virtual_state),
                )
            })
            .transpose()
            .map_err(PalwLocalTransitionFaultV1::into_rule_error_v1)?
            .unwrap_or_default();
        let validator_pool = carve.as_ref().map_or(0, |fs| {
            // The template computes the SAME set the validator will, from the same state it is
            // building on — a template whose pool disagreed with validation would build a coinbase
            // its own node then refuses.
            // No params means no V2 bundle, which means no entitlement question — and an `expect`
            // here panics every hash-only network's template, because the DNS carve this closure
            // computes exists on networks PALW does not.
            self.coinbase_manager.coinbase_validator_pool_with_minimal_sources_v1(
                &virtual_state.ghostdag_data,
                &virtual_state.mergeset_rewards,
                &virtual_state.mergeset_non_daa,
                fs,
                &palw_unentitled_blues,
                &self.palw_round_blocks_of(&virtual_state.ghostdag_data),
                &minimal_sources,
            )
        });
        let (validator_reward_outputs, _rewarded_keys, newly_included_stake, expected_stake) = self
            .validator_reward_outputs_for_block(
                &txs,
                &template_bond_view,
                virtual_state.daa_score,
                virtual_state.ghostdag_data.selected_parent,
                validator_pool,
            );
        let (newly_included_stake, expected_stake) = if self.dns_retired_at(virtual_state.daa_score) {
            palw_at_selected_parent.as_ref().map_or((0, 0), |(_, state)| {
                self.native_inclusion_ratio_with_state_v1(
                    &virtual_state.ghostdag_data,
                    &virtual_state.mergeset_non_daa,
                    &palw_unentitled_blues,
                    state,
                )
            })
        } else {
            (newly_included_stake, expected_stake)
        };
        // kaspa-pq ADR-0018 "本格版" (PoS-v2, Phase 4): append the reserve-drip outputs so a block
        // mined from this template reproduces the validated coinbase byte-for-byte. Reads the sink's
        // committed reserve balance (= the template's selected parent). Inert below the v2 fence.
        let mut validator_reward_outputs = validator_reward_outputs;
        if let Some(dns_params) = self.dns_params.as_ref() {
            let parent_balance = self.dns_reserve_balance_for_native_v1(virtual_state.ghostdag_data.selected_parent)?;
            let (drip_outputs, _) = self.reserve_drip_outputs(
                dns_params,
                virtual_state.daa_score,
                virtual_state.ghostdag_data.selected_parent,
                &template_bond_view,
                parent_balance,
            );
            validator_reward_outputs.extend(drip_outputs);
        }
        // ADR-0042 Decision 10, construction side. The selected parent is the block being built
        // on, so its queue is the same one the validating walk will read; appended last, matching
        // `verify_expected_utxo_state`'s order exactly. A template that got this wrong would mine
        // blocks its own node rejects.
        let palw_payouts = palw_at_selected_parent
            .as_ref()
            .map(|(_, state)| self.palw_v2_payout_outputs(state))
            .transpose()
            .map_err(RuleError::LocalNativeCapacityUnavailable)?
            .unwrap_or_default();
        // ADR-0042 Decision 10's funding side, construction path. The selected parent is the block
        // being built on, so its escrow is the one the validating walk will withhold. Computed from
        // the same state the payouts came from, so the two halves cannot disagree.
        let palw_escrow_withheld = palw_at_selected_parent
            .as_ref()
            .map(|(block, state)| {
                let daa = virtual_state.daa_score;
                self.moe3_award_withheld_checked_v1(state, *block, daa, &txs, self.palw_v2_escrow_withheld_at(state, *block, daa))
            })
            .transpose().map_err(Self::minimal_reward_error_v1)?
            .unwrap_or(0);
        // Launch blockers §8, construction side: the merged blues this template may not pay. Same
        // state, same question, same answer as the validating walk — a template that disagreed
        // would mine blocks its own node rejects.
        // B-1 (deep fence), construction side: the carve withheld from each OTHER merged block.
        // Same selected-parent state, same virtual ghostdag/non-DAA and same template point as the
        // validating walk resolves for the block this template becomes — so the withheld map, and
        // thus the coinbase, are byte-identical on both paths. Empty below the fence.
        // RFC-0009, construction side: how each merged V4 receipt block is split — same state, same virtual mergeset, same entitlement.
        let palw_receipt_v4_payouts = palw_at_selected_parent
            .as_ref()
            .map(|(_, state)| {
                self.palw_v2_receipt_v4_payouts(
                    state,
                    &virtual_state.ghostdag_data,
                    &virtual_state.mergeset_non_daa,
                    &palw_unentitled_blues,
                )
            })
            .unwrap_or_default();
        let palw_merged_escrow_withheld = palw_at_selected_parent
            .as_ref()
            .map(|(_, state)| {
                self.palw_v2_merged_escrow_withheld_checked_v1(
                    state,
                    &virtual_state.ghostdag_data,
                    &virtual_state.mergeset_non_daa,
                    &self.palw_v2_template_point(&virtual_state),
                )
            })
            .transpose()
            .map_err(PalwLocalTransitionFaultV1::into_rule_error_v1)?
            .unwrap_or_default();
        // **RFC-0008 v2: the anchor trailer the covered EXEC blocks need.** Virtual accepted them (they are in its reds), so the block
        // built on it must say which heads it covers or its own validation would recompute a different UTXO state. Carried by the
        // miner data's extra bytes, after the miner's tag.
        let coinbase_miner_data = match self
            .palw_exec_v2_virtual_anchor
            .lock()
            .clone()
            .filter(|(selected_parent, _)| *selected_parent == virtual_state.ghostdag_data.selected_parent)
            .filter(|_| self.palw_exec_v2_active_at(virtual_state.daa_score))
        {
            Some((_, anchor)) => {
                match kaspa_consensus_core::palw_exec_v2_anchor::palw_exec_v2_anchor_append(&miner_data.extra_data, &anchor) {
                    Ok(extra) => MinerData::new(miner_data.script_public_key.clone(), extra),
                    Err(_) => miner_data.clone(),
                }
            }
            None => miner_data.clone(),
        };
        let minimal_source=palw_at_selected_parent.as_ref().map(|(_,state)|
            self.minimal_source_for_miner_v1(state,virtual_state.daa_score,
                &coinbase_miner_data.script_public_key,coinbase_miner_data.extra_data.as_ref()))
            .transpose().map_err(Self::minimal_reward_error_v1)?.flatten();
        let recovery_base = self.native_redemption_params_v33.palw_tx_profile_at(virtual_state.daa_score).is_some()
            && kaspa_consensus_core::palw_tx_profile::is_base(self.template_declared_algo(virtual_state.daa_score));
        let own_subsidy = minimal_source.map_or_else(
            || if recovery_base { 0 } else { self.coinbase_manager.calc_block_subsidy(virtual_state.daa_score) },
            |q| q.nominal_sompi,
        );
        let coinbase = self
            .coinbase_manager
            .expected_coinbase_transaction_with_minimal_sources_v1(
                virtual_state.daa_score,
                own_subsidy,
                coinbase_miner_data,
                &virtual_state.ghostdag_data,
                &virtual_state.mergeset_rewards,
                &virtual_state.mergeset_non_daa,
                validator_reward_outputs.iter().chain(palw_payouts.iter()),
                carve.as_ref(),
                (newly_included_stake, expected_stake),
                palw_escrow_withheld,
                &palw_unentitled_blues,
                self.palw_state_params_v2.is_some(),
                &palw_merged_escrow_withheld,
                // ADR-0125: the merged round blocks, whose fees go to their payouts.
                &self.palw_round_blocks_of(&virtual_state.ghostdag_data),
                // RFC-0009: the merged V4 receipt blocks' split payouts.
                &palw_receipt_v4_payouts,
                &minimal_sources,
            )
            .map_err(|why| match why {
                kaspa_consensus_core::errors::coinbase::CoinbaseError::LocalNativeCapacityUnavailable(why) => {
                    RuleError::LocalNativeCapacityUnavailable(why)
                }
                why => RuleError::BadCoinbasePayload(why),
            })?;
        // **The coinbase is fixed HERE, before `evm_template_fields` commits the lane** (phase2-plan
        // §5.4, F6): the lane never reads the block's own coinbase, so the vesting mints and seat
        // pay it renders need no re-commit — and a later edit of these outputs must re-derive the
        // lane (`palw_v2_payout_outputs`' rules). T50 (`p2_evm_twin`) holds build == validate with
        // the lane as shipped over mint-carrying attempts and a restamped heartbeat.
        txs.insert(0, coinbase.tx);
        // kaspa-pq EVM Lane v0.4 (§4.3/§15): the template declares the
        // fork-correct header version — v2 (two EVM commitments) at/after
        // activation, v1 before (mirrors the check_header_version rule).
        let version = if virtual_state.daa_score >= self.evm_activation_daa_score {
            kaspa_consensus_core::constants::EVM_HEADER_VERSION
        } else {
            BLOCK_VERSION
        };
        let parents_by_level = self.parents_manager.calc_block_parents(pruning_point, &virtual_state.parents);
        let hash_merkle_root = calc_hash_merkle_root(txs.iter());

        let accepted_id_merkle_root = self
            .calc_accepted_id_merkle_root(virtual_state.accepted_tx_ids.iter().copied(), virtual_state.ghostdag_data.selected_parent);
        let utxo_commitment = virtual_state.multiset.clone().finalize();
        let header = Header::new_finalized(
            version,
            parents_by_level,
            hash_merkle_root,
            accepted_id_merkle_root,
            utxo_commitment,
            timestamp,
            virtual_state.bits,
            0,
            // kaspa-pq ADR-0007: the template declares the network-correct Layer-1 algo for this
            // DAA score — PALW LLM (algo_id = 4) once activated, else BLAKE2b-512 ∥ SHA3-512 (3)
            // once activated, else kHeavyHash (1).
            {
                let declared = self.template_declared_algo(virtual_state.daa_score);
                // **ADR-0072 SA-4: past the fence, the template declares the OPEN attempt lane.**
                //
                // The cascade above cannot know about a top-level fence, and a producer that kept
                // stamping algo-6 past the fence would build blocks its own validator refuses —
                // the chain would stop at the fence rather than cross it. Only the attempt id is
                // rewritten: the receipt and heartbeat lanes are other fences' business.
                let lane = kaspa_consensus_core::pow_layer0::PalwAttemptLaneV1::from_fence(
                    self.palw_attempt_activation.map(|fence| fence.is_active(virtual_state.daa_score)),
                );
                if kaspa_consensus_core::pow_layer0::is_palw_attempt_algo_id(declared) { lane.attempt_algo_id() } else { declared }
            },
            virtual_state.daa_score,
            virtual_state.ghostdag_data.blue_work,
            virtual_state.ghostdag_data.blue_score,
            header_pruning_point,
        );
        // The first active template already needs its v3 identity for the ordinary
        // producer projection. Its initial order is the executed virtual fold's
        // commitment. Projection subsequently verifies the actual candidate body.
        let header = if let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile_at(virtual_state.daa_score) {
            let unavailable = |reason: &str| RuleError::LocalNativeCapacityUnavailable(
                kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>("GC2 template header", reason),
            );
            let (_, published, sidecar) = self.lkg_virtual_state.load_gc2_versioned();
            let row = sidecar.ok_or_else(|| unavailable("virtual publication is missing"))?;
            if !Arc::ptr_eq(&published, &virtual_state)
                || self.gc2_virtual_sidecar_v1().map_err(RuleError::LocalNativeCapacityUnavailable)? != Some(row)
            {
                return Err(unavailable("virtual publication changed during header construction"));
            }
            row.check_view(profile, &virtual_state).map_err(|why| unavailable(&why.to_string()))?;
            let (parent, state) = prepared.state.as_ref().ok_or_else(|| unavailable("prepared PALW parent is missing"))?;
            if *parent != row.ledger_tip || self.palw_committed_root_v1(state) != row.parent_palw_commitment
                || !header.direct_parents().contains(parent)
            {
                return Err(unavailable("prepared parent differs from the executed virtual fold"));
            }
            let mut header = header;
            header.version = kaspa_consensus_core::header::GC2_HEADER_VERSION;
            header.with_gc2_extension(kaspa_consensus_core::header::Gc2HeaderExtension {
                contract_id: profile.id(),
                security_parent: row.ledger_tip,
                ordered_acceptance_root: row.effective_order,
            }).map_err(|why| unavailable(&why.to_string()))?
        } else {
            header
        };
        // kaspa-pq EVM Lane v0.4 (§15): on an evm-active template, execute the
        // mergeset acceptance NOW (the producer-side run of the exact verifier
        // code) and commit both EVM header fields. The own payload is empty
        // until the EVM mempool lands (§16 phase) — its (non-zero) hash is
        // still committed. Inert (returns the header unchanged) pre-activation.
        let (header, evm_payload, stale_evm_claims) = self
            .evm_template_fields(header, &virtual_state, evm_template_data, prepared_claims, permits)
            .map_err(|err| err.with_attestation_template_drops(&dropped_attestation_shards))?;
        // kaspa-pq ADR-0022: commit the DNS/PoS-v2 overlay snapshot as-of the template's
        // selected parent (the sink) — the SAME `compute_overlay_snapshot` the validation
        // path re-derives, so a block mined from this template reproduces the
        // `overlay_commitment_root` byte-for-byte (construction == validation). Inert
        // (header unchanged) when the overlay is dormant. Appended after the EVM fields;
        // `with_overlay_commitment` re-finalizes over the full preimage.
        let header = if self.dns_params.is_some() {
            let overlay_root =
                self.compute_overlay_snapshot(virtual_state.ghostdag_data.selected_parent, &template_bond_view)?.commitment_root();
            header.with_overlay_commitment(overlay_root)
        } else {
            header
        };
        // ADR-0042 Unit C step 5: ConsensusV2 commits the selected parent's state
        // with the same function as validation. Preparation returns a local error
        // if that state is unavailable. Modes without a V2 bundle leave the root unset.
        let header = match palw_at_selected_parent.as_ref() {
            Some((_, parent_state)) => {
                // The PARENT's root: what this block's transition starts from. Non-circular by
                // construction — it is the selected parent's post-transition state, fixed before
                // this header exists, so stamping it cannot move the hash it would then have to
                // match. Not the store tip: that row can stand one or more blocks away from this
                // template's selected parent (testnet-11 2026-09-21 `df80394b`).
                header.with_palw_state_root(self.palw_committed_root_v1(parent_state))
            }
            None => header,
        };
        let selected_parent_hash = if header.version == kaspa_consensus_core::header::GC2_HEADER_VERSION {
            header.gc2_extension.security_parent
        } else {
            virtual_state.ghostdag_data.selected_parent
        };
        let selected_parent_timestamp = self.headers_store.get_timestamp(selected_parent_hash).unwrap();
        let selected_parent_daa_score = self.headers_store.get_daa_score(selected_parent_hash).unwrap();
        let mut template_block = MutableBlock::new(header, txs);
        template_block.evm_payload = evm_payload;
        let mut template = BlockTemplate::new(
            template_block,
            miner_data,
            coinbase.has_red_reward,
            coinbase.miner_script_output_indices,
            selected_parent_timestamp,
            selected_parent_daa_score,
            selected_parent_hash,
            calculated_fees,
            stale_evm_claims,
            dropped_attestation_shards,
        )
        .with_coinbase_allocation_v2(coinbase.allocation_v2);
        self.prepare_standard_panel_close(&mut template, &virtual_state)?;
        Ok(template)
    }

    /// The ordinary producer can win the exact PANEL height before a heartbeat.
    /// Bind the provider's verified intake to that same parent before any work
    /// is drawn. Leave explicit miner data and other primary carriers alone.
    fn prepare_standard_panel_close(&self, template: &mut BlockTemplate, warm: &VirtualState) -> Result<(), RuleError> {
        use kaspa_consensus_core::palw_tb1::panel_policy::PANEL_CLOSE_TAG;
        let daa = template.block.header.daa_score;
        if !template.miner_data.extra_data.is_empty()
            || self.palw_tb1_panel_policy_at(daa).is_none()
            || !template.block.transactions.iter().skip(1).any(|tx| {
                tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
                    && tx.payload.starts_with(PANEL_CLOSE_TAG)
            })
        {
            return Ok(());
        }
        // Shared marker selection checks competing carriers, the active profile,
        // original EXEC and assignment signatures. It never adapts the lane,
        // changes the timestamp, or grants any work or subsidy.
        self.set_tb1_heartbeat_marker(template, warm, &mut Default::default())?;
        if template.miner_data.extra_data.is_empty() {
            return Ok(());
        }
        template.reserve_current_coinbase_change_v2().map_err(RuleError::LocalNativeCapacityUnavailable)?;
        let coinbase = &mut template.block.transactions[0];
        let payload = self.coinbase_manager
            .modify_coinbase_payload(std::mem::take(&mut coinbase.payload), &template.miner_data)
            .map_err(RuleError::BadCoinbasePayload)?;
        self.coinbase_manager.check_payload_len_at(&payload, self.palw_exec_v2_active_at(daa))
            .map_err(RuleError::BadCoinbasePayload)?;
        coinbase.payload = payload;
        coinbase.finalize();
        template.block.header.hash_merkle_root = calc_hash_merkle_root(template.block.transactions.iter());
        template.block.header.finalize();
        Ok(())
    }
}
