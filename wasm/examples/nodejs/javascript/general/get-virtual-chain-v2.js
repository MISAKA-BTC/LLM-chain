// @ts-ignore
globalThis.WebSocket = require("websocket").w3cwebsocket; // W3C WebSocket module shim

const kaspa = require("../../../../nodejs/kaspa");
const { RpcClient, Encoding } = kaspa;

kaspa.initConsolePanicHook();

const delay = (ms) => new Promise((res) => setTimeout(res, ms));

(async () => {
  const rpc = new RpcClient({
    url: "127.0.0.1",
    encoding: Encoding.Borsh,
    // resolver: new Resolver(),
    networkId: "mainnet",
  });
  console.log(`Resolving RPC endpoint...`);
  await rpc.connect();
  console.log(`Connecting to ${rpc.url}`);

  console.log("Getting known block hash from node...");

  const info = await rpc.getBlockDagInfo();
  console.info("BlockDagInfo:", info);

  // Start this log-only example at the current sink. An indexer resumes from its saved hash.
  let lowHash = info.sink;
  console.info("Starting lowHash (sink):", lowHash);

  await delay(1000);

  // Main loop - runs forever every 10 seconds
  while (true) {
    try {
      const date = new Date();
      // Positive N requires sink.blueScore - block.blueScore > N for additions.
      // With N = 10, a gap of 10 is excluded and 11 qualifies. Zero or omission
      // disables this filter. Batch limits still apply. Blue score measures neither
      // block count nor DAA. Check getPalwSettlement and the applicable contract for payments.
      const vspc = await rpc.getVirtualChainFromBlockV2({
        startHash: lowHash,
        minConfirmationCount: 10,
        dataVerbosityLevel: "High",
      });
      console.info("VSPC Info:", vspc);

      // A persistent indexer first undoes removals in order, starting at the old tip.
      // Then apply additions with their acceptance data and commit the resulting tip
      // as the next startHash. Use the last applied addition, or the local tip after
      // rollback if there are no additions. This logger keeps no rollback journal.
      for (const hash of vspc.removedChainBlockHashes) {
        console.info("Removed block hash:", hash);
      }

      for (const hash of vspc.addedChainBlockHashes) {
        console.info("Added block hash:", hash);
        lowHash = hash;
      }

      for (const cbat of vspc.chainBlockAcceptedTransactions) {
        // Do something with the chain block header
        console.info(cbat.chainBlockHeader);
        // Do something with the accepted transactions
        console.info(cbat.acceptedTransactions);
      }

      console.info("Time span:", Date.now() - date.getTime(), "ms");
    } catch (innerErr) {
      console.error("Error in loop iteration:", innerErr);
      // keep running despite errors
    }

    // wait 10 seconds before next iteration
    await delay(10000);
  }
})();
