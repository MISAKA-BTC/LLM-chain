//! Read-only replay of a public, unsigned RPC template capture. Takes no private input.
use kaspa_consensus_core::block::Block;
use kaspa_rpc_core::RpcRawBlock;
use misaka_palw_remote::template::{check_template_body_v1, template_pays_v1};
use serde_json::{Value, json};

fn main() {
    let rows: Vec<Value> = serde_json::from_reader(std::io::stdin().lock()).unwrap();
    assert!((3..=4).contains(&rows.len()));
    let mut result = Vec::new();
    for row in &rows {
        assert_eq!(row["raw"]["header"], row["header"]);
        assert_eq!(row["pay"], rows[0]["pay"]);
        let pay = kaspa_addresses::Address::try_from(row["pay"].as_str().unwrap()).unwrap();
        let raw: RpcRawBlock = serde_json::from_value(row["raw"].clone()).unwrap();
        let block = Block::try_from(raw).unwrap();
        check_template_body_v1(&block).unwrap();
        assert_eq!(
            template_pays_v1(&block),
            Some(kaspa_txscript::pay_to_address_script(&pay))
        );
        let bytes = serde_json::to_vec(&RpcRawBlock::from(&block)).unwrap();
        let copy = Block::try_from(serde_json::from_slice::<RpcRawBlock>(&bytes).unwrap()).unwrap();
        check_template_body_v1(&copy).unwrap();
        assert_eq!(copy.header.hash, block.header.hash);
        assert_eq!(
            bytes,
            serde_json::to_vec(&RpcRawBlock::from(&copy)).unwrap()
        );
        result.push(json!({"template":block.header.hash.to_string(),"transactions":block.transactions.len(),
            "headerVersion":block.header.version,"daa":block.header.daa_score,"serializedJsonBytes":bytes.len(),
            "rewardScriptMatched":true,"roundTripMatched":true}));
    }
    println!("{}", serde_json::to_string_pretty(&result).unwrap());
}
