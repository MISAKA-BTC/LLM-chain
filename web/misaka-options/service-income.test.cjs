const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const {createHash, webcrypto} = require('node:crypto');
const {read} = require('./service-income.js');
const {track} = require('./position-read.js');
const source = name => fs.readFileSync(path.join(__dirname, name), 'utf8');
const app = source('app.js');
const permutation = app.slice(app.indexOf('const MASK64 ='), app.indexOf('function keccak256('));
const keccakF = vm.runInNewContext(permutation + '\nkeccakF');
const network = 'testnet-12';
const h = n => n.toString(16).padStart(128, '0');
const tip = h(80);
const fields = {claim:h(10), recipient:h(11), successor:''};
const large = '9007199254740993123';
const total = '9007199254740993223';
const yes = () => true;

// Independent encoder and Node digest implementation for the browser fixture.
function seal(doc) {
  const row = doc.state;
  const hash = s => Buffer.from(s, 'hex');
  function u32(n) { const b = Buffer.alloc(4); b.writeUInt32LE(n); return b; }
  function u64(s) { const b = Buffer.alloc(8); b.writeBigUInt64LE(BigInt(s)); return b; }
  const data = Buffer.concat([
    ...[doc.genesis, row.recipient, row.allocationBlock, row.allocationRoot, row.paymentBlock, row.transactionId].map(hash),
    u32(row.index), u64(row.outputSompi), u64(row.paymentUtxoDaa), u32(row.contributions.length),
    ...row.contributions.flatMap(e => [
      hash(e.claim), hash(e.work), hash(row.protocolProfile), hash(e.awardBlock), hash(e.fundingTransactionId),
      u32(e.fundingIndex), hash(row.allocationBlock), u64(row.allocationDaa), hash(row.recipient), u64(e.serviceSompi)
    ])
  ]);
  row.incomeJournalSha256 = createHash('sha256').update(data).digest('hex');
  row.incomeId = createHash('sha3-512').update('MISAKA/autonomous/native-service-income/v1').update(data).digest('hex');
  return doc;
}

function fixture(successor = '') {
  const event = {claim:fields.claim, work:h(9), awardBlock:h(12), fundingTransactionId:h(19), fundingIndex:5, serviceSompi:large};
  const other = {claim:h(20), work:h(31), awardBlock:h(35), fundingTransactionId:h(38), fundingIndex:4, serviceSompi:'100'};
  const directSpend = successor ? {
    offer:successor, job:h(45), transactionId:h(46), carrierIndex:1, changeIndex:0, changeLive:false,
    carrierBlock:h(47), acceptingBlock:tip, acceptingDaa:'100', changeSompi:'9007199254740993217', feeSompi:'6',
    acceptedOffer:{id:successor, job:h(45), version:2, minimalReview:true, class:h(41), accepted:{block:h(47), daa:'70'}}
  } : null;
  return seal({
    version:2, kind:'resident-service-income-v2', selectedBlock:tip, selectedDaa:'100', genesis:h(8),
    nativePostStateRoot:h(52), consensusParamsId:'a'.repeat(64), consensusScheduleId:'b'.repeat(64),
    configuredMinimalActivation:h(14), nativeMinimalActivation:h(14), importEpoch:'1', virtualGeneration:large,
    readOnly:true, spendingAuthorized:false, found:true,
    state:{...event, recipient:fields.recipient, class:h(41), reservation:h(32), protocolProfile:h(34),
      allocationBlock:h(18), allocationRoot:h(37), allocationDaa:'15', paymentBlock:h(40), paymentDaa:'15',
      paymentAcceptingBlock:h(39), paymentUtxoDaa:'22', transactionId:h(16), index:2, sourceLive:!successor,
      contributions:[event, other], outputSompi:total, directSpend}
  });
}
const response = doc => ({available:true, found:true, nowDaa:100, viewJson:JSON.stringify(doc)});
function transport(reply, after = tip) {
  const seen = [];
  const rpc = async (method, args) => {
    seen.push([method, args]);
    if (method === 'getServerInfo') return {networkId:network};
    if (method === 'getSink') return {sink:seen.length === 2 ? tip : after};
    assert.equal(method, 'getPalwFenceSchedule');
    return reply;
  };
  return {rpc, seen};
}
function lookup(doc, input = fields, after = tip) {
  return read(transport(response(doc), after).rpc, input, network, yes, keccakF, webcrypto.subtle);
}

test('observes the typed wRPC envelope and one pooled output without adding its share twice', async () => {
  const {rpc, seen} = transport(response(fixture()));
  const summary = await read(rpc, {...fields, claim:fields.claim.toUpperCase()}, network, yes, keccakF, webcrypto.subtle);
  const query = ['getPalwFenceSchedule', {view:'resident-service-income-v2', key:[tip,fields.claim,fields.recipient].join('/')}];
  assert.deepEqual(seen, [
    ['getServerInfo', {}], ['getSink', {}], query, query, ['getSink', {}]
  ]);
  assert.match(summary, /Node observation/);
  assert.ok(summary.includes('share  ' + large + ' sompi'));
  assert.ok(summary.includes('output  ' + total + ' sompi'));
  assert.match(summary, /unspent at this observation/);
  assert.doesNotMatch(summary, /verified|spendable|authorized/i);
});

test('direct successor uses the offer ID and accounts for fee and spent or live change', async () => {
  const successor = h(42), doc = fixture(successor);
  const {rpc, seen} = transport(response(doc));
  const summary = await read(rpc, {...fields, successor}, network, yes, keccakF, webcrypto.subtle);
  assert.equal(seen[2][1].key, [tip, fields.claim, fields.recipient, 'job', successor].join('/'));
  assert.match(summary, /Fee from the whole output  6 sompi/);
  assert.match(summary, /Change  9007199254740993217 sompi · already spent/);
  doc.state.directSpend.changeLive = true;
  assert.match(await lookup(doc, {...fields, successor}), /Change  9007199254740993217 sompi · unspent/);
  await assert.rejects(lookup(doc));
  await assert.rejects(lookup(fixture(), {...fields, successor}));
});

