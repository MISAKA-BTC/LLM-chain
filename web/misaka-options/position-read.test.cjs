const assert = require('node:assert/strict');
const test = require('node:test');
const { read, describe, track } = require('./position-read.js');
const old = '1'.repeat(128), fresh = '2'.repeat(128);
const params = { model: 'A'.repeat(128), owner: 'user', spender: 'spender' };
const good = { parent: fresh, model: params.model.toLowerCase(), quantityProfile: 'MOE3', decimals: 8 };
const stale = { code: 'NativeUnavailable', retry: 'AfterStateChange', parent: old };
const error = diagnostic => Object.assign(new Error('read failed'), { diagnostic });
const yes = () => true;
function calls(...replies) {
  const seen = [];
  const rpc = async (method, args) => {
    seen.push([method, args]);
    const reply = replies.shift();
    if (reply instanceof Error) throw reply;
    return reply;
  };
  return { rpc, seen };
}
test('a changed parent refreshes the whole read exactly once', async () => {
  const { rpc, seen } = calls({sink: old}, error(stale), {sink: fresh}, good);
  assert.deepEqual(await read(rpc, params, yes), { parent: fresh, view: good });
  assert.deepEqual(seen, [old, fresh].flatMap(parent => [
    ['getSink', {}], ['getMoe3Position', {...params, parent, bondTxid: '', bondIndex: 0}]
  ]));
});
test('same parent or repeated unavailability preserves the diagnostic', async () => {
  for (const sink of [old, fresh]) {
    const last = error({...stale, parent: sink});
    const { rpc, seen } = calls({sink: old}, error(stale), {sink}, last);
    await assert.rejects(read(rpc, params, yes), e => e.diagnostic.parent === sink);
    assert.equal(seen.length, sink === old ? 3 : 4);
    assert.match(describe(last), /Balance unknown.*selected ledger/);
  }
});
test('no retries for absent market, foreign parent, unsupported retry policy or transport error', async () => {
  const absent = error({...stale, code: 'NotFinalized'});
  for (const err of [absent, error({...stale, parent: fresh}), error({...stale, retry: 'Never'}), new Error('EOF')]) {
    const { rpc, seen } = calls({sink: old}, err);
    await assert.rejects(read(rpc, params, yes), e => e === err);
    assert.equal(seen.length, 2);
  }
  assert.match(describe(absent), /Balance unknown.*MOE3 market/);
  assert.match(describe(absent), /NotFinalized/);
});
test('retains response binding on the second read', async () => {
  for (const change of [{parent: old}, {model: old}, {quantityProfile: 'MOE2'}, {decimals: 0}]) {
    const { rpc } = calls({sink: old}, error(stale), {sink: fresh}, {...good, ...change});
    await assert.rejects(read(rpc, params, yes), /differs/);
  }
});
test('a superseded form does not issue another account request', async () => {
  const { rpc, seen } = calls({sink: old}, error(stale), {sink: fresh});
  assert.equal(await read(rpc, params, () => seen.length < 3), null);
  assert.equal(seen.length, 3);
});
test('edits, resubmission and navigation invalidate pending results', async () => {
  const form = new EventTarget();
  const output = { textContent: 'previous owner', isConnected: true };
  const begin = track(form, output);
  const active = begin();
  const { rpc, seen } = calls({sink: old}, error(stale));
  const pending = read(rpc, params, active);
  form.dispatchEvent(new Event('input'));
  assert.equal(output.textContent, '');
  assert.equal(await pending, null);
  assert.equal(seen.length, 1);
  const first = begin();
  const second = begin();
  assert.equal(first(), false);
  assert.equal(second(), true);
  output.isConnected = false;
  assert.equal(second(), false);
});
