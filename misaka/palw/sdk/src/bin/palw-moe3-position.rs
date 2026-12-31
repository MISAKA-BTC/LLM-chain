//! Read a pinned POSITION account or prepare the lifecycle payload for the native wallet.
use kaspa_consensus_core::{Hash64, palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
use kaspa_rpc_core::GetMoe3PositionRequest;
use kaspa_wrpc_client::{
    KaspaRpcClient, WrpcEncoding,
    client::{ConnectOptions, ConnectStrategy},
};
use misaka_palw_sdk::moe3_position::{PositionAction, position_order};
use std::{error::Error, time::Duration};

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [op, endpoint, request] if op == "read" => {
            let request: GetMoe3PositionRequest = serde_json::from_str(request)?;
            let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build()?;
            rt.block_on(async {
                let client = KaspaRpcClient::new(WrpcEncoding::Borsh, Some(endpoint), None, None, None)?;
                client
                    .connect(Some(ConnectOptions {
                        block_async_connect: true,
                        connect_timeout: Some(Duration::from_secs(30)),
                        strategy: ConnectStrategy::Fallback,
                        ..Default::default()
                    }))
                    .await?;
                let result = misaka_palw_sdk::moe3_position::read_position(&client, request).await;
                let disconnected = client.disconnect().await;
                let response = result.map_err(|e| e.wrpc_message())?;
                disconnected?;
                println!("{}", serde_json::to_string(&response)?);
                Ok::<_, Box<dyn Error>>(())
            })
        }
        [op, genesis, model, bond, deadline, nonce, action] if op == "payload" => {
            let bond = if bond == "-" {
                None
            } else {
                let (tx, index) = bond.split_once(':').ok_or("expected bond txid:index")?;
                Some(PalwBondKeyV2(TransactionOutpoint::new(tx.parse()?, index.parse()?)))
            };
            let order = position_order(
                genesis.parse::<Hash64>()?,
                model.parse()?,
                bond,
                deadline.parse()?,
                nonce.parse()?,
                serde_json::from_str::<PositionAction>(action)?,
            )?;
            for byte in order.payload() {
                print!("{byte:02x}");
            }
            println!();
            Ok(())
        }
        _ => {
            Err("usage: palw-moe3-position read ENDPOINT REQUEST_JSON | payload GENESIS MODEL BOND_OR_- DEADLINE NONCE ACTION_JSON"
                .into())
        }
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
