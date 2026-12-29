//! New Job issuance is priced from actual native CCU and finalized paid fees.
//! Both template and accepting fold read the same selected-state authority.
use super::*;
use kaspa_consensus_core::{
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::{PalwChainStateV2,moe3_award::gc2_confirmation::MinimalSourceWatchV1,minimal_review_fee::MinimalReviewRewardQuoteV1},
    palw_minimal_reward_v1,
};
use std::io;
use kaspa_consensus_core::{
    palw_state_v2::moe3_award::gc2_confirmation::MinimalRewardSourceProofV1,
    pq_accounts::auth_limits::with_source_preparation,
};
use kaspa_consensus_core::{BlockHashSet,palw_native_resource_v1::{NativeDemandLeaseV1,reserve_native_requests_v1}};
use crate::model::stores::ghostdag::GhostdagData;

/// Borrowed by construction and comparison, never persisted in BlockRewardData.
/// Its native allocation reservation stays live through the whole coinbase fold.
pub(in crate::pipeline::virtual_processor) struct MinimalSourceBlocksV1{
    blocks:BlockHashSet,
    _lease:Option<NativeDemandLeaseV1>,
}
impl std::ops::Deref for MinimalSourceBlocksV1{
    type Target=BlockHashSet;
    fn deref(&self)->&Self::Target{&self.blocks}
}
fn invalid(why:impl std::fmt::Display)->io::Error{
    io::Error::new(io::ErrorKind::InvalidData,why.to_string())
}
impl VirtualStateProcessor{
    pub(crate) fn minimal_source_quote_v1(&self,state:&PalwChainStateV2,
        reference:Moe2AwardReference,daa:u64)->io::Result<Option<MinimalReviewRewardQuoteV1>>{
        let mut local = self.transaction_validator.source_auth_meter(daa);
        with_source_preparation(local.as_mut(), || state.with_final_reads(||
            self.minimal_source_quote_checked_v1(state, reference, daa, None, None)))?
    }

    /// The quote already resolves a current, authenticated proof. Preserve
    /// it for this award only; Award::from_work still checks its binding.
    pub(in crate::pipeline::virtual_processor) fn minimal_award_quote_v1(
        &self, state: &PalwChainStateV2, reference: Moe2AwardReference, daa: u64,
    ) -> io::Result<(Option<MinimalReviewRewardQuoteV1>, Option<MinimalRewardSourceProofV1>)> {
        let mut proof = None;
        let quote = self.minimal_source_quote_checked_v1(state, reference, daa, None, Some(&mut proof))?;
        if quote.is_some() != proof.is_some() {
            return Err(invalid("minimal award quote and selected proof differ"));
        }
        Ok((quote, proof))
    }

    pub(crate) fn minimal_source_watch_v1(&self,state:&PalwChainStateV2,
        reference:Moe2AwardReference,daa:u64)->io::Result<MinimalSourceWatchV1>{
        let mut watch = MinimalSourceWatchV1::AwaitingBasis;
        let quote = self.minimal_source_quote_checked_v1(state,reference,daa,Some(&mut watch),None)?;
        Ok(quote.map_or(watch, MinimalSourceWatchV1::Ready))
    }

