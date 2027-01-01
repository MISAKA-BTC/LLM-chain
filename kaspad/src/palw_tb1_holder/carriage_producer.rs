//! Bounded resident producer. The normal mining template supplies the
//! available originals. A peer proposal is rebuilt with a fresh native
//! selector and never replaces this node's parent, fee or payout decisions.
use super::{HolderService, Worker};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    block::{
        Block, BlockTemplate, PalwTemplateProjectionBudgetV1, PalwTemplateProjectionResultV1, TemplateBuildMode,
        TemplateTransactionSelector,
    },
    coinbase::MinerData,
    config::params::Params,
    header::Header,
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_state_v2::fast_jobs::execution,
    palw_tb1::{carriage::Rules, carriage_payload, direct::Config, moe2_exec_close::BALLOT_PROGRAM_TAG},
    pow_layer0::POW_ALGO_ID_TB1_CONTROL_V1,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use kaspa_core::{task::service::AsyncServiceError, time::unix_now};
use std::{
    io,
    sync::Arc,
    time::{Duration, Instant},
};

fn stale() -> io::Error {
    io::ErrorKind::WouldBlock.into()
}
fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "TB1 proposal differs from ordinary projection")
}

struct Exact {
    batch: Vec<Transaction>,
    rejected: bool,
}
impl TemplateTransactionSelector for Exact {
    fn select_transactions(&mut self) -> Vec<Transaction> {
        std::mem::take(&mut self.batch)
    }
    fn reject_selection(&mut self, _: Hash64) {
        self.rejected = true;
    }
    fn is_successful(&self) -> bool {
        !self.rejected && self.batch.is_empty()
    }
}

fn payout(api: &dyn ConsensusApi, params: &Params, parent: Hash64, seat: u8) -> io::Result<MinerData> {
    let seats = Config::selected(params)?.resolve(params)?;
    let bond = seats.get(usize::from(seat)).ok_or_else(bad)?.bond;
    let payout = api.palw_checked_bond_payout_v2(parent, bond).map_err(io::Error::other)?.ok_or_else(stale)?;
    Ok(MinerData::new(p2pkh_mldsa87_spk(&payout.as_bytes()), Vec::new()))
}

// Consider at most one normal block's worth of already admitted transactions.
// Neither a detached disclosure nor an unrelated transaction fills a slot.
fn original(api: &dyn ConsensusApi, params: &Params, base: &BlockTemplate) -> io::Result<Option<Vec<Transaction>>> {
    let tip = base.selected_parent_hash;
    let txs = base.block.transactions.get(1..).ok_or_else(bad)?;
    let mut found = None;
    api.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if params.palw_tb1_carriage.is_some_and(|r| r.paid_transport()) {
            use kaspa_consensus_core::palw_tb1::qf1_original_carrier::template_packet::local_original_template_role;
            use kaspa_consensus_core::palw_tb1::{panel_material::PUBLIC_END_REQUEST_TAG, qf1_work_carrier as work};
            let group: Vec<_> = txs.iter().filter(|t| t.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
                && (local_original_template_role(t).is_some() || t.payload.as_slice() == work::FINAL_TAG
                    || t.payload.starts_with(work::TAG) || t.payload.starts_with(PUBLIC_END_REQUEST_TAG))).cloned().collect();
            if matches!(group.len(), 2..=4) && let Ok(stage) = carriage_payload::infer(state, params, &group)
                && carriage_payload::inspect_at(state, params, stage, &group, base.block.header.daa_score).is_ok()
            {
                found = Some(group);
                return Ok(());
            }
        }
        let mut disclosures = txs.iter().filter(|t| t.payload.starts_with(BALLOT_PROGRAM_TAG));
        let disclosure = disclosures.next().filter(|_| disclosures.next().is_none());
        for tx in txs {
            if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE || tx.payload.starts_with(BALLOT_PROGRAM_TAG) {
                continue;
            }
            let pair;
            let batch = if tx.payload.starts_with(execution::TAG) {
                let Some(other) = disclosure else { continue };
                pair = [tx.clone(), other.clone()];
                &pair[..]
            } else {
                std::slice::from_ref(tx)
            };
            let Ok(stage) = carriage_payload::infer(state, params, batch) else { continue };
            if carriage_payload::inspect_at(state, params, stage, batch, base.block.header.daa_score).is_ok() {
                found = Some(batch.to_vec());
                break;
            }
        }
        Ok(())
    })?;
    Ok(found)
}

type Peer = (u8, Header, Vec<Transaction>);
struct Turn {
    tip: Hash64,
    epoch: (u64, u64),
    rules: Rules,
    slot: u64,
}

