const { test } = require("node:test");
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { gunzipSync } = require("node:zlib");
const { createHash } = require("node:crypto");
const { join } = require("node:path");
const { logPage } = require("../examples/nodejs/javascript/general/get-virtual-chain-v2.js");

function page(removed, added) {
  return {
    removedChainBlockHashes: removed,
    addedChainBlockHashes: added,
    chainBlockAcceptedTransactions: added.map(hash => ({ chainBlockHeader: { hash }, acceptedTransactions: [] })),
  };
}

test("a removal-only response resumes from the surviving selected parent", async () => {
  const seen = [];
  const rpc = { async getBlock(request) {
    assert.deepEqual(request, { hash: "old1", includeTransactions: false });
    return { block: { verboseData: { hash: "old1", selectedParentHash: "base" } } };
  } };
  const cursor = await logPage(rpc, "old2", page(["old2", "old1"], []), (_, hash) => seen.push(hash));
  assert.deepEqual(seen, ["old2", "old1"]);
  assert.equal(cursor, "base");
  assert.equal(await logPage({}, cursor, page([], [])), cursor);
});

test("missing or contradictory block identity never advances the cursor", async () => {
  for (const verboseData of [undefined, {hash: "other", selectedParentHash: "base"}, {hash: "old", selectedParentHash: "old"}]) {
    const rpc = { getBlock: async () => ({ block: { verboseData } }) };
    await assert.rejects(logPage(rpc, "old", page(["old"], [])), /surviving tip/);
  }
  await assert.rejects(logPage({}, "old", page(["another"], ["new"])), /saved tip/);
  const bad = page([], ["new"]);
  bad.chainBlockAcceptedTransactions[0].chainBlockHeader.hash = "other";
  await assert.rejects(logPage({}, "old", bad), /Acceptance data/);
});

test("failure in acceptance processing leaves the old cursor retryable", async () => {
  const change = page(["old"], ["new1", "new2"]);
  let cursor = "old";
  await assert.rejects(async () => {
    cursor = await logPage({}, cursor, change, value => {
      if (Array.isArray(value)) throw new Error("failed to process transactions");
    });
  }, /failed to process/);
  assert.equal(cursor, "old");
  const seen = [];
  cursor = await logPage({}, cursor, change, (_, hash) => { if (hash) seen.push(hash); });
  assert.deepEqual(seen, ["old", "new1", "new2"]);
  assert.equal(cursor, "new2");
});

test("asynchronous consumer failure and missing arrays cannot advance the cursor", async () => {
  const change = page(["old"], ["next"]);
  await assert.rejects(logPage({}, "old", change, async value => {
    if (Array.isArray(value)) throw new Error("acceptance callback failed");
  }), /callback failed/);
  for (const field of Object.keys(change)) {
    await assert.rejects(logPage({}, "old", { ...page([], []), [field]: { length: 0 } }), /arrays/);
  }
});

if (process.env.T12_EPOCH_ROOT) {
  test("public V2 N=11 returns one addition after reverting the old sibling", async () => {
    const raw = readFileSync(join(process.env.T12_EPOCH_ROOT, "sync42", "v2-11.gz"));
    assert.equal(createHash("sha256").update(raw).digest("hex"), "43f95467e731fc857b45781d263db9248c6a6a7ce080b49f2baeb72c4ec143fc");
    const [change] = JSON.parse(gunzipSync(raw));
    const old = change.removedChainBlockHashes[0];
    assert.match(old, /^5bc3de7a/);
    assert.equal(change.addedChainBlockHashes.length, 1);
    assert.match(await logPage({}, old, change, () => {}), /^9755c3bd/);
  });
}