test('inconsistent bundle, missing fields, fabricated verification and out-of-range amounts fail closed', async () => {
  for (const alter of [
    d => d.version = 1, d => d.readOnly = false, d => d.spendingAuthorized = true, d => d.selectedBlock = h(4),
    d => d.nativeMinimalActivation = h(52), d => d.selectedDaa = '101', d => d.genesis = h(54),
    d => d.state.serviceSompi = total, d => d.state.outputSompi = '18446744073709551616',
    d => d.state.serviceSompi = 42, d => d.state.recipient = h(3), d => d.state.claim = h(20),
    d => d.state.paymentUtxoDaa = '14', d => d.state.paymentAcceptingBlock = tip,
    d => d.state.outputSompi = '01', d => delete d.state.contributions, d => d.state.contributions.reverse(),
    d => d.state.contributions[1].work = d.state.work, d => d.state.contributions[1].claim = fields.claim,
    d => d.state.contributions[1].fundingIndex = 4294967296, d => d.state.incomeId = h(4),
    d => d.state.incomeJournalSha256 = '7'.repeat(64), d => delete d.state.sourceLive,
    d => d.state.transactionId = h(68), d => delete d.state.directSpend
  ]) {
    const doc = fixture();
    doc.verified = true;
    alter(doc);
    await assert.rejects(lookup(doc), String(alter));
  }
});

test('rejects mismatched direct spends, even if the pooled payout still balances', async () => {
  const successor = h(42);
  for (const alter of [
    s => s.feeSompi = '5', s => s.changeSompi = '0', s => delete s.changeLive,
    s => s.offer = h(22), s => s.acceptedOffer.class = h(43), s => s.acceptedOffer.job = h(43),
    s => s.acceptedOffer.accepted.daa = '14', s => s.acceptedOffer.minimalReview = false,
    s => s.acceptingDaa = '99', s => s.carrierIndex = 0, s => s.changeIndex = 1,
    s => s.transactionId = h(16), s => s.acceptingBlock = s.carrierBlock
  ]) {
    const doc = fixture(successor);
    alter(doc.state.directSpend);
    await assert.rejects(lookup(doc, {...fields, successor}), String(alter));
  }
});

test('unavailable, missing and reorg observations never present a zero payment', async () => {
  for (const reply of [undefined, {available:false}, {available:true, found:false}]) {
    const result = await read(transport(reply).rpc, fields, network, yes, keccakF, webcrypto.subtle);
    assert.match(result, /unknown/);
    assert.doesNotMatch(result, /sompi/);
  }
  assert.match(await lookup(fixture(), fields, h(61)), /selected block changed/);
  const {rpc, seen} = transport(response(fixture()));
  await assert.rejects(read(rpc, fields, 'mainnet', yes, keccakF, webcrypto.subtle));
  assert.equal(seen.length, 1);
  for (const invalid of [{claim:h(0)}, {recipient:'x'}, {successor:fields.claim}]) {
    await assert.rejects(read(rpc, {...fields,...invalid}, network, yes, keccakF, webcrypto.subtle));
  }
  assert.equal(seen.length, 1);
});

test('supersession at every read boundary suppresses a stale result and further requests', async () => {
  for (let boundary = 0; boundary < 6; boundary++) {
    const {rpc, seen} = transport(response(fixture()));
    const current = () => seen.length < boundary;
    assert.equal(await read(rpc, fields, network, current, keccakF, webcrypto.subtle), null);
    assert.equal(seen.length, boundary);
  }
});

test('the deployed form clears old amounts immediately and ignores delayed errors and detached results', async () => {
  const handlers = {}, output = {isConnected:true, textContent:''};
  const form = {addEventListener(type, handler) { handlers[type] = handler; }};
  const context = {crypto:webcrypto, TextEncoder, FormData:class { constructor() {return Object.entries(fields);} }};
  context.window = context;
  vm.runInNewContext(source('service-income.js'), context);
  const {rpc} = transport(response(fixture()));
  let fail;
  const slow = new Promise((_, reject) => { fail = reject; });
  let first = true;
  context.window.MisakaServiceIncome.mount(form, output, (...args) => {
    if (first) { first = false; return slow; }
    return rpc(...args);
  }, network, track, keccakF);
  const submit = () => handlers.submit({preventDefault() {}});
  const stale = submit();
  await submit();
  assert.ok(output.textContent.includes(large));
  fail(new Error('stale RPC error'));
  await stale;
  assert.ok(output.textContent.includes(large));
  handlers.input();
  assert.equal(output.textContent, '');
  const detached = submit();
  output.isConnected = false;
  await detached;
  assert.doesNotMatch(output.textContent, /sompi/);
  assert.match(app, /MisakaServiceIncome\.mount\(\$\('#serviceIncome'\)/);
  const page = source('index.html');
  assert.ok(page.includes('src="service-income.js?') && page.indexOf('src="service-income.js?') < page.indexOf('src="app.js?'));
});

test('a virtual update at the same selected block invalidates the payment', async () => {
  const a = fixture();
  const {rpc} = transport(response(a));
  let count = 0;
  const result = await read(async (method, args) => {
    if (method === 'getPalwFenceSchedule' && ++count === 2) {
      return response({...a, virtualGeneration: '9007199254740995'});
    }
    return rpc(method, args);
  }, fields, network, yes, keccakF, webcrypto.subtle);
  assert.match(result, /publication changed/);
  assert.doesNotMatch(result, /sompi/);
});
