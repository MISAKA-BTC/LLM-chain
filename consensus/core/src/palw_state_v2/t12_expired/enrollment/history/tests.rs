//! Native API fixture only. Blocks include the signed test carriers and
//! actual roots from the ledger fixture, not public spends or mined blocks.
use super::*;
use crate::{
    ChainPath,
    acceptance_data::{AcceptanceData, AcceptedTxEntry, MergesetBlockAcceptanceData},
    block::Block,
    errors::{consensus::ConsensusResult, pruning::PruningImportResult},
    header::Header,
    pruning::PruningImportSessionStateV1,
    subnets::SUBNETWORK_ID_COINBASE,
};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

#[derive(Default)]
pub(in crate::palw_state_v2::t12_expired::enrollment) struct Chain {
    blocks: Vec<Block>,
    states: Vec<PalwChainStateV2>,
    accepted: Vec<AcceptanceData>,
    unstable: Option<Hash64>,
    detached: Option<Hash64>,
    generation: AtomicU64,
    backed: Option<Hash64>,
}
impl Chain {
    pub(in crate::palw_state_v2::t12_expired::enrollment) fn candidate(&self) -> &Block {
        self.blocks.last().unwrap()
    }
    fn verify_rpc(&self, prior: &Params, active: &Params) {
        use crate::{palw_fork_choice_commitment_v1::PalwForkChoiceOpeningV1, palw_state_carriage_rpc_v1::*};
        // Four partial enrollment cuts and the closed contract. Genesis of
        // the synthetic history has no authenticated incoming parent header.
        assert_eq!(self.blocks.len(), 6);
        for i in 1..self.blocks.len() {
            let state = &self.states[i];
            let bytes = palw_state_carriage_bytes_v1(state).unwrap();
            let mut page = PalwStateCarriagePageV1 {
                header: (*self.blocks[i].header).clone(),
                parent_header: (*self.blocks[i - 1].header).clone(),
                fork_choice: if state.state_root() != self.blocks[i].header.palw_state_root {
                    PalwForkChoiceOpeningV1::of(state)
                } else {
                    None
                },
                state_root: Hash64::default(),
                total_bytes: bytes.len() as u64,
                offset: 0,
                bytes: Vec::new(),
            };
            let read = |params: &Params, first: &PalwStateCarriagePageV1, bytes: &[u8]| {
                let mut reader = PalwStateCarriageAssemblerV1::new(self.blocks[i].hash(), first, first.total_bytes)?;
                let mut part = first.clone();
                for chunk in bytes.chunks(8192) {
                    part.offset = reader.cursor();
                    part.bytes = chunk.to_vec();
                    reader.push(&part)?;
                }
                reader.finish(params)
            };
            let verified = read(active, &page, &bytes).unwrap_or_else(|e| panic!("RPC cut {i}: {e}"));
            assert_eq!(verified.parent, self.blocks[i - 1].hash());
            assert_eq!(verified.state_root, state.state_root());
            assert_eq!(verified.carriage, bytes);
            drop(verified);
            assert!(read(prior, &page, &bytes).is_err());
            assert!(read(active, &page, &bytes[1..]).is_err());
            let mut corrupt = bytes.clone();
            *corrupt.last_mut().unwrap() ^= 1;
            assert!(read(active, &page, &corrupt).is_err());
            page.fork_choice = PalwForkChoiceOpeningV1::of(state);
            page.fork_choice.as_mut().unwrap().inner_root = Hash64::default();
            assert!(read(active, &page, &bytes).is_err());
        }
    }

    fn index(&self, id: Hash64) -> usize {
        self.blocks.iter().position(|b| b.hash() == id).unwrap()
    }