    fn minimal_source_quote_checked_v1(&self,state:&PalwChainStateV2,
        reference:Moe2AwardReference,daa:u64, watch: Option<&mut MinimalSourceWatchV1>,
        proof: Option<&mut Option<MinimalRewardSourceProofV1>>)
        ->io::Result<Option<MinimalReviewRewardQuoteV1>>{
        let Some(amount)=state.minimal_review_nominal_reward(reference.claim)? else{return Ok(None)};
        let profile=self.native_redemption_params_v33.palw_fast_final600_at(daa)
            .ok_or_else(||invalid("minimal reward source has no adopted profile"))?;
        profile.validate_native_activation().map_err(invalid)?;
        // The Job's five-way split owns this amount. The transient marked
        // source set excludes only its subsidy from the legacy block carve.
        state.moe3_template_original(reference,daa,self.native_redemption_params_v33.palw_current_protocol_cut())
            .map_err(invalid)?;
        if let Some(observation) = watch {
            if !self.observe_minimal_reward_source_v1(state,&reference,daa,observation)? {
                return Ok(None);
            }
        } else if let Some(slot) = proof {
            *slot = self.minimal_reward_source_proof_v1(state, &reference, daa)?;
            if slot.is_none() {
                return Err(io::Error::new(io::ErrorKind::WouldBlock,"minimal reward awaits original confirmation Work and depth"));
            }
        } else if !self.minimal_reward_source_ready_v1(state,&reference,daa)?{
            return Err(io::Error::new(io::ErrorKind::WouldBlock,"minimal reward awaits original confirmation Work and depth"))
        }
        let quote=state.minimal_review_reward_quote(reference.claim,amount.reward)?
            .ok_or_else(||invalid("minimal reward lost original finalized fee terms"))?;
        if quote.nominal_sompi>kaspa_consensus_core::constants::MAX_SOMPI
            ||quote.nominal_sompi!=amount.reward||quote.issued_sompi.checked_add(quote.unissued_sompi)!=Some(amount.reward){
            return Err(invalid("minimal reward source changes original CCU or issuance conservation"))
        }
        Ok(Some(quote))
    }
    pub(crate) fn minimal_source_for_miner_v1(&self,state:&PalwChainStateV2,daa:u64,
        script:&kaspa_consensus_core::tx::ScriptPublicKey,extra:&[u8])
        ->io::Result<Option<MinimalReviewRewardQuoteV1>>{
        if self.native_redemption_params_v33.palw_fast_final600_at(daa).is_none(){return Ok(None)}
        let Some(claim)=palw_minimal_reward_v1::source_claim_from_extra(extra)? else{return Ok(None)};
        let (original,_)=state.qf1_original_receipt(claim).ok_or_else(||invalid("minimal source has no actual Original"))?;
        let body=self.qf1_source_block_at(state,original).map_err(io::Error::other)?;
        let reference=Moe2AwardReference::from_transactions(body.transactions.iter()).map_err(|e|invalid(e.reason()))?;
        if reference.claim!=claim||*script!=state.moe3_source_script(self.genesis.hash,reference,
            self.native_redemption_params_v33.moe3_market_burn_active(daa)){
            return Err(invalid("minimal source changes its actual Original or locked destination"))
        }
        let quote=self.minimal_source_quote_v1(state,reference,daa)?
            .ok_or_else(||invalid("minimal source marker names a legacy Job"))?;
        if quote.nominal_sompi==0||quote.issued_sompi==0{
            return Err(io::Error::new(io::ErrorKind::InvalidInput,"zero CCU reward has no monetary source to issue"))
        }
        Ok(Some(quote))
    }
    pub(crate) fn minimal_source_from_body_v1(&self,state:&PalwChainStateV2,daa:u64,txs:&[Transaction])
        ->io::Result<Option<MinimalReviewRewardQuoteV1>>{
        if self.native_redemption_params_v33.palw_fast_final600_at(daa).is_none(){return Ok(None)}
        let tx=txs.first().filter(|t|t.is_coinbase()).ok_or_else(||invalid("missing source coinbase"))?;
        let data=self.coinbase_manager.deserialize_coinbase_payload(&tx.payload).map_err(invalid)?;
        let quote=self.minimal_source_for_miner_v1(state,daa,&data.miner_data.script_public_key,data.miner_data.extra_data.as_ref())?;
        if quote.as_ref().is_some_and(|q|q.nominal_sompi!=data.subsidy){
            return Err(invalid("declared source subsidy differs from authenticated CCU reward"))
        }
        Ok(quote)
    }
}

