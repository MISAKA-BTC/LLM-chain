//! Reauthenticate a selected dealer's original paid funding before the worker
//! opens private custody. Archived rows identify inputs; accepted history grants
//! authority. Missing history remains retryable and never falls back to a grant.
use super::{Consensus, reader_store_io_error as history_error};
use kaspa_consensus_core::{
    BlockHash,
    api::ConsensusApi,
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::gc2_dealer_publication::{Gc2DealerContext, Gc2PublicationAction},
    palw_state_v2::{
        PalwChainStateV2,
        gc2_dealer_lifecycle::{plan2::uses_conditional_funding, plan2_history::VerifiedPlanOrigin},
    },
    palw_tb1::vss_public::gc2::{Gc2VssHistory, Gc2VssLimits, Gc2VssStage},
};
use std::io::{self, Error, ErrorKind};

impl Consensus {
    pub(super) fn gc2_verify_funding_at_v1(&self, tip: BlockHash, slot: BlockHash) -> io::Result<bool> {
        Ok(self.with_gc2_funding_at_v1(tip, slot, |_, _, _| Ok(()))?.is_some())
    }

    // The callback may derive data from the original checked funding. Its
    // result only escapes after the outer import/pruning generation recheck.
    fn with_gc2_funding_at_v1<T>(
        &self,
        tip: BlockHash,
        slot: BlockHash,
        read: impl FnOnce(&PalwChainStateV2, &Gc2DealerContext, Option<VerifiedPlanOrigin>) -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        self.virtual_processor.gc2_checked_history_read_v1(|| {
            self.read_holder_state(tip, |state, _| {
                let Some(context) = state.gc2_publication_context(&self.config.params, tip, slot)? else {
                    return Ok(None);
                };
                if state.gc2_consensus_fault_receipt(context.profile().id())?.is_some() {
                    return Ok(None);
                }
                let (plan_owner, origin) = if let Some(plan) = context.plan_authorization() {
                    let plan_block = plan.accepted_block;
                    let plan_link = self.virtual_processor.gc2_accepted_link_checked_v1(plan_block)?;
                    let original_plan = self.virtual_processor.palw_historical_parent_checked_v1(&plan_link)?;
                    let checked = (|| -> io::Result<VerifiedPlanOrigin> {
                        let limits = context.profile().manifest().history;
                        let location = self
                            .acceptance_data_store
                            .with_gc2_acceptance_v1(plan_block, limits, |acceptance| context.plan_source(acceptance))
                            .map_err(history_error)??
                            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "PLAN2 authorization lost its source"))?;
                        let body = self.virtual_processor.qf1_source_block_at(state, location.source_block).map_err(history_error)?;
                        let origin = self
                            .acceptance_data_store
                            .with_gc2_acceptance_v1(plan_block, limits, |acceptance| context.read_plan_origin(acceptance, &body))
                            .map_err(history_error)??
                            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "PLAN2 source lost its authorization"))?;
                        origin.verify(self, original_plan.state())
                    })();
                    self.virtual_processor.check_palw_historical_state_v1(&original_plan)?;
                    (Some(original_plan), Some(checked?))
                } else {
                    (None, None)
                };
                let accepted = context.authorization().accepted_block;
                let link = self.virtual_processor.gc2_accepted_link_checked_v1(accepted)?;
                let original = self.virtual_processor.palw_historical_parent_checked_v1(&link)?;

                // The store validates the raw extent and reserves memory BEFORE
                // decoding. Do not replace this with the unbounded generic getter.
                let limits = context.profile().manifest().history;
                let verified = (|| -> io::Result<()> {
                    let location = self
                        .acceptance_data_store
                        .with_gc2_acceptance_v1(accepted, limits, |acceptance| context.funding_source(acceptance))
                        .map_err(history_error)??;
                    let source = self.virtual_processor.qf1_source_block_at(state, location.source_block).map_err(history_error)?;
                    self.acceptance_data_store
                        .with_gc2_acceptance_v1(accepted, limits, |acceptance| {
                            context.verify_funding_origin(self, original.state(), acceptance, &source).map(|_| ())
                        })
                        .map_err(history_error)??;
                    Ok(())
                })();
                // Keep the actual parent owner through the last signature check.
                // A mixed import/pruning generation is retryable even if a partial
                // read produced an apparent mismatch.
                self.virtual_processor.check_palw_historical_state_v1(&original)?;
                if let Some(owner) = &plan_owner {
                    self.virtual_processor.check_palw_historical_state_v1(owner)?;
                }
                verified?;
                read(state, &context, origin).map(Some)
            })
        })
    }

    pub(super) fn gc2_stage_funding_at_v1(
        &self,
        tip: BlockHash,
        slot: BlockHash,
        payload: &[u8],
        input: kaspa_consensus_core::tx::TransactionOutpoint,
    ) -> io::Result<Option<kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::Gc2StageFunding>> {
        self.with_gc2_funding_at_v1(tip, slot, |state, context, origin| {
            let Some(origin) = origin else { return Ok(None) };
            if !kaspa_consensus_core::palw_gc2::shared_court_schedule::is_shared_id_for_params(
                &self.config.params,
                context.terms().capacity_policy,
            ) {
                return context.stage_funding(&self.config.params, self, state, &origin, payload, input);
            }
            // The signed carrier will be placed in the candidate source block.
            // Its DAA can differ from the selected parent used for VSS history.
            let (generation, candidate, published) = self.lkg_virtual_state.load_gc2_versioned();
            let row = published.ok_or_else(|| Error::new(ErrorKind::WouldBlock, "current GC2 source unavailable"))?;
            row.check_view(context.profile(), &candidate).map_err(history_error)?;
            if row.ledger_tip != tip {
                return Err(ErrorKind::WouldBlock.into());
            }
            let quote = context.stage_funding_at(
                &self.config.params,
                self,
                state,
                &origin,
                payload,
                input,
                candidate.ghostdag_data.blue_score,
                candidate.daa_score,
            );
            if self.lkg_virtual_state.load_versioned().0 != generation {
                return Err(ErrorKind::WouldBlock.into());
            }
            quote
        })
        .map(Option::flatten)
    }

    pub(super) fn gc2_public_vss_at_v1(&self, tip: BlockHash, slot: BlockHash) -> io::Result<Option<Gc2VssHistory>> {
        self.with_gc2_funding_at_v1(tip, slot, |state, context, _| {
            if context.plan_authorization().is_none() {
                return Ok(None);
            }
            let point = self.get_header(tip).map_err(|e| Error::new(ErrorKind::WouldBlock, e.to_string()))?;
            if point.hash != tip || kaspa_consensus_core::hashing::header::hash(&point) != tip {
                return Err(Error::new(ErrorKind::InvalidData, "GC2 VSS selected header commitment differs"));
            }
            let stage = if let Some(stage) = context.public_vss_stage(state, point.blue_score, point.daa_score)? {
                stage
            } else if context.plan_authorization().is_some_and(|p| uses_conditional_funding(p.version))
                && point.daa_score < context.grant().round.deadline_exclusive_daa
                && (if context.event_calendar() {
                    state.gc2_event_stage_state(context.terms().reservation)?.is_some_and(|events| events.closed[3].is_some())
                } else {
                    point.daa_score > context.terms().stages[3].deadline_daa
                })
            {
                Gc2VssStage::Qualified
            } else {
                return Ok(None);
            };
            read_public_history(self, state, context, stage).map(Some)
        })
        .map(Option::flatten)
    }

    pub(super) fn gc2_publication_payload_at_v1(
        &self,
        tip: BlockHash,
        slot: BlockHash,
        action: Gc2PublicationAction,
    ) -> io::Result<Option<Vec<u8>>> {
        self.with_gc2_funding_at_v1(tip, slot, |state, context, _| {
            if context.plan_authorization().is_none_or(|p| !uses_conditional_funding(p.version)) {
                return Ok(None);
            }
            kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::reference_payload(
                &self.config.params,
                self,
                state,
                tip,
                slot,
                action,
            )
        })
        .map(Option::flatten)
    }
}

fn read_public_history(
    native: &Consensus,
    state: &PalwChainStateV2,
    context: &Gc2DealerContext,
    stage: Gc2VssStage,
) -> io::Result<Gc2VssHistory> {
    let acceptance = context.profile().manifest().history;
    let limits = Gc2VssLimits {
        max_blocks: acceptance.max_parent_reads as usize,
        max_records: acceptance.max_accepted_transactions as usize,
        acceptance,
    };
    context.read_vss(native, state, context.parent(), stage, limits).map_err(history_error_io)
}
fn history_error_io(why: NativeDecodeErrorV1<io::Error>) -> io::Error {
    match why {
        NativeDecodeErrorV1::Resource(why) => Error::new(ErrorKind::WouldBlock, why.to_string()),
        NativeDecodeErrorV1::Decode(why) => why,
    }
}
