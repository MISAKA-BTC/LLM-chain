//! Exercise the resident funding decision against a selected-chain reader.
//! The native consensus fixture separately mines both carriers and the retry.
use super::*;
use kaspa_consensus_core::{
    Hash64,
    block::Block,
    errors::{consensus::ConsensusResult, pruning::PruningImportResult},
    header::Header,
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    network::{NetworkId, NetworkType},
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_tb1::{
        panel_reply_carrier::{PanelMaterialDuties, PanelReplayDuty, actor_id},
        qf1_original_carrier::{QF1_ORIGINAL_BODY_BYTES, Qf1OriginalCarrier},
    },
    pruning::PruningImportSessionStateV1,
    trusted::ExternalGhostdagData,
};
use std::{collections::HashMap, fs, os::unix::fs::PermissionsExt};

#[derive(Clone)]
struct Selected {
    blocks: Vec<Block>,
    side: Option<Block>,
    pruned_body: Option<Hash64>,
    refilled: bool,
    coins: HashMap<TransactionOutpoint, UtxoEntry>,
    draw: PanelReplayDuty,
    reference: Moe2AwardReference,
    case: Option<kaspa_consensus_core::palw_tb1::panel_material::PanelMaterialCase>,
}

impl ConsensusApi for Selected {
    fn is_consensus_in_transitional_ibd_state(&self) -> bool {
        // This selected-chain fixture serves its fully imported virtual UTXO set.
        false
    }
    fn get_virtual_daa_score(&self) -> u64 {
        self.blocks.last().unwrap().header.daa_score
    }
    fn get_sink(&self) -> Hash64 {
        self.blocks.last().unwrap().hash()
    }
    fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
        Ok((Default::default(), true))
    }
    fn get_block(&self, hash: Hash64) -> ConsensusResult<Block> {
        if self.pruned_body == Some(hash) {
            return Err(kaspa_consensus_core::errors::consensus::ConsensusError::MissingData(hash));
        }
        self.blocks
            .iter()
            .chain(self.side.iter())
            .find(|b| b.hash() == hash)
            .cloned()
            .ok_or(kaspa_consensus_core::errors::consensus::ConsensusError::BlockNotFound(hash))
    }
    fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
        let index = |hash| self.blocks.iter().position(|block| block.hash() == hash);
        Ok(matches!((index(low), index(high)), (Some(lo), Some(hi)) if lo <= hi))
    }
    fn get_ghostdag_data(&self, hash: Hash64) -> ConsensusResult<ExternalGhostdagData> {
        let block = self.get_block(hash)?;
        Ok(ExternalGhostdagData {
            blue_score: 0,
            blue_work: 0.into(),
            selected_parent: block.header.direct_parents()[0],
            mergeset_blues: vec![],
            mergeset_reds: vec![],
            blues_anticone_sizes: Default::default(),
        })
    }
    fn palw_locked_bond_outpoints_checked_v3(
        &self,
    ) -> Result<Vec<TransactionOutpoint>, kaspa_consensus_core::palw_state_v2::PalwStateV2Error> {
        Ok(Vec::new())
    }
    fn get_virtual_utxo_entry(&self, point: TransactionOutpoint) -> Option<UtxoEntry> {
        self.coins.get(&point).cloned()
    }
    fn palw_qf1_retained_original(
        &self,
        tip: Hash64,
        claim: Hash64,
        block: Hash64,
    ) -> io::Result<Option<kaspa_consensus_core::palw_tb1::panel_material::OriginalMaterial>> {
        assert_eq!((tip, claim, block), (self.get_sink(), self.draw.original, self.draw.original_block));
        if !self.refilled {
            return Ok(None);
        }
        Ok(kaspa_consensus_core::palw_tb1::panel_material::OriginalMaterial::from_accepted(&self.blocks[0], block).unwrap())
    }
    fn palw_qf1_deadlines(
        &self,
        tip: Hash64,
        claim: Hash64,
    ) -> io::Result<Option<kaspa_consensus_core::palw_tb1::winner_clock::Deadlines>> {
        assert_eq!((tip, claim), (self.get_sink(), self.draw.original));
        // The fixture admits the original draw deadline without a separate winner clock.
        Ok(None)
    }
    fn palw_qf1_original_block(&self, tip: Hash64, original: Hash64) -> io::Result<Option<Hash64>> {
        assert_eq!((tip, original), (self.get_sink(), self.reference.claim));
        Ok(Some(self.draw.original_block))
    }
    fn palw_qf1_pending_material_page(
        &self,
        tip: Hash64,
        actor: Hash64,
        after: Option<Hash64>,
    ) -> io::Result<(Vec<Hash64>, Option<Hash64>)> {
        assert_eq!(tip, self.get_sink());
        assert!(self.draw.selected.contains(&actor));
        // A page can contain live receipts but no pending case for this actor.
        let cursor = Hash64::default();
        if after.is_none() {
            return Ok((vec![], Some(cursor)));
        }
        Ok((if after == Some(cursor) && self.case.is_some() { vec![self.reference.claim] } else { vec![] }, None))
    }
    fn palw_qf1_pending_material_case(
        &self,
        tip: Hash64,
        original: Hash64,
        actor: Hash64,
    ) -> io::Result<Option<kaspa_consensus_core::palw_tb1::panel_material::PanelMaterialCase>> {
        assert_eq!((tip, original), (self.get_sink(), self.reference.claim));
        assert!(self.draw.selected.contains(&actor));
        Ok(self.case.clone())
    }
    fn palw_qf1_material_duties(
        &self,
        tip: Hash64,
        actor: Hash64,
        after: Option<Hash64>,
        _: usize,
    ) -> io::Result<PanelMaterialDuties> {
        assert_eq!(tip, self.get_sink());
        assert!(self.draw.selected.contains(&actor));
        Ok(PanelMaterialDuties { draws: if after.is_none() { vec![self.draw.clone()] } else { vec![] }, next_after: None })
    }
    fn palw_qf1_material_duty(&self, tip: Hash64, close: Hash64, slot: u64, actor: Hash64) -> io::Result<Option<PanelReplayDuty>> {
        assert_eq!((tip, close, slot), (self.get_sink(), self.reference.close, self.reference.slot));
        assert!(self.draw.selected.contains(&actor));
        Ok(Some(self.draw.clone()))
    }
}