impl VirtualStateProcessor{
    pub(in crate::pipeline::virtual_processor) fn minimal_source_blocks_v1(&self,ghostdag:&GhostdagData)
        ->io::Result<MinimalSourceBlocksV1>{
        let mut blocks=BlockHashSet::default();
        if self.native_redemption_params_v33.palw_fast_final600.is_none(){
            return Ok(MinimalSourceBlocksV1{blocks,_lease:None})
        }
        let count=ghostdag.mergeset_blues.len().checked_add(ghostdag.mergeset_reds.len())
            .and_then(|n|n.checked_add(1)).ok_or_else(||io::Error::other("minimal source set size overflow"))?;
        // A four-entry bucket envelope includes control bytes and hash table
        // spare capacity. Allocation failure remains local and retryable.
        let requests=(count as u64).checked_mul(4*(std::mem::size_of::<BlockHash>()+std::mem::size_of::<usize>()) as u64)
            .and_then(|n|n.checked_add(std::mem::size_of::<MinimalSourceBlocksV1>() as u64))
            .ok_or_else(||io::Error::other("minimal source set reservation overflow"))?;
        let lease=reserve_native_requests_v1(requests).map_err(io::Error::other)?;
        blocks.try_reserve(count).map_err(io::Error::other)?;
        for source in ghostdag.mergeset_blues.iter().chain(ghostdag.mergeset_reds.iter()).copied()
            .chain(std::iter::once(ghostdag.selected_parent)){
            if self.minimal_declared_source_v1(source)?.is_some(){blocks.insert(source);}
        }
        Ok(MinimalSourceBlocksV1{blocks,_lease:lease})
    }
    /// A marked source never earns an ordinary free subsidy. This reader only
    /// withholds its declared amount; it cannot authorize any issuance.
    pub(in crate::pipeline::virtual_processor) fn minimal_declared_source_v1(&self,source:BlockHash)->io::Result<Option<(Hash64,u64)>>{
        let header=self.headers_store.get_header(source).map_err(io::Error::other)?;
        if self.native_redemption_params_v33.palw_fast_final600_at(header.daa_score).is_none(){return Ok(None)}
        let body=self.qf1_source_transactions(source).map_err(io::Error::other)?;
        let tx=body.first().filter(|t|t.is_coinbase()).ok_or_else(||invalid("missing minimal source body"))?;
        let Some(claim)=palw_minimal_reward_v1::source_claim(&tx.payload)? else{return Ok(None)};
        let data=self.coinbase_manager.deserialize_coinbase_payload(&tx.payload).map_err(invalid)?;
        if data.subsidy==0||data.subsidy>kaspa_consensus_core::constants::MAX_SOMPI{
            return Err(invalid("minimal monetary source is outside the existing money bound"))
        }
        Ok(Some((claim,data.subsidy)))
    }
    pub(in crate::pipeline::virtual_processor) fn moe3_award_withheld_checked_v1(&self,
        state:&PalwChainStateV2,source:BlockHash,daa:u64,txs:&[Transaction],legacy:u64)->io::Result<u64>{
        if self.native_redemption_params_v33.palw_fast_final600_at(daa).is_none(){
            return Ok(self.paid_devnet_moe3_award_withheld(state,source,daa,txs,legacy))
        }
        let Some((claim,nominal))=self.minimal_declared_source_v1(source)? else{
            return Ok(self.paid_devnet_moe3_award_withheld(state,source,daa,txs,legacy))
        };
        use kaspa_consensus_core::{palw_state_v2::moe3_award::TAG,subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
        if !txs.iter().any(|tx|tx.subnetwork_id==SUBNETWORK_ID_PALW_LIFECYCLE&&tx.payload.as_slice()==TAG){
            return Ok(nominal)
        }
        let reference=Moe2AwardReference::from_transactions(txs.iter()).map_err(|e|invalid(e.reason()))?;
        if reference.claim!=claim||state.last_point().is_none_or(|p|p.block!=source){
            return Err(invalid("minimal award does not consume its immediate source"))
        }
        let quote=self.minimal_source_quote_v1(state,reference,daa)?.ok_or_else(||invalid("minimal source lost authenticated Job"))?;
        if quote.nominal_sompi!=nominal{return Err(invalid("minimal source declaration changed native CCU"))}
        Ok(quote.unissued_sompi)
    }
}

impl VirtualStateProcessor{
    pub(crate) fn minimal_reward_error_v1(error:io::Error)->RuleError{
        match error.kind(){
            io::ErrorKind::WouldBlock|io::ErrorKind::NotFound|io::ErrorKind::Other=>
                RuleError::LocalNativeCapacityUnavailable(kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                    "minimal reward source",&error.to_string())),
            _=>RuleError::BadPalwCommitmentShape(error.to_string()),
        }
    }
}
