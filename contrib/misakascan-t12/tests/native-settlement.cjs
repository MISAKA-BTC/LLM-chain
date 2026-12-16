// No browser/network dependency: exercise the retired capability route and absent-head rendering.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const source = fs.readFileSync(path.join(__dirname, '../app.js'), 'utf8');
function extract(name) {
  const marker = `function ${name}(`;
  let start = source.indexOf(marker);
  assert.ok(start >= 0, name);
  if (source.slice(start - 6, start) === 'async ') start -= 6;
  const end = source.indexOf('\n}', start);
  assert.ok(end > start, name);
  return source.slice(start, end + 2);
}
const surface = { innerHTML: '' };
const context = vm.createContext({
  finalFeed: [], finalBusy: null, FINAL_FEED_LIMIT: 150, FINAL_WALK_MAX: 60,
  routeGen: 1, pollTimer: null, bridgeAnchor: { hash: null, blue: null }, bridgeNativeSettlement: null,
  viewFor: () => surface, clearInterval: () => {}, armPoll: () => {}, onBlockAdded: () => {},
  esc: value => String(value ?? '').replace(/</g, '&lt;'),
  linkBlock: hash => `<a>${hash}</a>`, num: String,
  status: { dnsRetiredAt: 5, nativeSettlement: { latest: 'executed-result', safe: null, finalized: null,
    depth: 0, uniqueWork: '0', stop: 'insufficientWork' } },
  rpc: async () => context.status,
});
vm.runInContext(['readDnsView', 'dnsBlockLookup', 'readBlockReserve', 'dnsStatusView',
  'dnsHash', 'walkChainBack', 'refreshFinality',
  'renderBlock', 'renderTxTable', 'readNativeSettlement', 'readinessWaitText', 'nativeReadinessView', 'nativeSettlementView', 'renderOverlay', 'renderFinality',
  'refreshBridgeAnchorBlue', 'bridgeFreshNote', 'showNativeSettlement', 'refreshNativeSettlement', 'armNativeSettlementRefresh'].map(extract).join('\n'), context);