fn block(parent: Hash64, txs: Vec<Transaction>) -> Block {
    let mut header = Header::from_precomputed_hash(Default::default(), vec![parent]);
    header.hash_merkle_root = kaspa_consensus_core::merkle::calc_hash_merkle_root(txs.iter());
    header.finalize();
    Block::new(header, txs)
}

impl Selected {
    fn include(&mut self, tx: Transaction) {
        let coin = self.coins.remove(&tx.inputs[0].previous_outpoint).unwrap();
        let output = &tx.outputs[0];
        assert_eq!(output.script_public_key, coin.script_public_key);
        assert!((1..=2_000_000).contains(&(coin.amount - output.value)));
        self.coins
            .insert(TransactionOutpoint::new(tx.id(), 0), UtxoEntry::new(output.value, output.script_public_key.clone(), 1, false));
        self.blocks.push(block(self.get_sink(), vec![tx]));
    }
}

#[test]
fn retry_reopens_on_split_selected_change_and_stops_after_one_spend() {
    let d = tempfile::tempdir().unwrap();
    for (name, seed) in [("panel-material.seed", 11), ("ready-fee.seed", 12)] {
        let path = d.path().join(name);
        fs::write(&path, [seed; 32]).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let id = Hash64::from_u64_word;
    let reference = Moe2AwardReference { claim: id(71), attempt: [1; 32], close: id(72), slot: 3, reservation: id(73) };
    let fund = [TransactionOutpoint::new(id(81), 0), TransactionOutpoint::new(id(82), 0)];
    let configure = |retry: bool, original: Option<Hash64>| {
        let spec = serde_json::json!({"maximum_fee_sompi":2000000,"outpoints":[[null,null,null,null],[null,null,null,null]],
            "panel_material":{"original":original,"outpoints":fund.map(|p| format!("{}:{}",p.transaction_id,p.index)),
            "end_record":true,"retry_from_change":retry}});
        fs::write(d.path().join("ready-fees.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
        ReadyFees::open(d.path())
    };
    assert!(configure(true, None).is_err());
    let mut fees = configure(true, Some(reference.claim)).unwrap().unwrap();
    let initial = UtxoEntry::new(
        25_000_000,
        kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &kaspa_hashes::blake2b_512_address_payload(fees.payer.verification_key.as_ref()).as_bytes(),
        ),
        0,
        false,
    );
    let actor = actor_id(&fees.panel_material.as_ref().unwrap().seat.as_ref().unwrap().verification_key);
    let mut body = [0; QF1_ORIGINAL_BODY_BYTES];
    body[24..32].copy_from_slice(&5u64.to_le_bytes());
    let original = Qf1OriginalCarrier { gc2: None, body: &body, signature: &[0; MLDSA87_SIGNATURE_LEN] }.encode();
    let carrier = |payload| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
    let origin = block(id(70), vec![carrier(original), carrier(reference.encode().to_vec())]);
    let draw = PanelReplayDuty {
        original: reference.claim,
        original_block: origin.hash(),
        selected: vec![actor],
        chain: [1; 64],
        certificate: id(75),
        deadline: 100,
        duty: [2; 64],
    };
    let before = Selected {
        side: None,
        pruned_body: None,
        refilled: false,
        blocks: vec![origin],
        coins: fund.map(|p| (p, initial.clone())).into(),
        draw,
        reference,
        case: None,
    };
    let config = Config::new(Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12)));
    let prepare = |fees: &mut ReadyFees, chain: &Selected| fees.material_pair(chain, &config, chain.get_sink()).unwrap();
    let mut detached = before.clone();
    let side = block(id(99), before.blocks[0].transactions.to_vec());
    detached.draw.original_block = side.hash();
    detached.side = Some(side);
    assert_eq!(fees.material_pair(&detached, &config, detached.get_sink()).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    let [request, reference_tx] = prepare(&mut fees, &before).unwrap();
    let mut scanner = configure(false, None).unwrap().unwrap();
    let mut cold = before.clone();
    cold.pruned_body = Some(cold.draw.original_block);
    assert!(prepare(&mut scanner, &cold).is_none());
    assert!(prepare(&mut scanner, &cold).is_none());
    cold.refilled = true;
    let [retrieved, binding] = prepare(&mut scanner, &cold).expect("resupplied draw on the same tip");
    assert_eq!((retrieved.payload, binding.payload), (request.payload.clone(), reference_tx.payload.clone()));
    let expected = [request.id(), reference_tx.id()].map(|id| TransactionOutpoint::new(id, 0));
    let mut unrelated = before.clone();
    let payer = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([12; 32]);
    let other = kaspa_pq_validator_core::palw_carrier::fund_holder_carrier(
        &config,
        &payer,
        fund[0],
        &initial,
        reference_tx.payload.clone(),
        2_000_000,
    )
    .unwrap();
    unrelated.include(other);
    assert!(prepare(&mut fees, &unrelated).is_none());
    let mut split = before.clone();
    let mut reference_first = before.clone();
    reference_first.include(reference_tx.clone());
    let retry = prepare(&mut fees, &reference_first).unwrap();
    assert_eq!(retry.each_ref().map(|tx| tx.inputs[0].previous_outpoint), [fund[0], expected[1]]);
    assert_eq!(retry[0], request);
    let mut replacement = configure(true, Some(reference.claim)).unwrap().unwrap();
    assert_eq!(prepare(&mut replacement, &reference_first).unwrap(), retry);
    split.include(request);
    let retry = prepare(&mut fees, &split).unwrap();
    assert_eq!(retry.each_ref().map(|tx| tx.inputs[0].previous_outpoint), [expected[0], fund[1]]);
    assert_eq!(retry[1], reference_tx);
    split.include(reference_tx);
    let mut disabled = configure(false, Some(reference.claim)).unwrap().unwrap();
    assert!(prepare(&mut disabled, &split).is_none());
    let mut restarted = configure(true, Some(reference.claim)).unwrap().unwrap();
    let instance: Arc<dyn ConsensusApi> = Arc::new(split.clone());
    restarted.bind_material_view(Arc::downgrade(&instance), 1);
    let retry = prepare(&mut restarted, &split).unwrap();
    assert_eq!(restarted.pending_material_points(split.get_sink()), Some(expected));
    assert_eq!(restarted.pending_material_points(before.get_sink()), Some(fund));
    assert_eq!(retry.each_ref().map(|tx| tx.inputs[0].previous_outpoint), expected);
    assert_eq!(prepare(&mut restarted, &before).unwrap().map(|tx| tx.inputs[0].previous_outpoint), fund);
    assert_eq!(prepare(&mut restarted, &split).unwrap().map(|tx| tx.id()), retry.each_ref().map(|tx| tx.id()));
    restarted.bind_material_view(Arc::downgrade(&instance), 2);
    assert_eq!(restarted.pending_material_points(split.get_sink()), Some(fund));
    assert_eq!(prepare(&mut restarted, &split).unwrap().each_ref().map(|tx| tx.id()), retry.each_ref().map(|tx| tx.id()));
    for tx in retry {
        split.include(tx);
    }
    assert!(prepare(&mut restarted, &split).is_none());
}

#[test]
fn source_only_answers_a_pending_seat_with_its_retained_record() {
    use kaspa_consensus_core::palw_qf1::{
        TreeBuilder, TreeKind,
        terminal::{END_BYTES, LAST_CHUNK_BYTES},
    };
    let d = tempfile::tempdir().unwrap();
    let fee_key = d.path().join("ready-fee.seed");
    fs::write(&fee_key, [12; 32]).unwrap();
    fs::set_permissions(fee_key, fs::Permissions::from_mode(0o600)).unwrap();
    let id = Hash64::from_u64_word;
    let reference = Moe2AwardReference { claim: id(1), attempt: [4; 32], close: id(2), slot: 3, reservation: id(4) };
    let actor = id(5);
    let points = [6, 7].map(|n| TransactionOutpoint::new(id(n), 0));
    let entry =
        serde_json::json!({"original":reference.claim, "actor":actor,"outpoints":points.map(|p| format!("{}:0",p.transaction_id))});
    let mut spec = serde_json::json!({"maximum_fee_sompi":2_000_000,"outpoints":[[null,null,null,null],[null,null,null,null]],"panel_answers":[entry]});
    let write = |spec: &serde_json::Value| fs::write(d.path().join("ready-fees.json"), serde_json::to_vec(spec).unwrap()).unwrap();
    write(&spec);
    let mut fees = ReadyFees::open(d.path()).unwrap().unwrap();
    assert!(!fees.requires_exchange());
    assert!(matches!(fees.material_tasks()[..], [MaterialTask::Answer(0)]));
    let coin = UtxoEntry::new(
        25_000_000,
        kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &kaspa_hashes::blake2b_512_address_payload(fees.payer.verification_key.as_ref()).as_bytes(),
        ),
        0,
        false,
    );
    let request =
        block(id(10), vec![Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, reference.encode().to_vec())]);
    let draw = PanelReplayDuty {
        original: reference.claim,
        original_block: id(11),
        selected: vec![actor],
        chain: [1; 64],
        certificate: id(12),
        deadline: 100,
        duty: [2; 64],
    };
    let request_id = request.hash();
    let mut reader = Selected {
        side: None,
        pruned_body: None,
        refilled: false,
        blocks: vec![request],
        coins: points.map(|p| (p, coin.clone())).into(),
        draw,
        reference,
        case: None,
    };
    let config = Config::new(Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12)));
    let prepare = |fees: &mut ReadyFees, reader: &Selected| fees.answer_pair(0, reader, &config, reader.get_sink());
    assert!(prepare(&mut fees, &reader).unwrap().is_none());
    let chunk = [1; LAST_CHUNK_BYTES];
    let end = [2; END_BYTES];
    let mut tree = TreeBuilder::with_openings(reference.attempt, TreeKind::Trace, 2, 2, [Some(0), Some(1)]).unwrap();
    tree.push(&chunk).unwrap();
    tree.push(&end).unwrap();
    let (root, [p0, p1]) = tree.finish_with_openings().unwrap();
    // This reader supplies the stored Borsh row normally created by native request admission.
    let row = borsh::to_vec(&(request_id, 100u64, reference.attempt, Hash64::from_bytes(root.digest), 2u64, 1u64, true)).unwrap();
    reader.case = Some(borsh::from_slice(&row).unwrap());
    assert_eq!(prepare(&mut fees, &reader).unwrap_err().kind(), io::ErrorKind::NotFound);
    let mut discovery = spec.clone();
    discovery["panel_answers"][0].as_object_mut().unwrap().remove("original");
    write(&discovery);
    assert!(ReadyFees::open(d.path()).is_err(), "omitting an id alone must not broaden spending authority");
    discovery["panel_answers"][0]["discover_original"] = true.into();
    write(&discovery);
    let mut automatic = ReadyFees::open(d.path()).unwrap().unwrap();
    assert!(prepare(&mut automatic, &reader).unwrap().is_none());
    assert!(prepare(&mut automatic, &reader).unwrap().is_none());
    assert!(prepare(&mut automatic, &reader).unwrap().is_none()); // end of the deferred pass
    let file = d.path().join(format!("{}.end", reference.claim));
    let wire = [chunk.as_slice(), p0.as_flattened(), end.as_slice(), p1.as_flattened()].concat();
    fs::write(&file, &wire[1..]).unwrap();
    assert_eq!(prepare(&mut fees, &reader).unwrap_err().kind(), io::ErrorKind::InvalidData);
    fs::write(&file, wire).unwrap();
    let [reply, binding] = prepare(&mut fees, &reader).unwrap().unwrap();
    assert_eq!(reply.payload, kaspa_consensus_core::palw_tb1::panel_material::encode_material_reply(actor, &end, &p1).unwrap());
    assert_eq!(binding.payload, reference.encode());
    assert_eq!([reply.inputs[0].previous_outpoint, binding.inputs[0].previous_outpoint], points);
    assert!(prepare(&mut automatic, &reader).unwrap().is_none()); // first page of the next pass
    let discovered = prepare(&mut automatic, &reader).unwrap().expect("new disclosure at unchanged tip");
    assert_eq!(discovered, [reply.clone(), binding.clone()]);
    let mut reopened = ReadyFees::open(d.path()).unwrap().unwrap();
    assert!(prepare(&mut reopened, &reader).unwrap().is_none());
    assert_eq!(prepare(&mut reopened, &reader).unwrap().unwrap(), discovered);
    let mut closed = reader.clone();
    closed.case = None;
    assert!(prepare(&mut reopened, &closed).unwrap().is_none());
    let mut overlapping = discovery.clone();
    let mut named = entry.clone();
    named["outpoints"] = serde_json::json!([format!("{}:0", id(81)), format!("{}:0", id(82))]);
    overlapping["panel_answers"].as_array_mut().unwrap().push(named);
    write(&overlapping);
    assert!(ReadyFees::open(d.path()).err().unwrap().to_string().contains("overlapping"));
    discovery["panel_answers"][0]["retry_from_change"] = true.into();
    write(&discovery);
    assert!(ReadyFees::open(d.path()).is_err());
    let before = reader.clone();
    let change = [reply.id(), binding.id()].map(|id| TransactionOutpoint::new(id, 0));
    reader.include(reply);
    assert!(prepare(&mut fees, &reader).unwrap().is_none());
    let mut partial = reader.clone();
    let mut reference_first = before.clone();
    reference_first.include(binding.clone());
    reader.include(binding);
    assert!(prepare(&mut fees, &reader).unwrap().is_none());
    spec["panel_answers"][0]["retry_from_change"] = true.into();
    write(&spec);
    let mut restarted = ReadyFees::open(d.path()).unwrap().unwrap();
    for (branch, expected) in [(&partial, [change[0], points[1]]), (&reference_first, [points[0], change[1]])] {
        let retry = prepare(&mut restarted, branch).unwrap().unwrap();
        assert_eq!(retry.each_ref().map(|tx| tx.inputs[0].previous_outpoint), expected);
    }
    partial.coins.remove(&change[0]);
    assert!(prepare(&mut restarted, &partial).unwrap().is_none());
    // Matching inputs and payloads on another fork cannot authorize a retry against
    // a request block outside that fork, even if both change UTXOs are live.
    let mut other_request = reader.clone();
    let side = block(id(90), before.blocks[0].transactions.iter().cloned().collect());
    let side_id = side.hash();
    let row = borsh::to_vec(&(side_id, 100u64, reference.attempt, Hash64::from_bytes(root.digest), 2u64, 1u64, true)).unwrap();
    other_request.case = Some(borsh::from_slice(&row).unwrap());
    // The node can serve the side block's accepted body without selecting its branch.
    other_request.side = Some(side);
    assert!(prepare(&mut restarted, &other_request).unwrap().is_none());
    other_request.coins = before.coins.clone();
    assert!(prepare(&mut restarted, &other_request).unwrap().is_none());
    // A pruned selected request cannot borrow its reference from a detached Original.
    let mut missing_request = before.clone();
    missing_request.pruned_body = Some(request_id);
    missing_request.draw.original_block = side_id;
    missing_request.side = other_request.side.clone();
    assert_eq!(prepare(&mut restarted, &missing_request).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    let mut answered = reader.clone();
    answered.case = None;
    assert!(prepare(&mut restarted, &answered).unwrap().is_none());
    let mut missing_change = reader.clone();
    missing_change.coins.remove(&change[0]);
    assert!(prepare(&mut restarted, &missing_change).unwrap().is_none());
    let instance: Arc<dyn ConsensusApi> = Arc::new(reader.clone());
    restarted.bind_material_view(Arc::downgrade(&instance), 1);
    let retry = prepare(&mut restarted, &reader).unwrap().unwrap();
    assert_eq!(retry.each_ref().map(|tx| tx.inputs[0].previous_outpoint), change);
    assert_eq!(restarted.task_points(reader.get_sink(), MaterialTask::Answer(0)), Some(change));
    assert_eq!(prepare(&mut restarted, &before).unwrap().unwrap().map(|tx| tx.inputs[0].previous_outpoint), points);
    assert_eq!(prepare(&mut restarted, &reader).unwrap().unwrap().map(|tx| tx.id()), retry.each_ref().map(|tx| tx.id()));
    let replacement: Arc<dyn ConsensusApi> = Arc::new(reader.clone());
    restarted.bind_material_view(Arc::downgrade(&replacement), 1);
    assert_eq!(restarted.task_points(reader.get_sink(), MaterialTask::Answer(0)), Some(points));
    assert_eq!(prepare(&mut restarted, &reader).unwrap().unwrap().each_ref().map(|tx| tx.id()), retry.each_ref().map(|tx| tx.id()));
    for tx in retry {
        reader.include(tx);
    }
    assert!(prepare(&mut restarted, &reader).unwrap().is_none());
    spec["panel_answers"].as_array_mut().unwrap().push(entry);
    write(&spec);
    assert!(ReadyFees::open(d.path()).is_err());
}