impl Turn {
    fn current(&self, service: &HolderService, api: &dyn ConsensusApi) -> io::Result<()> {
        crate::gc2_bootstrap::require_local_issuer().map_err(|_| stale())?;
        if !service.manager.is_current_consensus_v1(api)
            || api.is_consensus_in_transitional_ibd_state()
            || api.get_sink() != self.tip
            || api.gc2_material_scope_v1(self.tip)? != self.epoch
            || !api
                .pruning_import_status()
                .is_ok_and(|(s, stable)| stable && s.active.is_none() && !s.utxos_started && !s.utxos_imported)
            || self.rules.slot(unix_now())? != self.slot
        {
            return Err(stale());
        }
        Ok(())
    }

    fn project(
        &self,
        service: &HolderService,
        api: &dyn ConsensusApi,
        seat: u8,
        miner: MinerData,
        peer: Option<Peer>,
        base: Option<BlockTemplate>,
    ) -> io::Result<Option<Block>> {
        self.current(service, api)?;
        let params = &service.config.params;
        let batch = if let Some((_, h, txs)) = peer.as_ref() {
            if h.gc2_extension.security_parent != self.tip
                || !h.palw_commitment.is_empty()
                || self.rules.slot(h.timestamp)? != self.slot
                || !matches!(txs.len(), 2 | 3) && !(matches!(txs.len(), 4 | 5) && self.rules.paid_transport())
                || !txs[0].is_coinbase()
                || !txs.iter().all(Transaction::id_is_current)
            {
                return Err(bad());
            }
            txs[1..].to_vec()
        } else {
            let base = base.ok_or_else(stale)?;
            if base.selected_parent_hash != self.tip {
                return Err(stale());
            }
            let Some(txs) = original(api, params, &base)? else { return Ok(None) };
            txs
        };
        let mut miner = miner;
        if self.rules.paid_transport() && batch.len() == 3 {
            use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
            let reference = Moe2AwardReference::from_transactions(&batch).map_err(|_| bad())?;
            let work = api.palw_minimal_final_payloads_v1(self.tip, reference.claim)?.ok_or_else(stale)?;
            if work.parent != self.tip || !miner.extra_data.is_empty()
                || !work.payloads.iter().all(|raw| batch.iter().filter(|tx| tx.payload == *raw).count() == 1) {
                return Err(bad());
            }
            miner.extra_data = work.terms.marker.as_byte_slice().to_vec();
        } else if self.rules.paid_transport() && batch.len() == 2
            && let Some(tx) = batch.iter().find(|tx| tx.payload.starts_with(kaspa_consensus_core::palw_tb1::panel_material::PUBLIC_END_REQUEST_TAG)) {
            use kaspa_consensus_core::{palw_model_market_v1::moe2::award_reference::Moe2AwardReference, palw_tb1::panel_material::PublicMaterialTerms};
            let reference = Moe2AwardReference::from_transactions(&batch).map_err(|_| bad())?;
            if !miner.extra_data.is_empty() { return Err(bad()); }
            let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                params.net.to_string().as_bytes(), Some(params.genesis.hash),
            );
            api.palw_tb1_read_schedule_state(self.tip, self.tip, &mut |state| {
                let terms = PublicMaterialTerms::selected(state, network.as_bytes(), reference.claim).ok_or_else(stale)?;
                miner.extra_data = terms.startup_marker(&tx.payload).ok_or_else(stale)?.to_vec();
                Ok(())
            })?;
        } else if batch.len() == 4 {
            use kaspa_consensus_core::palw_tb1::qf1_original_carrier::template_packet::attempt;
            if !self.rules.paid_transport() || !miner.extra_data.is_empty() {
                return Err(bad());
            }
            let claim = attempt::requested(&batch).map_err(|_| bad())?.ok_or_else(bad)?;
            miner.extra_data = claim.as_byte_slice().to_vec();
        }
        let ids: Vec<_> = batch.iter().map(Transaction::id).collect();
        let mut t = api
            .build_block_template(miner, Box::new(Exact { batch, rejected: false }), TemplateBuildMode::Standard)
            .map_err(io::Error::other)?;
        if t.selected_parent_hash != self.tip || !t.block.transactions.iter().skip(1).map(Transaction::id).eq(ids) {
            return Err(stale());
        }
        let h = &mut t.block.header;
        h.timestamp = peer.as_ref().map_or_else(unix_now, |(_, h, _)| h.timestamp);
        if h.timestamp <= api.get_virtual_past_median_time() || !self.rules.proposal_window(self.slot)?.contains(&h.timestamp) {
            return Err(stale());
        }
        h.pow_algo_id = POW_ALGO_ID_TB1_CONTROL_V1;
        h.nonce = 0;
        if !h.palw_commitment.is_empty() {
            return Err(bad());
        }
        h.try_finalize()?;
        let mut budget = PalwTemplateProjectionBudgetV1::default();
        let (mut t, proposal) = api.project_tb1_carriage_v1(t, &mut budget).map_err(io::Error::other)?;
        if proposal.statement().seat != seat {
            return Ok(None);
        }
        if let Some((_, h, txs)) = peer.as_ref() {
            if !proposal.matches_unsigned(h, txs) || h != &t.block.header {
                return Err(bad());
            }
        }
        let recheck = || self.current(service, api);
        recheck()?;
        let proof =
            service.holder.lock().unwrap().poll_carriage(params, &proposal, &t.block.header, &t.block.transactions, recheck)?;
        let Some(proof) = proof else { return Ok(None) };
        recheck()?;
        t.block.header = proposal.seal(proposal.authority(), &t.block.header, &proof)?;
        let signed = t.block.header.hash;
        match api.project_palw_signed_template_v1(t, &mut budget).map_err(io::Error::other)? {
            PalwTemplateProjectionResultV1::Ready(ready) if ready.block.header.hash == signed => {
                recheck()?;
                ready.into_immutable_v3().map(Some).map_err(|e| io::Error::other(format!("{e:?}")))
            }
            _ => Err(bad()),
        }
    }
}

