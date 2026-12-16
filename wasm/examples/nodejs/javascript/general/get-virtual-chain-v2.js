// @ts-ignore
// Return a new cursor only after every removal and acceptance has been logged.
// A persistent indexer should commit its journal and cursor in one transaction.
async function logPage(rpc, startHash, page, log = console.info) {
  const { removedChainBlockHashes: removed, addedChainBlockHashes: added,
    chainBlockAcceptedTransactions: accepted } = page;
  if (![removed, added, accepted].every(Array.isArray)) {
    throw new Error("Expected chain and acceptance arrays");
  }
  if (removed.length && removed[0] !== startHash) {
    throw new Error("Removal does not start at the saved tip");
  }
  if (added.length !== accepted.length ||
      added.some((hash, i) => hash !== accepted[i].chainBlockHeader.hash || !Array.isArray(accepted[i].acceptedTransactions))) {
    throw new Error("Acceptance data does not match the added chain");
  }

  let next = added.at(-1) ?? startHash;
  if (removed.length && !added.length) {
    // No local history in this example. Recover the common ancestor from the last removal.
    const hash = removed.at(-1);
    const { block } = await rpc.getBlock({ hash, includeTransactions: false });
    const parent = block.verboseData?.selectedParentHash;
    if (block.verboseData?.hash !== hash || !parent || removed.includes(parent)) {
      throw new Error("Cannot resolve the surviving tip");
    }
    next = parent;
  }

  for (const hash of removed) await log("Removed block hash:", hash);
  for (const [i, hash] of added.entries()) {
    await log("Added block hash:", hash);
    await log(accepted[i].chainBlockHeader);
    await log(accepted[i].acceptedTransactions);
  }
  return next;
}

module.exports = { logPage };

async function main() {
  globalThis.WebSocket = require("websocket").w3cwebsocket; // W3C WebSocket module shim

  const kaspa = require("../../../../nodejs/kaspa");

  kaspa.initConsolePanicHook();

  const delay = (ms) => new Promise((res) => setTimeout(res, ms));

  const { RpcClient, Encoding } = kaspa;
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

      lowHash = await logPage(rpc, lowHash, vspc);

      console.info("Time span:", Date.now() - date.getTime(), "ms");
    } catch (innerErr) {
      console.error("Error in loop iteration:", innerErr);
      // keep running despite errors
    }

    // wait 10 seconds before next iteration
    await delay(10000);
  }
}

if (require.main === module) {
  main().catch(error => { console.error(error); process.exitCode = 1; });
}