#[test]
fn configured_openings_can_request_a_second_batch_while_the_first_is_pending() {
    use kaspa_consensus_core::palw_qf1::TreeKind;
    let batch = PALW_CARRIAGE_MAX_OPENINGS_PER_CALL;
    let mut openings: Vec<_> = (0..batch + 2).map(|n| PublicOpening { tree: TreeKind::Trace, index: n as u64, tile: None }).collect();
    assert!(valid_opening_sequence(&openings));
    let mut sizes = Vec::new();
    let next = next_opening_batch(&openings, |items| {
        sizes.push(items.len());
        Ok((items[0].index == batch as u64).then_some(items[0].index))
    })
    .unwrap();
    assert_eq!(next, Some(batch as u64));
    assert_eq!(sizes, [batch, 2]);
    // A reorg can make the first batch eligible again. No local cursor skips it.
    assert_eq!(next_opening_batch(&openings, |items| Ok(Some(items[0].index))).unwrap(), Some(0));
    let prior = openings[batch - 1];
    openings[batch] = prior;
    assert!(!valid_opening_sequence(&openings));
}

#[test]
fn unavailable_original_does_not_hide_other_opening_requests_on_the_same_tip() {
    struct Reader {
        tip: Hash64,
        virtual_daa: u64,
        quotes: Mutex<Vec<Hash64>>,
    }
    impl ConsensusApi for Reader {
        fn get_sink(&self) -> Hash64 {
            self.tip
        }
        fn get_virtual_daa_score(&self) -> u64 {
            self.virtual_daa
        }
        fn get_virtual_utxo_entry(&self, _: TransactionOutpoint) -> Option<UtxoEntry> {
            Some(UtxoEntry::new(5_000_000, Default::default(), 0, false))
        }
        fn palw_qf1_live_original_page(
            &self,
            _: Hash64,
            after: Option<Hash64>,
        ) -> io::Result<(Vec<(Hash64, Hash64)>, Option<Hash64>)> {
            assert!(after.is_none());
            Ok(([(1, 3), (2, 4)].map(|(a, b)| (Hash64::from_u64_word(a), Hash64::from_u64_word(b))).to_vec(), None))
        }
        fn palw_qf1_public_opening_request(&self, _: Hash64, claim: Hash64, _: &[PublicOpening]) -> io::Result<Option<[Vec<u8>; 2]>> {
            let mut quotes = self.quotes.lock().unwrap();
            quotes.push(claim);
            if quotes.len() == 1 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(None)
        }
    }
    let id = Hash64::from_u64_word;
    let mut reader = Reader { tip: id(5), virtual_daa: 12, quotes: Default::default() };
    let dir = tempfile::tempdir().unwrap();
    let seed = dir.path().join("ready-fee.seed");
    fs::write(&seed, [8; 32]).unwrap();
    fs::set_permissions(seed, fs::Permissions::from_mode(0o600)).unwrap();
    let spec = serde_json::json!({"maximum_fee_sompi":1_000_000,"outpoints":[[null,null,null,null],[null,null,null,null]],
        "panel_material":{"outpoints":[format!("{}:0", id(7)),format!("{}:0", id(8))],"public_request":true,
                          "public_openings":[{"tree":"trace","index":0,"tile":null}]}});
    fs::write(dir.path().join("ready-fees.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
    let mut fees = ReadyFees::open(dir.path()).unwrap().unwrap();
    let config = Config::new(Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12)));
    for _ in 0..3 {
        assert!(fees.material_pair(&reader, &config, reader.tip).unwrap().is_none());
    }
    assert_eq!(*reader.quotes.lock().unwrap(), [id(1), id(2), id(1), id(2)]);
    reader.virtual_daa += 1;
    for _ in 0..2 {
        assert!(fees.material_pair(&reader, &config, reader.tip).unwrap().is_none());
    }
    assert_eq!(*reader.quotes.lock().unwrap(), [id(1), id(2), id(1), id(2), id(1), id(2)]);
}