    pub(in crate::palw_state_v2::t12_expired::enrollment) fn append(
        &mut self,
        params: &Params,
        parent: &PalwChainStateV2,
        tx: Option<Transaction>,
    ) -> PalwBlockContextV2 {
        let prev = *parent.last_point().unwrap();
        self.states.push(parent.clone());
        let n = self.states.len() as u64;
        let mut header = Header::from_precomputed_hash(Hash64::default(), vec![prev.block]);
        header.daa_score = prev.daa_score + n % 2;
        header.blue_score = prev.blue_score + if n == 3 { 3 } else { 1 };
        header.pow_algo_id = crate::palw_heartbeat_v1::PALW_HEARTBEAT_ALGO_ID;
        header.palw_state_root = root(parent, params);
        let mut payload = vec![0; crate::coinbase::COINBASE_PAYLOAD_FIXED_PREFIX_LEN];
        payload.push(n as u8);
        let mut txs = vec![Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_COINBASE.clone(), 0, payload)];
        txs.extend(tx);
        header.hash_merkle_root = crate::merkle::calc_hash_merkle_root(txs.iter());
        let mut data = Vec::new();
        if let Some(p) = self.blocks.last() {
            assert_eq!(p.hash(), prev.block);
            let ids: Vec<_> = p.transactions.iter().map(|tx| tx.id()).collect();
            header.accepted_id_merkle_root = crate::merkle::chained_accepted_id_root(p.header.accepted_id_merkle_root, ids.clone());
            data.push(MergesetBlockAcceptanceData {
                block_hash: p.hash(),
                accepted_transactions: ids
                    .into_iter()
                    .enumerate()
                    .map(|(i, id)| AcceptedTxEntry { transaction_id: id, index_within_block: i as u32 })
                    .collect(),
            });
        }
        header.finalize();
        let at = PalwBlockContextV2 { block: header.hash, blue_score: header.blue_score, daa_score: header.daa_score, subsidy: 0 };
        self.accepted.push(data);
        self.blocks.push(Block::new(header, txs));
        at
    }

    pub(in crate::palw_state_v2::t12_expired::enrollment) fn exercise(
        mut self,
        params: &Params,
        configured: &Params,
        draft: &Draft,
        after: PalwChainStateV2,
    ) {
        let check = |c: &Self| review_selected_start(c, params, c.get_sink(), draft.rules, draft);
        let rows = after
            .kernel_route
            .as_ref()
            .unwrap()
            .aux
            .iter()
            .filter(|((table, key), _)| *table == TABLE && key.starts_with(b"TB1/T12/expired-keys/"))
            .map(|((_, key), value)| 9 + key.len() + value.len())
            .sum::<usize>();
        assert_eq!(rows, capacity::ROWS);
        let txs: Vec<_> = self.blocks.iter().flat_map(|block| block.transactions.iter().skip(1)).collect();
        assert_eq!(txs.len(), 5);
        for tx in txs {
            assert!(borsh::object_length(tx).unwrap() + 4 <= tx.payload.len() + 8192);
        }
        use crate::palw_tb1::common_role::handover::generation::edge_contract::anchor;
        let id = draft.id().unwrap();
        let active = crate::palw_state_v2::t12_expired::EnrollmentFence::candidate(
            params,
            &self.states[0],
            draft.fence,
            id,
            &borsh::to_vec(draft).unwrap(),
        )
        .unwrap();
        let project = |c: &Self| anchor::from_selected(&active, c, c.get_sink(), id);
        self.states.push(after.clone());
        assert_eq!(check(&self).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(matches!(project(&self),Err(e) if e.kind()==io::ErrorKind::WouldBlock));
        self.states.pop();
        let tip = self.append(params, &after, None);
        self.verify_rpc(params, configured);
        let mut live = after;
        live.last_point = Some(tip);
        self.states.push(live);
        let result = check(&self).unwrap();
        assert!(project(&self).is_err());
        self.backed = Some(id);
        assert!(project(&self).unwrap().is_none());
        assert!(anchor::from_selected(params, &self, self.get_sink(), id).is_err());
        self.backed = None;
        assert!(project(&self).is_err());
        self.backed = Some(id);
        assert_eq!(result.assignment, draft.id().unwrap());
        assert_eq!(result.activation, self.blocks[4].hash());
        let contract = ReviewContract::decode(draft.rules, draft.fence, draft.id().unwrap(), &borsh::to_vec(draft).unwrap()).unwrap();
        for (i, state) in self.states.iter().enumerate() {
            local::exercise(params, configured, state, i);
            snapshot::exercise(params, configured, state, i);
            if i == 0 {
                continue;
            }
            let source = state.last_point().unwrap().block;
            let route = state.kernel_route.as_ref().unwrap();
            let bytes = borsh::to_vec(route).unwrap();
            let restored = contract
                .review_saved_route(&self, params, tip.block, source, &bytes)
                .unwrap_or_else(|e| panic!("checkpoint {i}: {e}"));
            if i <= 4 {
                let count = [2usize, 3, 0, 1];
                assert_eq!(
                    restored,
                    RestoredEnrollment::Collecting {
                        received: std::array::from_fn(|seat| count[..i].contains(&seat)),
                        expired: false
                    }
                );
            } else {
                assert_eq!(restored, RestoredEnrollment::Started(check(&self).unwrap()));
            }
            let mut corrupt = route.clone();
            corrupt.aux.get_mut(&(TABLE, key(draft.incident, 2))).unwrap()[HEADER + 3] ^= 1;
            assert!(contract.review_saved_route(&self, params, tip.block, source, &borsh::to_vec(&corrupt).unwrap()).is_err());
            if i > 1 && i <= 4 {
                let mut missing = route.clone();
                missing.aux.remove(&(TABLE, key(draft.incident, 2)));
                assert!(contract.review_saved_route(&self, params, tip.block, source, &borsh::to_vec(&missing).unwrap()).is_err());
            }
        }
        assert!(!result.exec_ready);
        assert!(result.prepared.is_none());
        let mut next = Header::from_precomputed_hash(Hash64::default(), vec![tip.block]);
        next.daa_score = tip.daa_score;
        next.blue_score = tip.blue_score + 1;
        next.finalize();
        let preview = |header: &Header| review_joint_template(&self, params, tip.block, draft.rules, draft, header);
        assert_eq!(preview(&next).unwrap(), None);
        let wrong = Header::from_precomputed_hash(Hash64::default(), vec![result.activation]);
        assert!(preview(&wrong).is_err());
        next.daa_score = draft.terms.plan.rounds[0].release_from_daa;
        next.blue_score = draft.terms.plan.rounds[0].vss_and_freeze_blue[4] + 1;
        next.finalize();
        assert_eq!(preview(&next).unwrap(), None);
        // A plausible prospective score cannot replace missing native cuts.
        next.daa_score -= 1;
        next.finalize();
        assert_eq!(preview(&next).unwrap(), None);
        for i in 0..5 {
            self.accepted[i + 1][0].accepted_transactions[1].index_within_block = 2;
            assert!(check(&self).is_err());
            self.accepted[i + 1][0].accepted_transactions[1].index_within_block = 1;
        }
        self.detached = Some(self.blocks[0].hash());
        assert!(project(&self).is_err());
        assert!(check(&self).is_err());
        self.detached = None;
        self.unstable = Some(self.blocks[3].hash());
        assert!(check(&self).is_err());
        self.unstable = None;
        self.states[2].last_point.as_mut().unwrap().subsidy += 1;
        assert!(check(&self).is_err());
        self.states[2].last_point.as_mut().unwrap().subsidy -= 1;
        // A valid historical source cannot hide a truncated or substituted
        // receipt at the recovered tip. Do not mutate the historical rows.
        let original = self.states.last().unwrap().clone();
        let k = (TABLE, key(draft.incident, 0));
        for case in 0..5 {
            let rows = &mut self.states.last_mut().unwrap().kernel_route.as_mut().unwrap().aux;
            let mut bytes = rows.remove(&k).unwrap();
            match case {
                0 => {}
                1 => {
                    bytes.pop();
                    rows.insert(k.clone(), bytes);
                }
                2 => {
                    bytes.push(0);
                    rows.insert(k.clone(), bytes);
                }
                3 => {
                    bytes[HEADER] ^= 1;
                    rows.insert(k.clone(), bytes);
                }
                _ => {
                    rows.insert(k.clone(), bytes.clone());
                    rows.insert((TABLE, key(draft.incident, 4)), bytes);
                }
            }
            assert!(check(&self).is_err());
            *self.states.last_mut().unwrap() = original.clone();
        }
        assert_eq!(check(&self).unwrap(), result);
        self.generation.store(1, Ordering::SeqCst);
        assert!(matches!(project(&self),Err(e) if e.kind()==io::ErrorKind::WouldBlock));
        assert_eq!(check(&self).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
}

impl ConsensusApi for Chain {
    fn palw_schedule_service_backed(&self, tip: Hash64, assignment: Hash64) -> io::Result<bool> {
        Ok(tip == self.get_sink() && self.backed == Some(assignment))
    }
    fn get_sink(&self) -> Hash64 {
        self.blocks.last().unwrap().hash()
    }
    fn palw_producer_read_generation_v1(&self) -> Option<u64> {
        let n = self.generation.load(Ordering::SeqCst);
        if n > 0 {
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
        Some(n)
    }
    fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
        Ok((Default::default(), true))
    }
    fn is_consensus_in_transitional_ibd_state(&self) -> bool {
        false
    }
    fn palw_tb1_recovery_anchor(&self, tip: Hash64, anchor: Hash64) -> io::Result<(Hash64, bool)> {
        Ok((proposal::anchor(), tip == self.get_sink() && anchor == proposal::anchor()))
    }
    fn palw_tb1_batch_parent_stable(&self, tip: Hash64, parent: Hash64, anchor: Hash64, purpose: RecoveryPurpose) -> io::Result<bool> {
        Ok(tip == self.get_sink()
            && anchor == proposal::anchor()
            && matches!(purpose, RecoveryPurpose::Role)
            && Some(parent) != self.unstable)
    }
    fn palw_tb1_read_schedule_state(
        &self,
        tip: Hash64,
        block: Hash64,
        visit: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
    ) -> io::Result<()> {
        assert_eq!(tip, self.get_sink());
        visit(self.states.iter().find(|s| s.last_point().unwrap().block == block).unwrap())
    }
    fn get_header(&self, id: Hash64) -> ConsensusResult<Arc<Header>> {
        Ok(self.blocks[self.index(id)].header.clone())
    }
    fn get_block(&self, id: Hash64) -> ConsensusResult<Block> {
        Ok(self.blocks[self.index(id)].clone())
    }
    fn get_selected_parent_hash(&self, id: Hash64) -> ConsensusResult<Hash64> {
        Ok(self.get_header(id)?.direct_parents()[0])
    }
    fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
        Ok(self.index(low) <= self.index(high))
    }
    fn get_virtual_chain_from_block(&self, low: Hash64, limit: Option<usize>) -> ConsensusResult<ChainPath> {
        assert_eq!(limit, Some(1));
        Ok(ChainPath {
            removed: self.detached.filter(|id| *id == low).into_iter().collect(),
            added: vec![self.blocks[self.index(low) + 1].hash()],
        })
    }
    fn get_block_acceptance_data(&self, id: Hash64) -> ConsensusResult<Arc<AcceptanceData>> {
        Ok(Arc::new(self.accepted[self.index(id)].clone()))
    }
}

// A verifier knows only the selected state and one live fee input.
pub(in crate::palw_state_v2::t12_expired::enrollment) struct WireView {
    parent: PalwChainStateV2,
    source: TransactionOutpoint,
    entry: UtxoEntry,
    pub(in crate::palw_state_v2::t12_expired::enrollment) locked: bool,
}
impl WireView {
    pub(in crate::palw_state_v2::t12_expired::enrollment) fn new(
        parent: &PalwChainStateV2,
        tx: &Transaction,
        entry: &UtxoEntry,
    ) -> Self {
        Self { parent: parent.clone(), source: tx.inputs[0].previous_outpoint, entry: entry.clone(), locked: false }
    }
}
impl ConsensusApi for WireView {
    fn get_sink(&self) -> Hash64 {
        self.parent.last_point().unwrap().block
    }
    fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
        Ok((Default::default(), true))
    }
    fn is_consensus_in_transitional_ibd_state(&self) -> bool {
        false
    }
    fn palw_tb1_recovery_anchor(&self, tip: Hash64, anchor: Hash64) -> io::Result<(Hash64, bool)> {
        Ok((proposal::anchor(), tip == self.get_sink() && anchor == proposal::anchor()))
    }
    fn palw_tb1_read_schedule_state(
        &self,
        tip: Hash64,
        block: Hash64,
        visit: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
    ) -> io::Result<()> {
        assert_eq!((tip, block), (self.get_sink(), self.get_sink()));
        visit(&self.parent)
    }
    fn palw_locked_bond_outpoints_with_point_v1(
        &self,
    ) -> Result<(Hash64, u64, Vec<TransactionOutpoint>), crate::palw_state_v2::PalwStateV2Error> {
        Ok((self.get_sink(), self.parent.last_point().unwrap().daa_score, if self.locked { vec![self.source] } else { vec![] }))
    }
    fn get_virtual_utxo_entry(&self, point: TransactionOutpoint) -> Option<UtxoEntry> {
        (self.source == point).then(|| self.entry.clone())
    }
    fn palw_bond_payout_payload_v2(&self, _: crate::palw_state_v2::PalwBondKeyV2) -> Option<Hash64> {
        None
    }
}

// Historical reads must never use a live tip, even when it happens to agree.
// The default API has no UTXOs. Supplying them is the block processor's job.
pub(in crate::palw_state_v2::t12_expired::enrollment) struct Ancestry(pub Hash64, pub bool);
impl ConsensusApi for Ancestry {
    fn palw_tb1_batch_parent_stable(&self, tip: Hash64, parent: Hash64, anchor: Hash64, purpose: RecoveryPurpose) -> io::Result<bool> {
        Ok(self.1 && tip == self.0 && parent == self.0 && anchor == proposal::anchor() && matches!(purpose, RecoveryPurpose::Role))
    }
    fn get_sink(&self) -> Hash64 {
        panic!("read live tip during historical review")
    }
    fn get_virtual_utxo_entry(&self, _: TransactionOutpoint) -> Option<UtxoEntry> {
        panic!("read virtual UTXO during historical review")
    }
}
