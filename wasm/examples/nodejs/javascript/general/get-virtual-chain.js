// @ts-ignore
globalThis.WebSocket = require("websocket").w3cwebsocket; // W3C WebSocket module shim

const kaspa = require("../../../../nodejs/kaspa");
const { parseArgs } = require("../utils");
const { RpcClient, Resolver } = kaspa;

kaspa.initConsolePanicHook();

const { networkId, encoding } = parseArgs();

(async () => {
  const rpc = new RpcClient({
    // url : "127.0.0.1",
    // encoding,
    resolver: new Resolver(),
    networkId: "mainnet",
  });
  console.log(`Resolving RPC endpoint...`);
  await rpc.connect();
  console.log(`Connecting to ${rpc.url}`);

  console.log("Getting known block hash from node...");

  const info = await rpc.getBlockDagInfo();
  const sinkHash = info.sink;

  console.log(`Found sink hash: ${sinkHash}`);

  console.log("Getting virtual chain from sink hash...");

  // Both calls sample the same starting hash independently. An unchanged sink gives no additions.
  // 1. Only additions with sink.blueScore - block.blueScore > 30 qualify.
  // A gap of 30 is excluded and 31 qualifies. This measures neither blocks nor DAA.
  // The RPC can return an empty batch without waiting for the gap to grow.
  const virtualChainFromBlockResponseOne = await rpc.getVirtualChainFromBlock({
    startHash: sinkHash,
    includeAcceptedTransactionIds: true,
    minConfirmationCount: 30,
  });
  console.log({ virtualChainFromBlockResponseOne });

  // 2. Omitting minConfirmationCount has the same effect as zero. Batch limits still apply.
  // For a sync client, undo removedChainBlockHashes in order before applying additions
  // and their accepted IDs. Save the last applied addedChainBlockHashes entry as startHash.
  // If none were added, keep the local tip after rollback. Check getPalwSettlement
  // and the applicable contract separately for payment settlement.
  const virtualChainFromBlockResponseTwo = await rpc.getVirtualChainFromBlock({
    startHash: sinkHash,
    includeAcceptedTransactionIds: true,
  });
  console.log({ virtualChainFromBlockResponseTwo });

  await rpc.disconnect();
  console.log("bye!");
})();
