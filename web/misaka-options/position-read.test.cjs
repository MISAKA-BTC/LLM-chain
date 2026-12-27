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
  const { rpc, seen } = calls({sink: old}, error(stale), {sink: fresh}, good, good, {sink:fresh});
  assert.deepEqual(await read(rpc, params, yes), { parent: fresh, view: good });
  assert.deepEqual(seen.slice(0,4), [old, fresh].flatMap(parent => [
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

const { readOrder, describeOrder } = require('./position-read.js');
const order = 'a'.repeat(128), root = 'b'.repeat(128), network = 'testnet-12';
const large = '18446744073709551615';
const snapshot = (row, block = fresh) => ({ block, root, daa: '17', elapsedMs: '8', row });
function publication() {
  const fill = { block: old, maker: order, taker: fresh, tradeSequence: '12', tradeIndex: '0',
    lots: '1', priceSompi: '95', costSompi: '100', sellerNetSompi: '91', burnSompi: '9', creatorSompi: '0',
    settlement: 'settled' };
  const open = { orderId: order, model: old, buy: true, status: 'partial', settlement: 'protected-open',
    lots: '3', lotAtoms: '100000000', filledLots: '1', remainingLots: '2', unfilledLots: '2', heldAtoms: '0',
    heldSompi: '200', releasedSompi: '0', releasedAtoms: '0', feeSompi: '5', fills: [fill] };
  const cancelled = { ...open, status: 'cancelled', settlement: 'provisional', heldSompi: '0', remainingLots: '0',
    unfilledLots: '1', filledLots: '2', cancelBlock: fresh, cancelTransaction: old, releasedSompi: '100', feeSompi: '10',
    fills: [{ ...fill }, { ...fill, block: fresh, tradeIndex: '1', settlement: 'provisional' }] };
  return { kind: 'moe3-order-settlement-v1', version: 1, network, tip: fresh, order, profileId: old, genesis: fresh,
    consensusParamsId: '1'.repeat(64), consensusScheduleId: '2'.repeat(64), externalWithdrawalAuthorized: false,
    generation: large, daa: '17', previousAnchor: null, comparison: null, status: 'provisional', latest: snapshot(cancelled),
    safe: { block: old, root }, settled: snapshot(open, old) };
}
const response = doc => ({ available: true, found: true, nowDaa: 17, viewJson: JSON.stringify(doc) });
function orderCalls(doc, after = doc.tip, tip = doc.tip) {
  return calls({sink:tip}, response(doc), ...(doc.latest ? [response(doc)] : []), {sink:after});
}
function query(doc, previous = null) {
  const { rpc } = orderCalls(doc, fresh, fresh);
  return readOrder(rpc, order, network, previous, yes);
}
test('continuous cancellation keeps per-fill finality and exact amounts separate', async () => {
  const doc = publication();
  doc.latest.row.releasedAtoms = '340282366920938463463374607431768211455';
  const { rpc, seen } = orderCalls(doc);
  const result = await readOrder(rpc, order.toUpperCase(), network, null, yes);
  const request = ['getPalwFenceSchedule', {view: doc.kind, key: fresh + '/' + order}];
  assert.deepEqual(seen, [['getSink', {}], request, request, ['getSink', {}]]);
  const {summary, details} = describeOrder(result.doc);
  assert.match(summary, /cancelled · provisional/);
  assert.match(summary, /Protected  partial · protected-open/);
  assert.match(summary, /Fill #12\/0 .*settled/);
  assert.match(summary, /Fill #12\/1 .*provisional/);
  assert.match(summary, /Unfilled  1 · Still open  0/);
  assert.ok(summary.includes(doc.latest.row.releasedAtoms));
  assert.ok(details.includes(large) && details.includes(doc.latest.row.cancelTransaction));
});
test('detached anchor identifies removed fills and cancellation without treating absence as cancellation', async () => {
  const before = publication();
  before.tip = before.latest.block = old;
  const prior = structuredClone(before.latest);
  prior.row.settlement = 'historical';
  prior.row.fillsTruncated = true;
  for (const leg of prior.row.fills) delete leg.settlement;
  const missing = snapshot({status:'not-found', settlement:'not-observed'});
  const doc = {...publication(), latest:missing, settled:missing, safe:{block:fresh, root}, status:'not-observed',
    previousAnchor: {block:old, root}, comparison:{relation:'off-branch', previous:prior, rowChanged:true,
      currentStatus:'not-found', removedFillIndices:[0,1], removedClearingReceipt:null, fillComparisonComplete:false}};
  const previous = { ...(await query(publication())).anchor, block:old };
  const {rpc, seen} = orderCalls(doc);
  const result = await readOrder(rpc, order, network, previous, yes);
  assert.equal(seen[1][1].key, [fresh, order, old, root].join('/'));
  const {summary, details} = describeOrder(result.doc);
  assert.match(summary, /Reorganization · off-branch/);
  assert.match(summary, /Withdrawn fill  #12\/1/);
  assert.match(summary, /Previous cancellation withdrawn/);
  assert.match(summary, /Incomplete history/);
  assert.match(summary, /Cancellation and execution are unconfirmed/);
  assert.ok(details.includes('Previous block  ' + old));
  doc.comparison.removedFillIndices = [2];
  await assert.rejects(query(doc, previous), /Inconsistent/);
  doc.comparison = {relation:'previous-unavailable', fillComparisonComplete:false};
  const unavailable = describeOrder((await query(doc, previous)).doc);
  assert.match(unavailable.summary, /Previous snapshot unavailable/);
  assert.doesNotMatch(unavailable.summary, /Withdrawn fill/);
  await assert.rejects(query(doc, {...previous, root:old}), /Inconsistent/);
  await assert.rejects(query(doc, {...previous, contract:old}), /Inconsistent/);
});
test('auction close without a fill does not show the round price as an execution', async () => {
  const row = {orderId:order, model:old, buy:false, status:'closed', settlement:'settled', lots:'3', lotAtoms:'100',
    remainingLots:'0', unfilledLots:'3', filledLots:'0', heldSompi:'0', heldAtoms:'0', releasedAtoms:'300',
    releasedSompi:'0', feeSompi:'0', clearing:{receipt:old, priceSompi:'95', period:'39'}, priceSompi:null};
  const doc = {...publication(), latest:snapshot(row), settled:snapshot(row, old), status:'settled'};
  let report = describeOrder((await query(doc)).doc);
  assert.match(report.summary, /Auction closed without a fill/);
  assert.match(report.summary, /Auction round  40 of 40 · close at 36000000 ms/);
  assert.doesNotMatch(report.summary, /95 sompi/);
  Object.assign(row, {filledLots:'1', unfilledLots:'2', priceSompi:'95', feeScope:'owner-round', feeSompi:null});
  report = describeOrder((await query(doc)).doc);
  assert.match(report.summary, /Auction fill  95 sompi\/lot · settled/);
  assert.match(report.summary, /Exact order fee unavailable/);
  doc.settled = snapshot({...row, releasedAtoms:'301'}, old);
  await assert.rejects(query(doc), /Inconsistent/);
});
test('incomplete history, safety stop and pending publication never substitute an old settlement', async () => {
  const doc = publication();
  doc.latest.row.fillsTruncated = doc.settled.row.fillsTruncated = true;
  doc.latest.row.fills[1].settlement = 'unknown';
  const checked = await query(doc);
  const report = describeOrder(checked.doc);
  assert.match(report.summary, /Incomplete fill history/);
  assert.match(report.summary, /Fill #12\/1 .*unknown/);
  for (const wrong of ['settled', 'provisional']) {
    const invalid = structuredClone(doc);
    invalid.latest.row.fills[1].settlement = wrong;
    await assert.rejects(query(invalid), /Inconsistent/);
  }
  assert.equal(checked.anchor, null);
  const saved = (await query(publication())).anchor;
  for (const status of ['pending','safety-stop']) {
    const pending = {...doc, status, previousAnchor: {block:fresh,root}, safe:null, latest:null, settled:null};
    const result = await query(pending, saved);
    assert.deepEqual(result.anchor, saved);
    assert.doesNotMatch(describeOrder(result.doc).summary, /sompi|POSITION/);
    await assert.rejects(query({...pending,latest:doc.latest}, saved), /Inconsistent/);
  }
});
test('wrong contract, mixed branch, numeric amounts and relabelled fills are rejected', async () => {
  for (const corrupt of [
    d => d.network = 'mainnet', d => d.order = old, d => d.externalWithdrawalAuthorized = true,
    d => d.tip = old, d => d.daa = '18', d => d.safe.root = old, d => d.settled.row.orderId = old,
    d => d.latest.row.heldSompi = 0, d => d.latest.row.fills[0].priceSompi = 95,
    d => d.latest.row.fills[0].costSompi = '101', d => d.latest.row.fills[1].settlement = 'settled',
    d => d.latest.row.settlement = d.status = 'settled',
  ]) {
    const doc = publication();
    corrupt(doc);
    await assert.rejects(query(doc), /Inconsistent/);
  }
  const changed = orderCalls(publication(), old);
  await assert.rejects(readOrder(changed.rpc, order, network, null, yes), /tip changed/);
  const inactive = calls({sink:fresh});
  assert.equal(await readOrder(inactive.rpc, order, network, null, () => false), null);
  assert.equal(inactive.seen.length, 1);
});

test('a truncated latest view cannot withdraw earlier fills, and listing fills are absent', async () => {
  const doc = publication();
  const detached = 'c'.repeat(128);
  const anchor = { ...(await query(doc)).anchor, block:detached };
  doc.previousAnchor = {block:detached,root};
  doc.latest.row.fillsTruncated = true;
  const previous = structuredClone(doc.settled);
  previous.block = detached;
  previous.row.settlement = 'historical';
  delete previous.row.fills[0].settlement;
  doc.comparison = {previous, relation:'off-branch', rowChanged:true, currentStatus:'cancelled',
    fillComparisonComplete:false, removedClearingReceipt:null, removedFillIndices:[]};
  assert.match(describeOrder((await query(doc, anchor)).doc).summary, /Incomplete history comparison/);
  doc.comparison.removedFillIndices = [0];
  await assert.rejects(query(doc, anchor), /Inconsistent/);
  const missing = snapshot({status:'not-found', settlement:'not-observed', fills:[]});
  await assert.rejects(query({...publication(), latest:missing, settled:missing,
    safe:{block:fresh,root}, status:'not-observed'}), /Inconsistent/);
  const listing = publication();
  listing.latest.row.status = 'open';
  await assert.rejects(query(listing), /Inconsistent/);
});

test('listing slot and expiry stay distinct from the batch clock and previous cancellation', async () => {
  const row = {orderId:order, model:old, buy:true, status:'open', settlement:'provisional', lots:'3', lotAtoms:'100',
    remainingLots:'3', unfilledLots:'3', filledLots:'0', heldSompi:'300', heldAtoms:'0',
    releasedAtoms:'0', releasedSompi:'0', feeSompi:'0', period:String(0x4c4d060100000000n + 1n),
    expiresMs:'1200000', deadlineDaa:large};
  const doc = {...publication(), latest:snapshot(row), settled:snapshot({status:'not-found',settlement:'not-observed'},old)};
  const report = describeOrder((await query(doc)).doc);
  assert.match(report.summary, /Auction round  2 of 40 · close at 1800000 ms/);
  assert.ok(report.summary.includes('Expiry  1200000 market ms · deadline DAA ' + large));
  row.period = '1';
  await assert.rejects(query(doc), /Inconsistent/);
  doc.latest.row = {orderId:order, status:'cancelled', settlement:'provisional', cancelBlock:old, cancelTransaction:fresh,
    remainingLots:'0', unfilledLots:null, heldSompi:'0', heldAtoms:'0', feeSompi:'0', releasedSompi:null, releasedAtoms:null};
  const cancelled = describeOrder((await query(doc)).doc);
  assert.match(cancelled.summary, /unfilled quantities unavailable/);
  assert.match(cancelled.summary, /Released  unknown sompi/);
});

const { readCapacity } = require('./position-read.js');
function capacityDoc() {
  const {kind, version, network, tip, profileId, genesis, consensusParamsId, consensusScheduleId, daa} = publication();
  const dim = n => ({used:String(n), limit:'20', remaining:String(20-n)});
  return {kind:'moe3-market-capacity-v1', version, network, tip, profileId, genesis, consensusParamsId, consensusScheduleId,
    daa, claim:order, admissionGuaranteed:false, externalWithdrawalAuthorized:false, status:'observed',
    sample:{generation:large, latestRoot:root, checkpoint:{block:old,root}, marketBlocks:'1',
      suffixBlocks:dim(2), orders:dim(1), cashFlows:dim(0), deltaBytes:dim(10), changedKeys:dim(2),
      diskBytes:dim(14), peakAccountBucket:dim(1), peakModelBucket:dim(1),
      acceptedRate:{palw:'0',heartbeat:'1',base:'1',otherControl:'0',controlTotal:'2',execTx:'1',execSlice:'0',
        acceptedCarriers:'3',elapsedMs:'5000',slotSpan:'5',emptySlots:'2',acceptedMicroBps:'600000',
        execTxMicroBps:'200000',heartbeatPpm:'333333'},
      claimBudget:{budget:root,finalId:old,provisional:true,issued:'100',issuedDaa:'12',expiryDaa:'55',
        consumed:'1',reserved:'2',unreserved:'95',expired:'0',invalidated:'2'}}};
}

test('capacity shows accepted consensus rates and one Claim without promising admission', async () => {
  const doc = capacityDoc();
  const {rpc, seen} = calls({sink:fresh},response(doc),response(doc),{sink:fresh});
  const text = await readCapacity(rpc,order,network,yes);
  assert.deepEqual(seen[1],['getPalwFenceSchedule',{view:doc.kind,key:fresh+'/'+order}]);
  assert.match(text,/0\.600000 BPS over 5000 ms/);
  assert.match(text,/EXEC_TX  1 · 0\.200000 BPS/);
  assert.match(text,/100 issued · 2 reserved · 1 consumed/);
  assert.match(text,/do not guarantee/);
  assert.ok(text.includes(large));
  const changed = calls({sink:fresh},response(doc),response(doc),{sink:old});
  await assert.rejects(readCapacity(changed.rpc,order,network,yes),/tip changed/);
});

test('pending replay, unknown rate and a full suffix have different results', async () => {
  const doc = capacityDoc();
  doc.claim = doc.sample.claimBudget = doc.sample.acceptedRate = null;
  doc.sample.suffixBlocks = {used:'20',limit:'20',remaining:'0'};
  const run = () => readCapacity(calls({sink:fresh},response(doc),...(doc.sample ? [response(doc)] : []),{sink:fresh}).rpc,'',network,yes);
  const text = await run();
  assert.match(text,/Blocks  20 of 20 · 0 left/);
  assert.match(text,/rate unavailable/);
  for (const status of ['pending','safety-stop']) {
    doc.status = status;
    await assert.rejects(run(),/Inconsistent/);
    const copy = doc.sample;
    doc.sample = null;
    assert.doesNotMatch(await run(),/left|BPS/);
    doc.sample = copy;
  }
});

test('capacity rejects mixed or rounded counters and wrong permit totals', async () => {
  for (const mutate of [
    d=>d.tip=old, d=>d.claim=old, d=>d.admissionGuaranteed=true, d=>d.sample.orders.used=1,
    d=>d.sample.cashFlows.remaining='19', d=>d.sample.acceptedRate.execTxMicroBps='600000',
    d=>d.sample.acceptedRate.heartbeatPpm='333334', d=>d.sample.acceptedRate.emptySlots='3',
    d=>d.sample.claimBudget.unreserved='96', d=>d.sample.claimBudget.expiryDaa='16',
    d=>d.sample.checkpoint.block=fresh,
  ]) {
    const d=capacityDoc();
    mutate(d);
    await assert.rejects(readCapacity(calls({sink:fresh},response(d),{sink:fresh}).rpc,order,network,yes),/Inconsistent/);
  }
});

test('POSITION settlement requires consistent prefixes and zero external redemption', async () => {
  const prefix={block:fresh,root};
  const settlement={profile:old,safe:prefix,settled:prefix,settledAtoms:'77',externalAtoms:'0',status:'settled'};
  const run = s => {
    const row = {...good,root,balanceAtoms:'77',settlement:s};
    return read(calls({sink:fresh},row,row,{sink:fresh}).rpc,params,yes);
  };
  await run(settlement);
  await run({...settlement,safe:{block:old,root},settled:{block:old,root},settledAtoms:'20',status:'provisional'});
  await run({...settlement,safe:null,settled:null,settledAtoms:null,status:'safetyStop'});
  for (const change of [{settledAtoms:'78'},{externalAtoms:'1'},{safe:{block:fresh,root:old}},
    {status:'provisional'},{status:'safetyStop'},{settledAtoms:'077'}]) {
    await assert.rejects(run({...settlement,...change}),/Inconsistent POSITION/);
  }
});

test('Chrome submits the actual order and capacity forms and clears stale output offline', {
  skip:!process.env.MISAKA_TEST_CHROME,
}, () => {
  const fs = require('node:fs');
  const path = require('node:path');
  const tmp = fs.mkdtempSync(path.join(require('node:os').tmpdir(),'moe3-forms-'));
  try {
    const source = file => fs.readFileSync(path.join(__dirname,file),'utf8');
    const app=source('app.js');
    const fixture=path.join(tmp,'forms.html');
    fs.writeFileSync(fixture, `<!doctype html><html><head>
      <meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'">
      </head><body><main id="main"></main><script>
      ${source('position-read.js')}
      ${app.slice(app.indexOf('function pagePosition()'), app.indexOf('const PAGES = { position:'))}
      const $ = s => document.querySelector(s), CFG = {NETWORK_NAME:'testnet-12'}, wrpc = {url:'ws://localhost'};
      let requests = 0;
      const rpc = async (method,p) => {
        if (method === 'getServerInfo') return {networkId:CFG.NETWORK_NAME, isSynced:true};
        if (method === 'getSink') return {sink:'${fresh}'};
        if (method !== 'getPalwFenceSchedule' || p.key !== '${fresh}/${order}') throw Error(method);
        requests++;
        if (p.view === 'moe3-market-capacity-v1') return ${JSON.stringify(response(capacityDoc()))};
        if (p.view === 'moe3-order-settlement-v1') return ${JSON.stringify(response(publication()))};
        throw Error(p.view);
      };
      pagePosition();
      $('.market-capacity').open=true;
      for (const selector of ['#positionOrder','#marketCapacity']) {
        const form=$(selector);
        form.querySelector('input').value='${order}';
        form.requestSubmit();
      }
      setTimeout(()=>{
        if (requests !== 4 || !$('#positionOrderResult').textContent.includes('cancelled')
            || !$('#marketCapacityResult').textContent.includes('0.200000 BPS')) return;
        $('#marketCapacity input').dispatchEvent(new Event('input',{bubbles:true}));
        if (!$('#marketCapacityResult').textContent && $('#positionOrderResult details'))
          document.body.dataset.test='independent-order-and-capacity';
      }, 100);
      </script></body></html>`);
    const dom=require('node:child_process').execFileSync(process.env.MISAKA_TEST_CHROME,[
      '--headless','--disable-background-networking','--disable-default-apps','--disable-extensions',
      '--disable-sync','--disable-component-update','--no-first-run','--no-default-browser-check',
      '--host-resolver-rules=MAP * ~NOTFOUND','--user-data-dir='+path.join(tmp,'profile'),
      '--virtual-time-budget=1500','--dump-dom',require('node:url').pathToFileURL(fixture).href,
    ], {encoding:'utf8',timeout:20000,stdio:['ignore','pipe','pipe']});
    assert.ok(dom.includes('<body data-test="independent-order-and-capacity">'),dom.split('<script>')[0].slice(-1800));
  } finally {
    fs.rmSync(tmp,{recursive:true,force:true,maxRetries:3});
  }
});

function previousView(doc, relation, before) {
  const prior = structuredClone(before);
  prior.row.settlement = 'historical';
  for (const leg of prior.row.fills || []) delete leg.settlement;
  doc.previousAnchor = { block: prior.block, root: prior.root };
  doc.comparison = { previous: prior, relation, currentStatus: doc.latest.row.status,
    removedClearingReceipt: null, fillComparisonComplete: true, rowChanged: false, removedFillIndices: [] };
  return doc;
}

test('the same block cannot change quantities, clock or economics, even with a fresh label', async () => {
  const past = publication();
  const { anchor } = await query(past);
  const d = previousView(publication(), 'same', past.latest);
  d.settled = structuredClone(d.latest);
  d.safe = {block: fresh, root};
  d.settled.row.settlement = d.latest.row.settlement = d.status = 'settled';
  d.settled.row.fills[1].settlement = d.latest.row.fills[1].settlement = 'settled';
  d.settled.row = Object.fromEntries(Object.entries(d.settled.row).reverse());
  assert.equal((await query(d, anchor)).doc.status, 'settled');
  for (const corrupt of [
    x => x.comparison.rowChanged = true,
    x => x.settled.elapsedMs = '7',
    x => x.comparison.previous.row.feeSompi = '20',
    x => x.comparison = {relation:'previous-unavailable',fillComparisonComplete:false},
    x => { for (const v of [x.comparison.previous,x.latest,x.settled]) v.row.feeSompi = '1'; },
  ]) {
    const bad = structuredClone(d);
    corrupt(bad);
    await assert.rejects(query(bad, anchor), /Inconsistent/);
  }
});

test('a changed price or fee on another branch cannot inherit the old execution', async () => {
  const past = publication();
  const { anchor } = await query(past);
  const next = previousView(publication(), 'off-branch', past.latest);
  next.tip = next.latest.block = 'c'.repeat(128);
  next.latest.row.fills[1].priceSompi = '94';
  next.latest.row.feeSompi = '11';
  next.comparison.removedFillIndices = [1];
  next.comparison.rowChanged = true;
  const observe = () => readOrder(orderCalls(next).rpc, order, network, anchor, yes);
  const report = describeOrder((await observe()).doc);
  assert.match(report.summary, /Withdrawn fill  #12\/1/);
  assert.match(report.summary, /Order fees changed  10 → 11/);
  assert.match(report.summary, /Order visible on the selected branch/);
  next.comparison.previous.row.feeSompi = '12';
  await assert.rejects(observe(), /Inconsistent/);
});

test('protected positions are never detached and invalid totals are not displayed', async () => {
  const doc = publication();
  const previous = { ...(await query(doc)).anchor, block:old };
  const conflict = previousView(publication(), 'rolled-back', doc.settled);
  conflict.comparison.rowChanged = true;
  await assert.rejects(query(conflict, previous), /Inconsistent/);
  for (const corrupt of [
    x => x.latest.row.fills[1].tradeIndex = '0',
    x => x.latest.row.fills[1].sellerNetSompi = '90',
    x => x.latest.row.unfilledLots = '2',
    x => x.latest.row.model = fresh,
    x => x.settled.daa = '18',
    x => x.generation = '18446744073709551616',
    x => x.latest.row.fills[1].lots = '0',
    x => x.latest.row.fills[1].maker = x.latest.row.fills[1].taker,
  ]) {
    const bad = publication();
    corrupt(bad);
    await assert.rejects(query(bad), /Inconsistent/);
  }
});

const { orderHistory } = require('./position-read.js');
const orderNode = 'wss://node.example/market?token=not-for-storage';
function browser() {
  const data = new Map();
  const localStorage = {
    get length() { return data.size; },
    key(i) { return Array.from(data.keys())[i] ?? null; },
    getItem(key) { return data.get(key) ?? null; },
    setItem(key, value) { data.set(key, value); },
    removeItem(key) { data.delete(key); },
  };
  const env = { localStorage, crypto:require('node:crypto').webcrypto, navigator:{locks:{request:async (_, fn) => fn()}} };
  let time = 100000;
  return { env, data, restart:() => orderHistory(env, () => time), advance:ms => { time += ms; },
    point:() => [...data.keys()].find(k => k.startsWith('mo:order-comparison:') && !k.endsWith(':epoch')) };
}

function savedRead(store, doc, active = yes) {
  const {rpc, seen} = orderCalls(doc);
  return { seen, pending:store.compare(rpc, order, network, orderNode, active) };
}

test('order comparisons are opt-in and reload only opaque references, never amounts or credentials', async () => {
  const b = browser();
  const store = b.restart();
  const prior = publication();
  await query(prior);
  assert.equal(b.data.size,0);
  const first = savedRead(store, prior);
  await first.pending;
  assert.equal(first.seen[1][1].key, fresh + '/' + order);
  const raw = JSON.stringify([...b.data]);
  for (const value of ['not-for-storage', 'node.example', 'heldSompi', 'feeSompi', 'cancelled', 'lots', 'signature', order]) {
    assert.ok(!raw.includes(value));
  }
  const next = savedRead(b.restart(), previousView(publication(), 'same', prior.latest));
  assert.match((await next.pending).note, /Compared/);
  assert.equal(next.seen[1][1].key,[fresh,order,fresh,root].join('/'));
});

test('saved anchors never cross order, endpoint, network or contract boundaries', async () => {
  const b = browser();
  const prior = publication();
  await savedRead(b.restart(),prior).pending;
  for (const [target,chain,endpoint] of [
    [old,network,orderNode], [order,'mainnet',orderNode], [order,network,'wss://node.example/other'],
  ]) {
    const {rpc,seen} = calls({sink:fresh},Error('stop after key'));
    await assert.rejects(b.restart().compare(rpc,target,chain,endpoint,yes),/stop after key/);
    assert.equal(seen[1][1].key,[fresh,target].join('/'));
  }
  const priorRecord = b.data.get(b.point());
  const diff = previousView(publication(),'same',prior.latest);
  diff.consensusScheduleId = 'e'.repeat(64);
  await assert.rejects(savedRead(b.restart(),diff).pending,/Inconsistent/);
  assert.equal(b.data.get(b.point()),priorRecord);
  await b.restart().forget(order,network,'wss://node.example/other');
  assert.equal(b.data.get(b.point()),priorRecord);
  await b.restart().forget(order,network,orderNode);
  assert.equal(b.point(),undefined);
});

test('after restart compare the previous native row before advancing through a reorg', async () => {
  const b = browser();
  const prior = publication();
  await savedRead(b.restart(),prior).pending;
  const before = b.data.get(b.point());
  const next = previousView(publication(),'off-branch',prior.latest);
  next.tip = next.latest.block = 'c'.repeat(128);
  next.latest.row.fills[1].priceSompi = '94';
  next.comparison.removedFillIndices = [1];
  next.comparison.rowChanged = true;
  const forged = structuredClone(next);
  forged.comparison.previous.row.feeSompi = '12';
  await assert.rejects(savedRead(b.restart(),forged).pending,/different details/);
  assert.equal(b.data.get(b.point()),before);
  const result = await savedRead(b.restart(),next).pending;
  assert.match(describeOrder(result.doc).summary,/Withdrawn fill/);
  assert.equal(JSON.parse(b.data.get(b.point())).block,next.tip);
});

test('pending, pruned, incomplete and safety-stop reads keep the saved point', async () => {
  const b = browser();
  const prior = publication();
  await savedRead(b.restart(),prior).pending;
  const before = b.data.get(b.point());
  const point = {block:fresh,root};
  const newer = publication();
  newer.tip = newer.latest.block = 'c'.repeat(128);
  const truncated = previousView(structuredClone(newer),'off-branch',prior.latest);
  truncated.latest.row.fillsTruncated = true;
  truncated.comparison.fillComparisonComplete = false;
  truncated.comparison.rowChanged = true;
  for (const doc of [
    ...['pending','safety-stop'].map(status => ({...newer, status, previousAnchor:point, safe:null, latest:null, settled:null})),
    {...newer, previousAnchor:point, comparison:{relation:'previous-unavailable',fillComparisonComplete:false}},
    truncated,
  ]) {
    const result = await savedRead(b.restart(),doc).pending;
    assert.equal(result.anchor.block,fresh);
    assert.match(result.note,/unchanged/);
    assert.equal(b.data.get(b.point()),before);
  }
});

test('expired or damaged points fail before sending coordinates and can be cleared', async () => {
  const b = browser();
  b.data.set('mo:wallet:auto','untouched');
  await savedRead(b.restart(),publication()).pending;
  const key = b.point(), raw = b.data.get(key);
  for (const invalid of ['{',raw.replace(fresh, old), JSON.stringify({...JSON.parse(raw),extra:'unused'})]) {
    b.data.set(key,invalid);
    const read = savedRead(b.restart(),publication());
    await assert.rejects(read.pending,/damaged/);
    assert.equal(read.seen.length,0);
  }
  b.data.set(key,raw);
  b.advance(30 * 86400000);
  const read = savedRead(b.restart(),publication());
  await assert.rejects(read.pending,/expired/);
  assert.equal(read.seen.length,0);
  await b.restart().clear();
  assert.deepEqual([...b.data],[['mo:wallet:auto','untouched']]);
  delete b.env.navigator.locks;
  await assert.rejects(savedRead(b.restart(),publication()).pending,/secure browser storage/);
});

test('edits, concurrent saves and clearing in another tab fence delayed first reads', async () => {
  for (const action of ['edit','save','clear']) {
    const b = browser();
    let active = true, release, started;
    const ready = new Promise(resolve => { started = resolve; });
    const wait = new Promise(resolve => { release = resolve; });
    const rpc = async method => {
      if (method === 'getSink') return {sink:fresh};
      started();
      await wait;
      return response(publication());
    };
    const pending = b.restart().compare(rpc,order,network,orderNode,() => active);
    await ready;
    if (action === 'edit') active = false;
    if (action === 'save') await savedRead(b.restart(),publication()).pending;
    if (action === 'clear') await b.restart().clear();
    const settled = [...b.data];
    release();
    if (action === 'edit') assert.equal(await pending,null);
    else await assert.rejects(pending,/another tab/);
    assert.deepEqual([...b.data],settled);
  }
});


test('republication at the same tip cannot overwrite a saved comparison', async () => {
  const b = browser();
  const doc = publication();
  await savedRead(b.restart(), doc).pending;
  const before = b.data.get(b.point());
  const next = previousView(publication(), 'same', doc.latest);
  for (const mutate of [
    d => d.generation = '8',
    d => d.settled.root = d.safe.root = fresh,
    d => d.comparison.previous.row.feeSompi = '7',
    d => d.latest.row.fills[0].block = fresh,
  ]) {
    const changed = structuredClone(next);
    mutate(changed);
    const {rpc,seen} = calls({sink:fresh},response(next),response(changed));
    await assert.rejects(b.restart().compare(rpc,order,network,orderNode,yes), /publication changed/);
    assert.equal(seen.length,3);
    assert.equal(b.data.get(b.point()),before);
  }
});

test('same socket URL after disconnect cannot revive a pending display', () => {
  const form = new EventTarget(), output = {isConnected:true,textContent:'old balance'};
  const begin = track(form,output), previous = begin();
  form.dispatchEvent(new Event('disconnected'));
  assert.equal(previous(),false);
  assert.doesNotMatch(output.textContent,/old balance/);
  const current = begin();
  assert.equal(current(),true);
  assert.equal(previous(),false);
});

test('same tip republication changes capacity and account review', async () => {
  const first = capacityDoc(), second = capacityDoc();
  second.sample.generation = '1';
  await assert.rejects(readCapacity(calls({sink:fresh},response(first),response(second)).rpc,order,network,yes),/publication changed/);
  await assert.rejects(read(calls({sink:fresh},good,{...good,root}).rpc,params,yes),/publication changed/);
});

test('signed round preserves null, false and a budget child with a distinct producer index', async () => {
  const market = capacityDoc(), m = market.sample;
  m.claimBudget.budget = root.slice(0,-4)+'ffff';
  Object.assign(m,{reserveBytesPerOrder:'3',reserveKeysPerOrder:'1',nextTemplateGlobalOrderCeiling:'2'});
  const doc = {kind:'moe3-market-round-supply-v1',version:1,claim:order,tip:fresh,signedRound:large,
    status:'observed',readOnly:true,admissionGuaranteed:false,signingAuthorized:false,externalWithdrawalAuthorized:false,
    sample:{market,candidateDaa:'18',reservationStatus:'reserved',globalOrderCapacityExhausted:false,
      globalOrderShortfalls:[],producer:{status:'lane-unobserved',claimPermit:null}}};
  const run = async (d=doc) => {
    const {rpc,seen}=calls({sink:fresh},response(d),response(d),{sink:fresh});
    const text=await readCapacity(rpc,order,network,yes,large);
    assert.equal(seen[1][1].key,[fresh,order,'round',large].join('/'));
    return text;
  };
  assert.match(await run(),/Claim permit  Unknown/);
  delete doc.sample.producer.claimPermit;
  await assert.rejects(run(),/Inconsistent/);
  doc.sample.producer={status:'other-purpose',claimPermit:false};
  assert.match(await run(),/No matching permit/);
  const lane=doc.sample.producer={status:'candidate-permit',claimPermit:true,childIndex:99,permitIndex:7,
    permitId:root.slice(0,-4)+'0063',scheduleId:fresh,templateAnchor:order,reservation:old,
    clockSlot:'1',scheduleGeneration:'2',scheduleRound:'3'};
  assert.match(await run(),/Candidate only/);
  lane.childIndex=7;
  await assert.rejects(run(),/Inconsistent/);
  await assert.rejects(run(market),/Inconsistent/);
  for (const round of ['01','-1','18446744073709551616'])
    await assert.rejects(readCapacity(calls().rpc,order,network,yes,round),/Inconsistent/);
});