(async () => {
  await context.renderOverlay();
  assert.match(surface.innerHTML, /PALW settlement/);
  assert.match(surface.innerHTML, /executed-result/);
  assert.equal((surface.innerHTML.match(/unavailable/g) || []).length, 2);
  assert.doesNotMatch(surface.innerHTML, /fund validators|quorum|staking &amp;/);
  await context.renderFinality();
  assert.doesNotMatch(surface.innerHTML, /DNS-final blocks|irreversible under DNS/);
  await context.refreshBridgeAnchorBlue(null);
  assert.match(context.bridgeFreshNote(null, null), /safe head unavailable/);
  context.status = { dnsRetiredAt: 5 };
  await context.renderOverlay();
  assert.match(surface.innerHTML, /snapshot unavailable/);
  assert.doesNotMatch(surface.innerHTML, /<a>executed-result/);
  // A late capability response cannot overwrite a page the user navigated to.
  let resolve;
  context.rpc = () => new Promise(r => { resolve = r; });
  surface.innerHTML = 'new route';
  const pending = context.renderOverlay();
  context.routeGen++;
  resolve(context.status);
  await pending;
  assert.equal(surface.innerHTML, 'new route');
  context.rpc = async () => { throw new Error('unavailable'); };
  assert.equal(await context.readNativeSettlement(), null);
  await context.refreshNativeSettlement(context.routeGen);
  assert.match(surface.innerHTML, /status unavailable/);
  assert.doesNotMatch(surface.innerHTML, /executed-result/);
  // A below-finalized conflict is shown as an alarm that names the resync, never as an ordinary stop reason.
  context.rpc = async () => context.status;
  context.status = { dnsRetiredAt: 5, nativeSettlement: { latest: 'executed-result', safe: null, finalized: null,
    depth: 0, uniqueWork: '0', stop: 'finalizedConflict' } };
  surface.innerHTML = '';
  await context.renderOverlay();
  assert.match(surface.innerHTML, /Safety alarm/);
  assert.match(surface.innerHTML, /resynced/);
  assert.equal((surface.innerHTML.match(/unavailable/g) || []).length, 2, 'safe and finalized stay unavailable');
  // An ordinary stop reason raises no alarm.
  context.status = { dnsRetiredAt: 5, nativeSettlement: { latest: 'executed-result', safe: null, finalized: null,
    depth: 0, uniqueWork: '0', stop: 'frontierNotCovered' } };
  surface.innerHTML = '';
  await context.renderOverlay();
  assert.doesNotMatch(surface.innerHTML, /Safety alarm/);
  assert.match(surface.innerHTML, /frontierNotCovered/);
  // RFC-0012 D1 (C8): the explanation is rendered, in the node's own numbers, and a withdrawn finalized label is an alarm.
  const readiness = (patch = {}) => ({
    version: 1, safeLagDaa: 1400, safeLagBlue: 1100, stoppedEarly: null, tip: null,
    maturity: { rule: 'v1', claimRetirementDaa: 3000, quantumMaturityDaa: 120 },
    blocking: { block: 'blocked-effect', daa: 1001, blue: 900, inSafePrefix: false, openClaimsTotal: 1, openSessionsTotal: 0,
      earliestReadyInDaa: 4099, waits: [
        { kind: 'openClaim', claim: 'c1'.repeat(32), stage: 'final', acceptedBlue: 880, retentionDaa: 6401, nextDeadlineDaa: null, waitDaa: 4000 },
        { kind: 'insufficientDepth', have: 1, need: 3 },
        { kind: 'waitingMaturity', facts: 2, work: '40', earliestMaturedDaa: 6401, waitDaa: 4000, readyDaa: 6500 } ] },
    finalized: { finalized: null, pruningPoint: 'pp', pruningBlue: 0, wait: { kind: 'pruningPointNotExecuted' }, withdrawnFrom: null },
    skipped: { voided: 0, baseClass: 0, openDa: 0, unpriced: 0, bondNotHeld: 1 },
    ...patch });
  context.status = { dnsRetiredAt: 5, nativeSettlement: { latest: 'executed-result', safe: null, finalized: null,
    depth: 0, uniqueWork: '0', stop: 'openLifecycle' }, nativeReadiness: readiness() };
  surface.innerHTML = '';
  await context.renderOverlay();
  assert.match(surface.innerHTML, /Safe cannot pass/);
  assert.match(surface.innerHTML, /its trace retention lapses in 4000 DAA/);
  assert.match(surface.innerHTML, /1 of 3 settled anchors/);
  assert.match(surface.innerHTML, /waiting on maturity: 2 fact\(s\), work 40; the first matures in 4000 DAA, enough by DAA 6500/);
  assert.match(surface.innerHTML, /no sooner than 4099 DAA from now/);
  assert.match(surface.innerHTML, /Finalized waits on the pruning point: pruningPointNotExecuted/);
  assert.match(surface.innerHTML, /1 with no bond in state/);
  assert.doesNotMatch(surface.innerHTML, /Safety alarm|Finalized label withdrawn/);
  // No promise where an event is awaited.
  context.status.nativeReadiness = readiness({ blocking: { ...readiness().blocking, earliestReadyInDaa: null } });
  surface.innerHTML = '';
  await context.renderOverlay();
  assert.doesNotMatch(surface.innerHTML, /no sooner than/);
  // Weighing that never happened says why.
  context.status.nativeReadiness = readiness({ stoppedEarly: { kind: 'missingHistory', gap: 'deltaNotRetained', block: 'gap-block' }, blocking: null });
  surface.innerHTML = '';
  await context.renderOverlay();
  assert.match(surface.innerHTML, /Safe is withheld/);
  assert.match(surface.innerHTML, /missing history \(deltaNotRetained\) at <a>gap-block/);
  // A published finalized label that was withdrawn while the head stayed canonical is an alarm, named.
  context.status.nativeReadiness = readiness({ finalized: { finalized: null, pruningPoint: 'pp', pruningBlue: 0, wait: { kind: 'noSafePrefix' }, withdrawnFrom: 'withdrawn-head' } });
  surface.innerHTML = '';
  await context.renderOverlay();
  assert.match(surface.innerHTML, /Finalized label withdrawn/);
  assert.match(surface.innerHTML, /<a>withdrawn-head/);
  // An older node (no field) renders exactly what it did.
  context.status = { dnsRetiredAt: 5, nativeSettlement: { latest: 'executed-result', safe: null, finalized: null, depth: 0, uniqueWork: '0', stop: 'insufficientWork' } };
  surface.innerHTML = '';
  await context.renderOverlay();
  assert.doesNotMatch(surface.innerHTML, /Safe cannot pass|Maturity rule/);
  // Current protocol can retire voting without selecting the native settlement profile.
  const hash = 'ab'.repeat(64);
  const replies = {
    getPalwSettlement: { available: true },
    getValidatorStatus: { enabled: false, mode: 'retired' },
    getDnsConfirmation: { available: false, blockFound: true, blockDaaScore: 30559 },
    getPalwAcceptanceReads: { available: true, reserveBalances: [{ blockHash: hash, known: true, balanceSompi: 0 }] },
  };
  const requests = {};
  context.rpc = async (method, args) => {
    requests[method] = args;
    if (!replies[method]) throw new Error('read failed');
    return replies[method];
  };
  for (const render of [context.renderOverlay, context.renderFinality]) {
    await render();
    assert.match(surface.innerHTML, /DNS voting retired/);
    assert.match(surface.innerHTML, /DNS unavailable/);
    assert.doesNotMatch(surface.innerHTML, /native settlement|PALW settlement|pending|Bootstrap|irreversible|DNS-final blocks/i);
  }
  Object.assign(context, {
    attLog: [], llmJobs: new Map(), llmFpByBlock: new Map(), refreshLlmJobs: async () => {},
    short: String, copyable: String, dt: String, ago: String, powLaneCell: String,
    isPalwLane: () => false, blockProductionSection: () => '', fillBlockVerification: () => {},
    showErrFor: (_, message) => { surface.innerHTML = message; },
  });
  await context.renderBlock(hash);
  assert.match(surface.innerHTML, /Block read failed/);
  replies.getBlock = { block: { header: { hash, daaScore: 30559 }, transactions: [] } };
  await context.renderBlock(hash);
  assert.match(surface.innerHTML, /Block found · DAA 30559/);
  assert.match(surface.innerHTML, /DNS voting retired/);
  assert.match(surface.innerHTML, /DNS unavailable/);
  assert.match(surface.innerHTML, /DNS security reserve<.*>0 sompi</);
  assert.doesNotMatch(surface.innerHTML, /pending|native settlement|DNS-final/);
  const blockView = await context.readDnsView(hash);
  assert.equal(requests.getDnsConfirmation.blockHash, hash);
  assert.equal(context.dnsBlockLookup(blockView.dns), 'Block found · DAA 30559');
  assert.match(context.dnsBlockLookup({ blockFound: false }), /not found/);
  assert.match(context.dnsBlockLookup({ available: false }), /lookup unavailable/);
  assert.match(context.dnsBlockLookup(null), /read failed/);
  assert.equal(await context.readBlockReserve(hash), '0 sompi');
  assert.equal(requests.getPalwAcceptanceReads.reserveBlocks.join(), hash);
  assert.equal(requests.getPalwAcceptanceReads.outpoints.length, 0);
  const reserve = replies.getPalwAcceptanceReads;
  const row = reserve.reserveBalances[0];
  row.known = false;
  assert.equal(await context.readBlockReserve(hash), 'Reserve unknown');
  row.known = true;
  row.balanceSompi = '9007199254740993';
  assert.equal(await context.readBlockReserve(hash), '9007199254740993 sompi');
  row.balanceSompi = Number.MAX_SAFE_INTEGER + 1;
  assert.equal(await context.readBlockReserve(hash), 'Exact reserve unavailable');
  row.blockHash = 'cd'.repeat(64);
  assert.equal(await context.readBlockReserve(hash), 'Reserve unknown');
  reserve.available = false;
  assert.equal(await context.readBlockReserve(hash), 'Reserve unavailable');
  delete replies.getPalwAcceptanceReads;
  assert.equal(await context.readBlockReserve(hash), 'Reserve read failed');

  replies.getValidatorStatus = { enabled: false };
  await context.renderFinality();
  assert.match(surface.innerHTML, /DNS unavailable/);
  assert.doesNotMatch(surface.innerHTML, /retired|pending|read failed/);
  delete replies.getDnsConfirmation;
  delete replies.getValidatorStatus;
  await context.renderOverlay();
  assert.match(surface.innerHTML, /DNS read failed/);
  assert.match(surface.innerHTML, /Validator status read failed/);
  assert.doesNotMatch(surface.innerHTML, /retired|pending/);
  // A stale DNS read cannot establish that the validator role is still in force.
  const dns = replies.getDnsConfirmation = {
    available: true, dnsConfirmed: true, lastDnsConfirmedAnchor: 'cd'.repeat(64), lastDnsConfirmedAnchorDaaScore: 30559,
  };
  replies.getBlock.block.verboseData = { isChainBlock: true };
  context.bridgeNativeSettlement = null;
  context.bridgeAnchor = { hash: dns.lastDnsConfirmedAnchor, blue: 100 };
  assert.match(context.bridgeFreshNote(dns, { blueScore: 100 }, null), /unavailable/);
  for (const render of [context.renderOverlay, context.renderFinality, () => context.renderBlock(hash)]) {
    await render();
    assert.match(surface.innerHTML, /Validator status read failed/);
    assert.doesNotMatch(surface.innerHTML, /treat a payment as final|bridge open|irreversible|DNS-final/);
  }
  replies.getValidatorStatus = { enabled: false, mode: 'legacy' };
  assert.equal((await context.readDnsView()).label, '', 'available legacy DNS remains usable');
  // No per-block response, equal DAA and a different hash, even on a chain block.
  await context.renderBlock(hash);
  assert.match(surface.innerHTML, /Block finality unavailable/);
  assert.doesNotMatch(surface.innerHTML, /DNS-final|stake-confirmed anchor/);
  dns.lastDnsConfirmedAnchor = hash.toUpperCase();
  await context.renderBlock(hash);
  assert.match(surface.innerHTML, /stake-confirmed anchor/);
  dns.dnsConfirmed = false;
  await context.renderBlock(hash);
  assert.doesNotMatch(surface.innerHTML, /DNS-final|stake-confirmed anchor/);
  dns.dnsConfirmed = true;
  dns.blockIsDnsFinal = false;
  await context.renderBlock(hash);
  assert.doesNotMatch(surface.innerHTML, /DNS-final|stake-confirmed anchor/);
  dns.lastDnsConfirmedAnchor = 'cd'.repeat(64);
  dns.blockIsDnsFinal = true;
  await context.renderBlock(hash);
  assert.match(surface.innerHTML, /DNS-final/);
  dns.dnsConfirmed = false;
  await context.renderBlock(hash);
  assert.doesNotMatch(surface.innerHTML, /DNS-final|stake-confirmed anchor/);
  dns.dnsConfirmed = true;
  dns.blockFound = false;
  await context.renderBlock(hash);
  assert.match(surface.innerHTML, /Block not found in DNS lookup/);
  assert.doesNotMatch(surface.innerHTML, /DNS-final|stake-confirmed anchor/);

  const nodes = { finalCards: {}, finalBody: {} };
  Object.assign(context, {
    document: { getElementById: id => nodes[id] }, DNS_HEALTH: {}, ROLLOUT_STAGES: {},
    maybeRefreshOverlay: async () => {}, recentLow: null,
  });
  const [a, b, c, d] = ['11', '22', '33', '44'].map(byte => byte.repeat(64));
  const block = (id, parent) => ({ block: {
    header: { hash: id, daaScore: 30559, parentsByLevel: [parent ? [parent] : []] },
    verboseData: { isChainBlock: true, selectedParentHash: parent },
  } });
  const blocks = new Map([[a, block(a)], [b, block(b, a)], [c, block(c)], [d, block(d, c)]]);
  let head = a;
  const respond = async (method, args) => {
    if (method === 'getBlock') return blocks.get(args.hash);
    if (method === 'getDnsConfirmation') return { available: true, dnsConfirmed: !!head, lastDnsConfirmedAnchor: head };
    if (method === 'getBlockDagInfo') return { virtualDaaScore: 30559 };
    return replies[method];
  };
  context.rpc = respond;
  const checkFeed = (...expected) => assert.deepEqual(Array.from(context.finalFeed, x => x.hash), expected);
  await context.renderFinality();
  assert.doesNotMatch(surface.innerHTML, /Verified per-block|irreversible/);
  checkFeed(a);
  head = b;
  await context.refreshFinality();
  checkFeed(b, a);
  head = c;
  await context.refreshFinality();
  checkFeed(c);
  assert(!nodes.finalBody.innerHTML.includes(a));
  head = null;
  await context.refreshFinality();
  checkFeed();
  assert.doesNotMatch(nodes.finalBody.innerHTML, /treat a payment as final|DNS-final/);

  blocks.set(c, block(c, d));
  head = d;
  await context.refreshFinality();
  checkFeed();
  blocks.set(c, block(c));

  // A mismatched parent response cannot join a previous branch, even at equal DAA.
  head = a;
  await context.refreshFinality();
  blocks.set(c, block(a));
  head = d;
  await context.refreshFinality();
  checkFeed(d);
  blocks.set(c, block(c));
  blocks.set(b, block(b, d));
  blocks.get(b).block.header.parentsByLevel = [[a]];
  head = b;
  await context.refreshFinality();
  checkFeed(b);
  blocks.set(b, block(b, a));

  // A second observation invalidates a walk whose anchor changed under it.
  head = c;
  context.rpc = async (method, args) => {
    if (method === 'getBlock') head = a;
    return respond(method, args);
  };
  await context.refreshFinality();
  checkFeed();
  assert.doesNotMatch(nodes.finalBody.innerHTML, /DNS-final/);

  // A newer route can finish while a previous generation is still awaiting a header.
  let releaseHeader, startedHeader;
  const waiting = new Promise(done => { startedHeader = done; });
  context.rpc = async (method, args) => {
    if (method !== 'getBlock') return respond(method, args);
    return new Promise(done => { releaseHeader = done; startedHeader(); });
  };
  const stale = context.refreshFinality();
  await Promise.race([waiting, stale.then(() => assert.fail('expected a pending block read'))]);
  context.routeGen++;
  context.rpc = respond;
  head = d;
  await context.renderFinality();
  checkFeed(d, c);
  const currentBody = nodes.finalBody.innerHTML;
  releaseHeader(block(a));
  await stale;
  checkFeed(d, c);
  assert.equal(nodes.finalBody.innerHTML, currentBody);
  // A licensed Panel can report 1/1 while only one of two auditors has responded.
  const id = '1'.repeat(128), tipBlock = '2'.repeat(128), classId = '3'.repeat(128), bond = classId + ':5';
  const claim = { claimId:id, classId, executorBond:bond, phase:'receipt_licensed', securityCertification:'pending',
    boundDaa:10, seats:[classId + ':7'], phaseDeadlineDaa:null, execLane:null, escrowedRewardSompi:987 };
  const detail = { kind:'palwClaimDetail', tipBlock, nowDaa:25, claim, awaitsCapacityAudit:true };
  const life = { kind:'palwClaimLifecycle', route:'chain', tipBlock, nowDaa:25, claimId:id, classId, bond,
    phase:claim.phase, securityCertified:false, certificationCode:'pending', capacityAudit:{ status:'applicable',
      validReceipts:1, requiredReceipts:2, satisfied:false, awaiting:true, auditedAtDaa:null } };
  const panel = { claimId:id, classId, selectedPanelSeats:1, validReceiptSeats:1, licensedState:'receiptLicensed' };
  const panelReply = { available:true, tipDaa:24, assignments:[panel] };
  const wrap = v => ({ available:true, found:true, nowDaa:v.nowDaa, viewJson:JSON.stringify(v) });
  Object.assign(context, {
    recent:[], short:String, scanKnownBonds:() => [], scanClaimClassName:String,
    WS_PATH:'/kaspa', scanClaimsOf:async () => [{ claimId:id, classId, executorBond:bond, vestingStage:'maturing' }],
    pathRpc:async (path, op, args) => {
      assert.equal(path, '/kaspa');
      return context.optionalView(op, args);
    },
    showErrFor:(_, msg) => { surface.innerHTML = msg; }, viewFor:() => surface,
    palwRead:async (op, args) => {
      assert.equal(op, 'getPalwPanelAssignments');
      return panelReply;
    },
    optionalView:async (op, args) => {
      if (op === 'getPalwClaimDetail') { assert.equal(args.claimHex, id); return wrap(detail); }
      if (op === 'getPalwFenceSchedule') {
        assert.equal(args.view, 'claim-lifecycle'); assert.equal(args.key, id); return wrap(life);
      }
      throw new Error('unexpected optional method');
    },
  });
  vm.runInContext(['scanClaimView', 'scanAuditStep', 'renderClaim'].map(extract).join('\n'), context);
  await context.renderClaim(id);
  assert.match(surface.innerHTML, /1 \/ 1 reported at DAA 24.*branch unverified/);
  assert.match(surface.innerHTML, /1 \/ 2 · below quorum/);
  assert.match(surface.innerHTML, /maturing · separate bond list, branch unverified/);
  const optional = context.optionalView;
  context.optionalView = async () => { throw new Error('older node closed optional connection'); };
  await context.renderClaim(id);
  assert.match(surface.innerHTML, /Claim status unknown/);
  assert.match(surface.innerHTML, /1 \/ 1 reported at DAA 24/);
  context.optionalView = optional;
  await context.renderClaim(id);
  assert.match(surface.innerHTML, /awaiting capacity audit · phase deadline not set/);
  assert.match(surface.innerHTML, /execution lane unavailable or no longer retained/);
  assert.doesNotMatch(surface.innerHTML, /Final floor|no tickets minted/);
  assert.doesNotMatch(surface.innerHTML, /class="done"><b>(Panel receipts|Capacity auditor receipts|SecurityCertified)|987 sompi/);
  Object.assign(life.capacityAudit, { validReceipts:2, satisfied:true, awaiting:false, auditedAtDaa:21 });
  await context.renderClaim(id);
  assert.match(surface.innerHTML, /awaiting capacity audit/);
  assert.doesNotMatch(surface.innerHTML, /quorum at DAA/);
  detail.awaitsCapacityAudit = false;
  claim.phase = life.phase = panel.licensedState = 'final';
  claim.securityCertification = life.certificationCode = 'not-certified';
  life.certification = { heldRewardSompi:456 };
  await context.renderClaim(id);
  assert.match(surface.innerHTML, /2 \/ 2 · quorum at DAA 21/);
  assert.match(surface.innerHTML, /not-certified/);
  assert.match(surface.innerHTML, /456 sompi/);
  assert.doesNotMatch(surface.innerHTML, /class="done"><b>(SecurityCertified|Panel receipts|Claim-local settlement)/);
  for (const mismatch of [{ tipBlock:classId }, { nowDaa:26 }, { claimId:classId }, { tipBlock:null }]) {
    const saved = { ...life };
    Object.assign(life, mismatch);
    await context.renderClaim(id);
    assert.doesNotMatch(surface.innerHTML, /quorum at DAA|456 sompi/);
    Object.assign(life, saved);
  }
  panel.claimId = classId;
  life.securityCertified = true;
  claim.securityCertification = life.certificationCode = 'certified';
  await context.renderClaim(id);
  assert.doesNotMatch(surface.innerHTML, /1 \/ 1 reported/);
  assert.match(surface.innerHTML, /class="done"><b>SecurityCertified/);
  detail.tipBlock = null;
  panel.claimId = id;
  await context.renderClaim(id);
  assert.match(surface.innerHTML, /Claim status unknown/);
  assert.match(surface.innerHTML, /1 \/ 1 reported at DAA 24.*branch unverified/);
  assert.doesNotMatch(surface.innerHTML, /Bond list|quorum at DAA|456 sompi/);
  panelReply.available = false;
  context.scanClaimsOf = async () => [{ claimId:id, classId, phase:'final', acceptedDaa:12,
    execFirstRound:33, execLastRound:36, execTicketsSpent:2, execTickets:4, vestingStage:'maturing' }];
  await context.renderClaim(id + '/' + bond);
  assert.match(surface.innerHTML, /Bond list/);
  assert.ok(surface.innerHTML.includes('model ' + classId));
  assert.match(surface.innerHTML, /accepted DAA 12 · rounds 33–36/);
  assert.match(surface.innerHTML, /tickets spent 2 \/ 4 · vesting maturing/);
  assert.doesNotMatch(surface.innerHTML, /1 \/ 1 reported|class="done"/);
  Object.assign(panelReply, { available:true, truncated:true, assignments:[] });
  await context.renderClaim(id);
  assert.match(surface.innerHTML, /Panel receipts · unknown · response truncated/);
  assert.doesNotMatch(surface.innerHTML, /no active|no record/);
  assert.equal(context.scanAuditStep({ status:'not-applicable' }).d, 'not applicable');
  assert.equal(context.scanAuditStep({ ...life.capacityAudit, validReceipts:1 }, false, 25).d, 'unknown');
  if (process.argv.includes('--census52')) {
    const records = JSON.parse(fs.readFileSync(0, 'utf8'));
    assert.equal(records.length, 83);
    let waiting = 0, finals = 0, voided = 0;
    for (const [cid, observed, , assignments] of records) {
      context.optionalView = context.palwRead = async (method, args) => {
        if (method === 'getPalwClaimDetail') {
          assert.equal(args.claimHex, cid);
          return wrap(observed);
        }
        if (method === 'getPalwPanelAssignments') {
          assert.equal(args.claimId, cid);
          return assignments;
        }
        assert.equal(method, 'getPalwFenceSchedule');
        return { __unsupported: true }; // no matching lifecycle observation in this archive
      };
      await context.renderClaim(cid);
      assert.ok(surface.innerHTML.includes(observed.tipBlock));
      assert.doesNotMatch(surface.innerHTML, /class="done"><b>(Panel receipts|Capacity auditor receipts|SecurityCertified|Claim-local settlement)|quorum at DAA/);
      if (observed.awaitsCapacityAudit) {
        assert.match(surface.innerHTML, /1 \/ 1 reported at DAA .*branch unverified/);
        assert.match(surface.innerHTML, /awaiting capacity audit · phase deadline not set/);
        waiting++;
      } else if (observed.claim.phase === 'final') {
        assert.match(surface.innerHTML, /Final at DAA/);
        assert.match(surface.innerHTML, /not-certified/);
        finals++;
      } else {
        assert.match(surface.innerHTML, /voided at DAA/);
        assert.match(surface.innerHTML, /withdrawn/);
        voided++;
      }
    }
    assert.deepEqual([waiting, finals, voided], [15, 6, 62]);
    console.log('83 historical claims rendered');
  }
  console.log('native settlement explorer tests passed');
})().catch(error => { console.error(error); process.exitCode = 1; });
