//! Exercise the resident funding decision against a selected-chain reader.
//! The native consensus fixture separately mines both carriers and the retry.
use super::*;
use kaspa_consensus_core::{
    Hash64,
    block::Block,
    errors::{consensus::ConsensusResult, pruning::PruningImportResult},
    header::Header,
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
    coins: HashMap<TransactionOutpoint, UtxoEntry>,
    draw: PanelReplayDuty,
    reference: Moe2AwardReference,
}

impl ConsensusApi for Selected {
    fn get_sink(&self) -> Hash64 {
        self.blocks.last().unwrap().hash()
    }
    fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
        Ok((Default::default(), true))
    }
    fn get_block(&self, hash: Hash64) -> ConsensusResult<Block> {
        Ok(self.blocks.iter().find(|b| b.hash() == hash).unwrap().clone())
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
    fn get_virtual_utxo_entry(&self, point: TransactionOutpoint) -> Option<UtxoEntry> {
        self.coins.get(&point).cloned()
    }
    fn palw_qf1_material_duties(&self, tip: Hash64, actor: Hash64, _: Option<Hash64>, _: usize) -> io::Result<PanelMaterialDuties> {
        assert_eq!(tip, self.get_sink());
        assert!(self.draw.selected.contains(&actor));
        Ok(PanelMaterialDuties { draws: vec![self.draw.clone()], next_after: None })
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
    let actor = actor_id(&fees.panel_material.as_ref().unwrap().seat.verification_key);
    let mut body = [0; QF1_ORIGINAL_BODY_BYTES];
    body[24..32].copy_from_slice(&5u64.to_le_bytes());
    let original = Qf1OriginalCarrier { body: &body, signature: &[0; 3309] }.encode();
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
    let before = Selected { blocks: vec![origin], coins: fund.map(|p| (p, initial.clone())).into(), draw, reference };
    let config = Config::new(Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12)));
    let prepare = |fees: &mut ReadyFees, chain: &Selected| fees.material_pair(chain, &config, chain.get_sink()).unwrap();
    let [request, reference_tx] = prepare(&mut fees, &before).unwrap();
    let expected = [request.id(), reference_tx.id()].map(|id| TransactionOutpoint::new(id, 0));
    let mut split = before.clone();
    split.include(request);
    assert!(prepare(&mut fees, &split).is_none());
    split.include(reference_tx);
    let mut disabled = configure(false, Some(reference.claim)).unwrap().unwrap();
    assert!(prepare(&mut disabled, &split).is_none());
    let mut restarted = configure(true, Some(reference.claim)).unwrap().unwrap();
    let retry = prepare(&mut restarted, &split).unwrap();
    assert_eq!(restarted.pending_material_points(split.get_sink()), Some(expected));
    assert_eq!(restarted.pending_material_points(before.get_sink()), Some(fund));
    assert_eq!(retry.each_ref().map(|tx| tx.inputs[0].previous_outpoint), expected);
    assert_eq!(prepare(&mut restarted, &before).unwrap().map(|tx| tx.inputs[0].previous_outpoint), fund);
    assert_eq!(prepare(&mut restarted, &split).unwrap().map(|tx| tx.id()), retry.each_ref().map(|tx| tx.id()));
    for tx in retry {
        split.include(tx);
    }
    assert!(prepare(&mut restarted, &split).is_none());
}
