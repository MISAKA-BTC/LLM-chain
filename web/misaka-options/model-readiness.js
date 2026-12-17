/* Chain-backed production readiness, independent of a store's Open/Not open state.
 * Classic script for the existing no-build frontend; injected RPC transport, no VPS DB.
 */
(function (root) {
  'use strict';
  const cache = new Map();
  let pending = null, lastRefresh = 0;
  const escape = s => String(s ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
  const positive = value => { try { return BigInt(value || 0) > 0n; } catch (_) { return false; } };
  const seatCount = model => model?.available === true && model?.found === true && Number.isSafeInteger(model.readySeats) && model.readySeats >= 0 ? model.readySeats : null;
  const hash64 = value => typeof value === 'string' && /^[0-9a-f]{128}$/.test(value);
  function admissionAt(reply, classId) {
    if (reply?.available !== true || reply?.found !== true || typeof reply.viewJson !== 'string') return null;
    try {
      const view = JSON.parse(reply.viewJson);
      if (view?.kind !== 'palwMad2Admission' || !hash64(view.selectedBlock) || view.model?.model !== classId
          || !Number.isSafeInteger(view.nowDaa) || view.nowDaa < 0 || view.nowDaa !== reply.nowDaa
          || typeof view.model.miningAuthorized !== 'boolean'
          || ('commonAdmissionActive' in view && typeof view.commonAdmissionActive !== 'boolean')) return null;
      return view;
    } catch (_) { return null; }
  }
  function matchingFacts(probe, bond, admission, classId) {
    return probe?.available === true && probe.bondKnown === true && typeof probe.notReadyReason === 'string'
      && probe.classId === classId && probe.chainPoint === admission.selectedBlock && probe.daaScore === admission.nowDaa
      && Array.isArray(probe.lockedBondOutpoints) && probe.lockedBondOutpoints.includes(bond);
  }
  function classify(model, probes, economics, probeComplete, admission, classId) {
    const ledger = economics?.ledger;
    const finals = ledger?.available === true ? ledger.finals : economics?.claimsFinal;
    const rewardRecorded = ledger?.available === true && positive(ledger.producerNamedSompi ?? ledger.producerPaidSompi);
    const history = finals == null ? 'Final unknown' : `Final ${finals}${rewardRecorded ? ' · reward recorded' : ''}`;
    if (model?.available !== true || model?.found !== true || model.classId !== classId) return {label:'Unknown', tone:'dim', history, reason:'The node has not confirmed this class registration.'};
    if (!admission || admission.model?.model !== classId) return {label:'Unknown', tone:'dim', history, reason:'Mining authorization for this class is unconfirmed.'};
    const legacy = admission.commonAdmissionActive === false;
    if (admission.model.miningAuthorized === false && admission.commonAdmissionActive === undefined)
      return {label:'Unknown', tone:'dim', history, reason:'No MAD2 mining authorization. This node did not report whether the rule applies at this point.'};
    if (!legacy && admission.model.miningAuthorized === false) return {label:'Not ready', tone:'warn', history, reason:`The class is not authorized to mine at evaluation DAA ${admission.nowDaa}.`};
    if (!legacy && admission.model.miningAuthorized !== true) return {label:'Unknown', tone:'dim', history, reason:'Mining authorization for this class is unconfirmed.'};
    const verified = probes.filter(({facts, bond}) => matchingFacts(facts,bond,admission,classId));
    const passing = verified.find(({facts}) => facts.notReadyReason === '');
    if (passing) return {label:'Ready', tone:'ok', history, reason:`At evaluation DAA ${admission.nowDaa}, ${legacy ? 'the prior contract applies' : 'mining is authorized'} and the node reports eligibility for an inspected bond on the same selected parent. Producer activity and Final are separate.`};
    const ready = seatCount(model);
    const seats = ready === null ? 'Seats unknown' : `${ready} registry-ready seats`;
    const refusal = verified.find(({facts}) => facts.notReadyReason)?.facts.notReadyReason;
    if (refusal) return {label:'Not ready', tone:'warn', history, reason:`${seats}. Inspected bonds are not eligible: ${refusal}`};
    return {label:probeComplete ? 'Registered only' : 'Unknown', tone:'dim', history, reason:`${seats}. No inspected bond has a confirmed ready-to-produce verdict. ${model.reason || model.registryState || ''}`};
  }
  function cell(rec, compact = false) {
    const entry = cache.get(rec.classId || rec.lineId);
    const state = entry && Date.now() - entry.at < 45000 ? entry.state : {label:'Checking…',tone:'dim',history:'',reason:'Reading registration, producer eligibility and Final records from the node.'};
    const explanation = state.reason + ' Final counts are the node’s retained records, not a lifetime total. Reward recorded means named/vested by Final; it does not prove spendable payout. Market opening and member benefits are separate.';
    return `<span class="model-production ${escape(state.tone)}" title="${escape(explanation)}"><span class="production-label">${escape(state.label)}</span><small>${escape(compact ? state.history.replace(/ · reward recorded$/, '') : state.history)}</small></span>`;
  }
  function panelCell(rec) {
    const entry = cache.get(rec.classId || rec.lineId);
    const fresh = entry && Date.now() - entry.at < 45000;
    const count = fresh ? entry.readySeats : null;
    const required = fresh ? entry.requiredReadySeats : null;
    const details = ['Registry readiness records'];
    if (Number.isSafeInteger(required)) details.push(`Registry profile threshold ${required}`);
    if (fresh && Number.isSafeInteger(entry.panelSize)) details.push(`Seats per new Panel ${entry.panelSize}`);
    if (fresh && Number.isSafeInteger(entry.panelRequiredReady)) details.push(`Pre-ready seats required for this Panel profile ${entry.panelRequiredReady}`);
    const explanation = details.join('. ') + '.';
    return `<span class="panel-ready-count" title="${escape(explanation)}">${count == null ? '—' : count}</span>`;
  }
  async function parallel(items, fn, width = 3) {
    let index = 0;
    await Promise.all(Array.from({length:Math.min(width,items.length)}, async () => { while (index < items.length) { const item = items[index++]; await fn(item); } }));
  }
  function refresh(records, rpc, notify = () => {}) {
    if (pending) return pending;
    const ids = [...new Set(records.map(r => r.classId || r.lineId).filter(Boolean))];
    if (Date.now() - lastRefresh < 20000 && ids.every(id => cache.has(id))) return Promise.resolve();
    pending = (async () => {
      const safe = (method, params) => Promise.resolve().then(() => rpc(method, params)).catch(() => null);
      const [seats, economics] = await Promise.all([safe('getPalwPanelSeats', {classId:''}), safe('getPalwClassEconomics', {})]);
      // The fleet is a discovery source, never authority for readiness. Probe registered bonds
      // with the chain's own ready_to_produce verdict; a seat count alone must not turn green.
      const fleet = [...new Set((seats?.seats || []).map(s => s.bondOutpoint).filter(Boolean))].slice(0,16);
      const econ = new Map((economics?.available ? economics.classes || [] : []).map(e => [e.classId,e]));
      await parallel(ids, async classId => {
        const [model, panel, admissionReply] = await Promise.all([
          safe('getPalwModel', {classId}),
          safe('getPalwClassPanelStatus', {classId}),
          safe('getPalwFenceSchedule', {view:'mad2-admission',key:classId}),
        ]);
        const admission = admissionAt(admissionReply,classId);
        const panelStatus = panel?.available && panel.found ? panel.status : null;
        const owners = records.filter(r => (r.classId || r.lineId) === classId).map(r => r.row?.owner).filter(o => o?.transactionId).map(o => `${o.transactionId}:${o.index}`);
        const bonds = [...new Set([...owners,...fleet])].slice(0,16);
        const probes = [];
        const entry = {at:Date.now(),readySeats:seatCount(model),requiredReadySeats:model?.requiredReadySeats,panelSize:panelStatus?.panelSize,panelRequiredReady:panelStatus?.requiredReadySeats,state:classify(model,[],econ.get(classId),false,admission,classId)};
        cache.set(classId,entry);
        notify(); // Panel count and registration/Final history never wait for all bond probes.
        // Probe only when authorized or explicitly on the prior contract. The built-in floor is not gated
        // by Panel quorum, so readySeats < requiredReadySeats is not a universal refusal.
        if (model?.available === true && model.found === true && model.classId === classId && (admission?.commonAdmissionActive === false || admission?.model.miningAuthorized === true)) {
          let permitted = false;
          await parallel(bonds, async bond => {
            if (permitted) return;
            const match = /^([0-9a-f]{128}):(0|[1-9]\d{0,9})$/.exec(bond);
            if (!match || Number(match[2]) > 0xffffffff) return;
            const probe = await safe('getPalwProducerFacts', {classId,bondTransactionId:match[1],bondIndex:Number(match[2]),withBond:true});
            probes.push({facts:probe,bond});
            if (matchingFacts(probe,bond,admission,classId) && probe.notReadyReason === '') permitted = true;
          },4);
        }
        const complete = seats?.available === true && probes.length === bonds.length
          && probes.every(({facts,bond}) => matchingFacts(facts,bond,admission,classId));
        cache.set(classId,{...entry,at:Date.now(),state:classify(model,probes,econ.get(classId),complete,admission,classId)});
        notify();
      });
      lastRefresh = Date.now();
    })().finally(() => { pending = null; });
    return pending;
  }
  const phoneCell = rec => `<div class="production-phone">${cell(rec,true)} <small>· Registry seats ${panelCell(rec)}</small></div>`;
  const api = {cell,panelCell,phoneCell,refresh,classify,seatCount};
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.MISAKA_READINESS = api;
})(typeof window === 'undefined' ? globalThis : window);
