//! Observe the recorded evaluation vote only. Court, Final and payout have
//! their own conditions, even when the vote is on the selected history.
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    block::Block,
    errors::consensus::ConsensusError,
    palw_fast_worker_v1::current,
    palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        panel_reply_carrier::{PanelReplayDuty, actor_id},
        qf1_original_carrier::authenticate_certified_original,
        verify_accepted_body,
    },
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use std::io;

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn history(error: ConsensusError) -> io::Error {
    match error {
        ConsensusError::BlockNotFound(_) | ConsensusError::MissingData(_) | ConsensusError::HeaderNotFound(_) => {
            io::Error::new(io::ErrorKind::WouldBlock, error)
        }
        ConsensusError::InvalidBlock(_) => io::Error::new(io::ErrorKind::InvalidData, error),
        other => other.into_history_io_v1(),
    }
}

fn body(native: &dyn ConsensusApi, id: Hash64) -> io::Result<Block> {
    let result = match native.get_block(id) {
        Err(ConsensusError::BlockNotFound(missing)) if missing == id => native.palw_qf1_source_body(id),
        other => other,
    };
    let block = result.map_err(|error| match error {
        ConsensusError::BlockNotFound(other) if other != id => invalid("history returned an unrelated missing block"),
        other => history(other),
    })?;
    verify_accepted_body(&block, id).map_err(|error| match error {
        NativeDecodeErrorV1::Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why),
        NativeDecodeErrorV1::Decode(()) => invalid("evaluation history header or transaction root differs"),
    })?;
    Ok(block)
}

// This view contains no database guard. It can cross the gap between
// releasing a holder session and launching a queued replay.
#[derive(Clone, Copy)]
pub(super) struct Publication {
    tip: Hash64,
    pub(super) epoch: u64,
    pub(super) generation: u64,
}

impl Publication {
    pub(super) fn capture(native: &dyn ConsensusApi, tip: Hash64) -> io::Result<Self> {
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let (status, stable) = native.pruning_import_status().map_err(io::Error::other)?;
        if !stable || status.active.is_some() || status.utxos_started || status.utxos_imported {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let publication = Self { tip, epoch: status.epoch, generation };
        publication.check(native)?;
        Ok(publication)
    }

    pub(super) fn check(self, native: &dyn ConsensusApi) -> io::Result<()> {
        current(native, self.tip, self.epoch)?;
        if native.palw_producer_read_generation_v1() != Some(self.generation) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }

    // Recheck even absence and errors. A changed snapshot must never
    // authorize another send or make a missing page a permanent failure.
    pub(super) fn read<T>(self, native: &dyn ConsensusApi, read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        self.check(native)?;
        let result = read();
        self.check(native)?;
        result
    }

    // Only a wait *inside* the replay worker may have staged a command.
    // Keep waits from the surrounding snapshot checks on the error path.
    pub(super) fn poll<T>(self, native: &dyn ConsensusApi, read: impl FnOnce() -> io::Result<T>) -> io::Result<Option<T>> {
        self.read(native, || match read() {
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => Ok(None),
            result => result.map(Some),
        })
    }

    pub(super) fn can_launch(self, native: &dyn ConsensusApi, current_instance: impl Fn() -> bool) -> bool {
        current_instance() && self.check(native).is_ok() && current_instance()
    }
}

fn selected<T>(native: &dyn ConsensusApi, tip: Hash64, read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    Publication::capture(native, tip)?.read(native, read)
}

fn check_reference(block: &Block, expected: Moe2AwardReference, context: &[u8]) -> io::Result<()> {
    let source = Moe2AwardSource::from_transactions(block.transactions.iter()).map_err(|e| invalid(e.reason()))?;
    if source.reference != expected || source.registration_context().is_some_and(|supplied| supplied != context) {
        return Err(invalid("evaluation vote differs from the signed Original reference"));
    }
    Ok(())
}

struct Evaluation<'a> {
    native: &'a dyn ConsensusApi,
    state: &'a PalwChainStateV2,
    tip: Hash64,
    draw: PanelReplayDuty,
    actor: Hash64,
}

impl<'a> Evaluation<'a> {
    fn open(native: &'a dyn ConsensusApi, state: &'a PalwChainStateV2, tip: Hash64, claim: Hash64, actor: Hash64) -> io::Result<Self> {
        if state.last_point().is_none_or(|point| point.block != tip) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let draw = state.qf1_panel_draw(claim).ok_or(io::ErrorKind::WouldBlock)?;
        let receipt = state.qf1_original_receipt(claim).ok_or(io::ErrorKind::WouldBlock)?;
        if state.qf1_evaluation_actor(claim) != Some(actor)
            || state.qf1_deadlines(claim).is_some()
            || state.qf1_bmr1_requires_consent(claim)
            || receipt != (draw.original_block, draw.deadline)
            || draw.original != claim
            || draw.selected.as_slice() != [actor]
        {
            return Err(invalid("expected the selected non-paying evaluation actor"));
        }
        Ok(Self { native, state, tip, draw, actor })
    }

