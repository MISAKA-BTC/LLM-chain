const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const source = fs.readFileSync(path.join(__dirname, '../app.js'), 'utf8');
const cards = {}, wrap = {};
let rpcCalls = 0;
const ctx = vm.createContext({
  document: {getElementById: id => id === 'minerCards' ? cards : wrap},
  overlayStats: {powAlgoId: null}, num: String, linkAddrShort: value => '[' + value + ']',
  rpc: async () => { rpcCalls++; throw new Error('Unexpected call'); },
});
function section(begin, end) {
  const first = source.indexOf(begin), last = source.indexOf(end, first + begin.length);
  assert(first >= 0 && last > first, begin);
  return source.slice(first, last);
}
vm.runInContext(section('const SUBNET =', '\n};') + '\n};\n' +
  section('function isPalwLane(', 'function powLaneCell(') +
  section('function isCoinbaseTx(', 'function fmtDur(') +
  section('async function refreshTxFeedInner(', 'function renderTxFeed(') +
  section('function observedCoinbase(', '/* -------------------------------- PEERS'), ctx);
const output = (address, value) => ({value, verboseData: {scriptPublicKeyAddress: address}});
const block = (lane, outputs) => ({header: {powAlgoId: lane}, transactions: [
  {inputs: [], subnetworkId: '01' + '00'.repeat(19), outputs}, {inputs: [], outputs: [output('other', 200)]},
]});
async function sample(...blocks) {
  ctx.collectRecentBlocks = async () => ({blocks});
  await ctx.minersScanRender();
  assert.equal(rpcCalls, 0);
  assert.doesNotMatch(cards.innerHTML, /hashrate/i);
  assert.doesNotMatch(wrap.innerHTML, /hashrate|largest|Share|Reward|\[other\]/i);
  return wrap.innerHTML;
}
(async () => {
  // Two distinct FALLBACK outputs at DAA 30559, custom address labels.
  const pair = block(6, [output('first', 686543), output('second', '626648')]);
  const html = await sample(block(0, []), pair);
  assert.match(html, /\[first\].*686,543.*\[second\].*626,648/s);
  const stats = ctx.observedCoinbase([pair, block(8, [])]);
  assert.equal(stats.known, 2);
  assert.equal(stats.mean, (686543 + 626648) / 2);
  for (const id of [undefined, null, ['01' + '00'.repeat(19)]]) {
    const malformed = block(8, [output('fake', 12)]);
    malformed.transactions[0].subnetworkId = id;
    assert.match(await sample(malformed), /No coinbase outputs/);
  }
  for (const lane of [0, undefined, 6, 8]) await sample(block(lane, []));
  ctx.overlayStats.powAlgoId = 6;
  const totals = await sample(block(0, [output('x', '9007199254740993'), output('x', 10n), output(null, 0)]));
  assert.match(totals, /\[x\].*>2<.*9,007,199,254,741,003/s);
  assert.match(totals, /Address unavailable.*>0</s);
  for (const bad of [null, undefined, -1, '1e6', 0.25, 2 ** 53, '18446744073709551616']) {
    const row = await sample(block(4, [output('x', bad), output('x', 4)]));
    assert.match(row, /Exact total unavailable/);
  }
  const malformed = block(4, [output('fake', 49)]);
  malformed.transactions[0].subnetworkId = '00'.repeat(20);
  assert.match(await sample(malformed, {header: {}, transactions: [{outputs: pair.transactions[0].outputs}]}), /No coinbase outputs/);
  assert.match(await sample(), /No coinbase outputs/);
  for (const recentLow of [null, 'tip']) {
    Object.assign(ctx, {recentLow, recentOutputAddresses: 2, meanCoinbaseOutputs: 123});
    await ctx.refreshTxFeedInner(null);
    assert.equal(ctx.recentOutputAddresses, null);
    assert.equal(ctx.meanCoinbaseOutputs, null);
  }
  console.log('Coinbase output tests passed');
})().catch(error => {console.error(error); process.exitCode = 1;});