impl HolderService {
    pub(super) fn open_control_service(&self) -> Result<bool, AsyncServiceError> {
        let params = &self.config.params;
        let mut holder = self.holder.lock().unwrap();
        if params.palw_tb1_carriage.is_none() || !matches!(&holder.worker, Worker::WaitingDirect(_) | Worker::Successor(_)) {
            return Ok(false);
        }
        holder.open_carriage(params).map_err(|e| AsyncServiceError::Service(format!("TB1 control listener: {e}")))?;
        Ok(holder.carriage_seat().is_some())
    }

    async fn control_turn(self: &Arc<Self>, last: &mut Option<(Hash64, u64)>, sent: &mut Option<u64>) -> io::Result<()> {
        let params = &self.config.params;
        let rules = params.palw_tb1_carriage.ok_or_else(bad)?;
        let now = unix_now();
        let slot = rules.slot(now)?;
        if sent.is_some_and(|s| s >= slot) {
            return Ok(());
        }
        let (local, peer) = {
            let mut holder = self.holder.lock().unwrap();
            (holder.carriage_seat().ok_or_else(stale)?, holder.take_carriage_candidate(params)?)
        };
        let instance = self.manager.consensus();
        let session = instance.session().await;
        let seat = peer.as_ref().map_or(local, |(s, _, _)| *s);
        let (turn, miner) = session.with_consensus_api_v1(|api| -> io::Result<_> {
            let tip = api.get_sink();
            if peer.is_none() && (*last == Some((tip, slot)) || !rules.proposal_window(slot)?.contains(&now)) {
                return Err(stale());
            }
            let turn = Turn { tip, epoch: api.gc2_material_scope_v1(tip)?, rules, slot };
            turn.current(self, api)?;
            Ok((turn, payout(api, params, tip, seat)?))
        })?;
        let base = if peer.is_none() {
            *last = Some((turn.tip, slot));
            Some(self.flow.mining_manager().clone().get_block_template(&session, miner.clone()).await.map_err(io::Error::other)?)
        } else {
            None
        };
        let service = self.clone();
        let (turn, block) = session
            .clone()
            .spawn_blocking(move |api| {
                let result = turn.project(&service, api, seat, miner, peer, base);
                (turn, result)
            })
            .await;
        let Some(block) = block? else { return Ok(()) };
        let hash = block.hash();
        let accepted = self
            .flow
            .submit_rpc_block_if_current(&session, block, |b| {
                b.hash() == hash && session.with_consensus_api_v1(|api| turn.current(self, api).is_ok())
            })
            .await
            .map_err(io::Error::other)?;
        if accepted {
            *sent = Some(slot);
            kaspa_core::info!("[tb1-control] submitted slot={slot} block={hash} awaiting selected acceptance");
        }
        Ok(())
    }

    pub(super) async fn run_control_service(self: &Arc<Self>) -> Result<(), AsyncServiceError> {
        let mut last = None;
        let mut sent = None;
        let mut warning = None;
        loop {
            let wake = self.holder.lock().unwrap().carriage_wake();
            let poll = async {
                tokio::select! {
                    _=tokio::time::sleep(Duration::from_millis(25))=>{},
                    _=async { if let Some(n)=wake {n.notified().await;}else{std::future::pending::<()>().await;} }=>{},
                }
                self.control_turn(&mut last, &mut sent).await
            };
            tokio::select! {
                _=self.shutdown.listener.clone()=>std::future::pending::<()>().await,
                result=poll=>if let Err(e)=result{
                    if e.kind()!=io::ErrorKind::WouldBlock && warning.is_none_or(|t:Instant|t.elapsed()>=Duration::from_secs(30)){
                        kaspa_core::warn!("[tb1-control] proposal held: {e}");
                        warning=Some(Instant::now());
                    }
                }
            }
        }
    }
}