    // Use the same selected registration both when constructing the pair
    // and when validating its later inclusion. A reply cannot supply a duty.
    fn authenticate(&self, parent: Hash64, reply: Option<&Block>) -> io::Result<Moe2AwardReference> {
        let (native, state, tip, draw, actor) = (self.native, self.state, self.tip, &self.draw, self.actor);
        let (claim, receipt, deadline) = (draw.original, draw.original_block, draw.deadline);
        if !native.is_chain_ancestor_of(receipt, parent).map_err(history)?
            || !native.is_chain_ancestor_of(draw.certificate, parent).map_err(history)?
        {
            return Err(invalid("evaluation receipt or PANEL certificate off selected history"));
        }
        let original = body(native, receipt)?;
        let source = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|e| invalid(e.reason()))?;
        let reference = source.reference;
        if reference.claim != claim
            || state.qf1_source_close(claim).is_some_and(|close| close != reference.close)
            || !native.palw_coinbase_commits_to(draw.chain, receipt, &claim.as_bytes()).map_err(history)?
        {
            return Err(invalid("different selected evaluation Original"));
        }
        let (indexed, intake) = state.qf1_original_for_slot(reference.close, reference.slot)?.ok_or(io::ErrorKind::WouldBlock)?;
        let (accepted, certificate) = state.read_certified_exec(tip, reference.close)?;
        if !native.is_chain_ancestor_of(reference.close, certificate.certificate()).map_err(history)?
            || !native.is_chain_ancestor_of(certificate.certificate(), receipt).map_err(history)?
            || accepted.selected_parent() != native.get_ghostdag_data(reference.close).map_err(history)?.selected_parent
        {
            return Err(invalid("evaluation EXEC close and certificate outside receipt history"));
        }
        let close = body(native, reference.close)?;
        let (_, registration, funding, context) =
            authenticate_certified_original(&draw.chain, state, source, &close, &original).map_err(invalid)?;
        if !registration.is_qf1_evaluation_only()
            || actor == actor_id(&MLDSA87VerificationKey::new(*registration.owner))
            || (indexed, intake.original_block, intake.deadline) != (claim, receipt, deadline)
            || registration.deadline_exclusive_daa != deadline
            || intake.registration.as_bytes() != registration.key
            || intake.funding_ref.as_bytes() != funding
        {
            return Err(invalid("evaluation vote differs from the certified non-paying registration"));
        }
        if let Some(block) = reply {
            check_reference(block, reference, context)?;
        }
        Ok(reference)
    }
}

pub(super) fn reference(
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    tip: Hash64,
    claim: Hash64,
    actor: Hash64,
) -> io::Result<Moe2AwardReference> {
    selected(native, tip, || {
        let evaluation = Evaluation::open(native, state, tip, claim, actor)?;
        if state.qf1_panel_approval_checked(claim)?.is_some() || !state.qf1_evaluation_reply_open(claim) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        evaluation.authenticate(tip, None)
    })
}

pub(super) fn approval(
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    tip: Hash64,
    claim: Hash64,
    actor: Hash64,
) -> io::Result<Option<Hash64>> {
    selected(native, tip, || {
        let evaluation = Evaluation::open(native, state, tip, claim, actor)?;
        let Some(id) = state.qf1_panel_approval_checked(claim)? else { return Ok(None) };
        let approval = body(native, id)?;
        let parent = native.get_ghostdag_data(id).map_err(history)?.selected_parent;
        if parent == id
            || !approval.header.direct_parents().contains(&parent)
            || !native.is_chain_ancestor_of(id, tip).map_err(history)?
        {
            return Err(invalid("evaluation vote off selected history"));
        }
        evaluation.authenticate(parent, Some(&approval))?;
        let draw = &evaluation.draw;
        let marker = draw.verify_signed_replies(&approval).map_err(|_| invalid("invalid or late evaluation approval"))?;
        if !native.palw_coinbase_commits_to(draw.chain, id, &marker).map_err(history)? {
            return Err(invalid("evaluation approval is missing its selected commitment"));
        }
        Ok(Some(id))
    })
}

#[cfg(test)]
mod tests;
