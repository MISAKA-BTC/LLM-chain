// Read-only, implicit-tip account form. Explicit-parent SDK reads stay pinned.
(function (root) {
  'use strict';

  async function read(rpc, params, current) {
    async function tip() {
      const { sink } = await rpc('getSink', {});
      if (typeof sink !== 'string' || !/^[0-9a-f]{128}$/i.test(sink)) throw new Error('Invalid selected parent');
      return sink;
    }
    let parent = await tip();
    for (let attempt = 0; current(); attempt++) {
      try {
        const view = await rpc('getMoe3Position', { ...params, parent, bondTxid: '', bondIndex: 0 });
        if (view.parent !== parent || view.model !== params.model.toLowerCase() || view.quantityProfile !== 'MOE3' || view.decimals !== 8) {
          throw new Error('POSITION response differs from the requested parent, model or quantity profile');
        }
        checkBalance(view);
        if (!current()) return null;
        const again = await rpc('getMoe3Position', { ...params, parent, bondTxid: '', bondIndex: 0 });
        if (!current()) return null;
        if (JSON.stringify(view) !== JSON.stringify(again) || await tip() !== parent)
          throw new Error('POSITION publication changed. Read the balance again.');
        if (!current()) return null;
        return { parent, view };
      } catch (error) {
        const d = error.diagnostic;
        if (attempt || !current() || d?.code !== 'NativeUnavailable' || d.retry !== 'AfterStateChange' || d.parent !== parent) throw error;
        const next = await tip();
        if (next === parent) throw error;
        parent = next;
      }
    }
    return null;
  }

  function describe(error) {
    const d = error.diagnostic;
    if (!d) return error.message;
    const detail = JSON.stringify(d, null, 2);
    if (d.code === 'NotFinalized') {
      return 'Balance unknown. Check whether the MOE3 market exists and is active at this parent.\n' + detail;
    }
    if (d.code === 'NativeUnavailable') {
      return 'Balance unknown. The selected ledger is unavailable. Refresh the account after the node updates.\n' + detail;
    }
    return detail;
  }

  function track(form, output) {
    let generation = 0;
    form.addEventListener('disconnected', () => {
      generation++;
      if (output.textContent) output.textContent = 'Disconnected. Read again after synchronization.';
    });
    form.addEventListener('input', () => {
      generation++;
      output.textContent = '';
    });
    return () => {
      const run = ++generation;
      return () => output.isConnected && generation === run;
    };
  }

  const orderView = 'moe3-order-settlement-v1';
  const terminal = ['filled', 'closed', 'cancelled', 'expired', 'self-match-prevented'];
  const isHash = (value, length = 128) => typeof value === 'string' && value.length === length
    && /^[0-9a-f]+$/.test(value) && !/^0+$/.test(value);
  // Never coerce a quantity through a JavaScript number, even for validation.
  const decimal = value => typeof value === 'string' && /^(0|[1-9][0-9]{0,38})$/.test(value)
    && (value.length < 39 || value <= '340282366920938463463374607431768211455');
  function check(ok) {
    if (!ok) throw new Error('Inconsistent order settlement response. No amounts shown.');
  }
  const matches = (a, b) => a?.block === b.block && a?.root === b.root;
  const fills = row => row.fills === undefined ? [] : row.fills;
  // Settlement labels are assigned after the RPC compares native legs.
  // Compare native fields independent of JSON insertion order. A label can
  // change when protection advances while the selected block stays put.
  const sorted = obj => Object.fromEntries(Object.entries(obj).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0));
  const nativeLeg = ({settlement, ...leg}) => sorted(leg);
  const legKey = f => JSON.stringify(nativeLeg(f));
  function rowKey({settlement, ...row}) {
    if (row.fills) row.fills = row.fills.map(nativeLeg);
    if (row.clearing) row.clearing = sorted(row.clearing);
    return JSON.stringify(sorted(row));
  }
  const retained = new WeakMap();
  const snapshotKey = s => JSON.stringify([s.block, s.root, s.daa, s.elapsedMs, rowKey(s.row)]);
  const u64 = v => decimal(v) && BigInt(v) <= 18446744073709551615n;

  function checkExtension(now, before) {
    check(BigInt(now.daa) >= BigInt(before.daa) && BigInt(now.elapsedMs) >= BigInt(before.elapsedMs));
    if (now.block === before.block) return check(snapshotKey(now) === snapshotKey(before));
    const a = now.row, b = before.row;
    if (b.status === 'not-found') return;
    if (terminal.includes(b.status)) return check(rowKey(a) === rowKey(b));
    check(a.status !== 'not-found');
    if (b.status === 'open') {
      check(['open','closed','cancelled'].includes(a.status) && a.fills === undefined);
      if (a.status === 'cancelled') return;
      check(listingRound(a) === listingRound(b));
    } else check(Array.isArray(a.fills));
    for (const key of ['model','owner','lots','lotAtoms','buy','tick','priority','expiresMs','deadlineDaa','maxFeeSompi','registered']) {
      if (a[key] != null) check(a[key] === b[key]);
    }
    check(BigInt(a.filledLots) >= BigInt(b.filledLots));
    if (!a.fillsTruncated) check(!b.fillsTruncated && fills(b).every((f, i) => i < fills(a).length && legKey(f) === legKey(fills(a)[i])));
  }

  // Listing v1 stores a signed slot for an open order, but a zero-based
  // round index in the clearing receipt. BigInt is only for this clock.
  function listingRound(row) {
    const period = row.status === 'open' ? row.period : row.clearing?.period;
    check(decimal(period));
    const index = BigInt(period) - (row.status === 'open' ? 0x4c4d060100000000n : 0n);
    check(index >= 0n && index < 40n);
    return index + 1n;
  }

  function checkSnapshot(state, order) {
    check(isHash(state?.block) && isHash(state.root) && u64(state.daa) && u64(state.elapsedMs));
    const row = state.row;
    if (row?.status === 'not-found') {
      check(row.orderId === undefined && row.fills === undefined && row.fillsTruncated === undefined && !row.clearing);
      return row;
    }
    check(row?.orderId === order && [...terminal, 'open', 'resting', 'partial'].includes(row.status));
    const listing = ['open', 'closed'].includes(row.status) || (row.status === 'cancelled' && row.lots === undefined);
    check(listing ? row.fills === undefined && row.fillsTruncated === undefined : Array.isArray(row.fills));
    check(fills(row).length <= 64
      && (row.fillsTruncated === undefined || row.fillsTruncated === true));
    for (const item of [row, ...fills(row), ...(row.clearing ? [row.clearing] : [])]) {
      for (const [name, value] of Object.entries(item)) {
        if (value !== null && /(?:[Ss]ompi|[Aa]toms|[Ll]ots|Tick|Ms|Daa|^tick|^tradeSequence|^tradeIndex|^period)$/.test(name)) {
          check(decimal(value));
        }
      }
    }
    check(decimal(row.remainingLots) && decimal(row.heldAtoms) && decimal(row.heldSompi));
    if (row.status === 'cancelled') check(isHash(row.cancelBlock) && isHash(row.cancelTransaction));
    if (row.status === 'closed') check(isHash(row.clearing?.receipt) && decimal(row.clearing.priceSompi));
    else check(row.clearing === undefined);
    if (row.status === 'open' || row.status === 'closed') listingRound(row);
    check(decimal(row.feeSompi) || (row.status === 'closed' && !row.buy && row.feeScope === 'owner-round' && row.feeSompi === null));
    if (row.lots === undefined) {
      check(row.status === 'cancelled' && row.unfilledLots === null && row.fills === undefined);
    } else {
      check(decimal(row.lots) && decimal(row.filledLots) && decimal(row.unfilledLots)
        && typeof row.buy === 'boolean' && isHash(row.model) && decimal(row.lotAtoms));
      check([row.lots, row.filledLots, row.unfilledLots, row.remainingLots].every(u64)
        && BigInt(row.lots) > 0n && BigInt(row.filledLots) + BigInt(row.unfilledLots) === BigInt(row.lots)
        && row.remainingLots === (terminal.includes(row.status) ? '0' : row.unfilledLots));
      if (row.status === 'closed' && row.filledLots !== '0') check(decimal(row.priceSompi));
      if (row.expiresMs != null) check(decimal(row.deadlineDaa));
    }
    const seen = new Set();
    let displayed = 0n;
    for (const f of fills(row)) {
      check(isHash(f.block) && isHash(f.maker) && isHash(f.taker) && (f.maker === order) !== (f.taker === order)
        && [f.tradeSequence, f.tradeIndex, f.lots, f.priceSompi, f.costSompi, f.sellerNetSompi, f.burnSompi, f.creatorSompi].every(u64));
      const position = f.tradeSequence + '/' + f.tradeIndex;
      check(!seen.has(position) && BigInt(f.lots) > 0n
        && BigInt(f.costSompi) === BigInt(f.sellerNetSompi) + BigInt(f.burnSompi) + BigInt(f.creatorSompi));
      seen.add(position);
      displayed += BigInt(f.lots);
    }
    if (row.fills) check(row.fillsTruncated ? displayed <= BigInt(row.filledLots) : displayed === BigInt(row.filledLots));
    return row;
  }

  function checkComparison(doc, previous) {
    const change = doc.comparison;
    if (!previous) return check(change === null);
    if (change?.relation === 'previous-unavailable') {
      return check(previous.block !== doc.tip && previous.block !== doc.settled.block
        && change.fillComparisonComplete === false && change.removedFillIndices === undefined
        && change.previous === undefined && change.removedClearingReceipt === undefined);
    }
    const detached = ['rolled-back', 'off-branch'].includes(change?.relation);
    check((detached || ['same', 'extended'].includes(change?.relation))
      && (change.relation === 'same') === (previous.block === doc.tip)
      && matches(change.previous, previous) && change.currentStatus === doc.latest.row.status
      && typeof change.rowChanged === 'boolean' && typeof change.fillComparisonComplete === 'boolean');
    const old = checkSnapshot(change.previous, doc.order);
    const latest = doc.latest.row;
    check(old.settlement === 'historical' && fills(old).every(f => f.settlement === undefined)
      && change.fillComparisonComplete === (!old.fillsTruncated && !latest.fillsTruncated));
    const saved = retained.get(previous);
    if (saved) check(saved === snapshotKey(change.previous));
    if (previous.block === doc.settled.block) {
      check(!detached);
      checkExtension(change.previous, doc.settled);
    }
    if (!detached) checkExtension(doc.latest, change.previous);
    if (change.relation === 'rolled-back') checkExtension(change.previous, doc.latest);
    const differs = rowKey(old) !== rowKey(latest);
    check((change.rowChanged || !differs)
      && (!(change.fillComparisonComplete || change.relation === 'same') || change.rowChanged === differs));
    const removed = [];
    if (detached && !latest.fillsTruncated) {
      const live = new Set(fills(latest).map(legKey));
      fills(old).forEach((f, i) => { if (!live.has(legKey(f))) removed.push(i); });
    }
    check(JSON.stringify(change.removedFillIndices) === JSON.stringify(removed));
    const receipt = detached && JSON.stringify(sorted(old.clearing || {})) !== JSON.stringify(sorted(latest.clearing || {}))
      ? old.clearing?.receipt ?? null : null;
    check(change.removedClearingReceipt === receipt);
  }

  function checkOrder(reply, network, tip, order, previous) {
    check(reply?.available === true && reply.found === true && typeof reply.viewJson === 'string'
      && reply.viewJson.length <= 512 * 1024 && new TextEncoder().encode(reply.viewJson).length <= 512 * 1024);
    const d = JSON.parse(reply.viewJson);
    const daa = Number.isSafeInteger(reply.nowDaa) ? String(reply.nowDaa) : reply.nowDaa;
    check(d?.kind === orderView && d.version === 1 && d.network === network && d.tip === tip && d.order === order
      && u64(daa) && d.daa === daa && d.externalWithdrawalAuthorized === false
      && isHash(d.genesis) && isHash(d.profileId) && isHash(d.consensusParamsId, 64) && isHash(d.consensusScheduleId, 64));
    const contract = [d.genesis, d.profileId, d.consensusParamsId, d.consensusScheduleId].join('/');
    check(previous ? matches(d.previousAnchor, previous) && previous.contract === contract : d.previousAnchor === null);
    if (d.status === 'pending' || d.status === 'safety-stop') {
      check([d.latest, d.safe, d.settled, d.comparison].every(v => v === null));
      return { doc: d, anchor: previous };
    }
    const latest = checkSnapshot(d.latest, order);
    const protectedRow = checkSnapshot(d.settled, order);
    check(u64(d.generation) && d.latest.block === tip && d.latest.daa === daa && matches(d.safe, d.settled)
      && (d.settled.block !== tip || d.settled.root === d.latest.root));
    const protectedStatus = protectedRow.status === 'not-found' ? 'not-observed'
      : !terminal.includes(protectedRow.status) ? 'protected-open'
      : protectedRow.fillsTruncated ? 'protected-incomplete' : 'settled';
    check(protectedRow.settlement === protectedStatus && fills(protectedRow).every(f => f.settlement === 'settled'));
    const status = latest.status === 'not-found' ? 'not-observed' : protectedStatus === 'settled' ? 'settled' : 'provisional';
    check(d.status === status && latest.settlement === status);
    checkExtension(d.latest, d.settled);
    // A protected fill must match the full leg, including price and fees.
    // Only the legs carried by this bounded response can establish settlement.
    const protectedLegs = fills(protectedRow).map(legKey);
    const latestLegs = fills(latest).map(legKey);
    if (!latest.fillsTruncated) {
      check(protectedLegs.every((key, i) => protectedRow.fillsTruncated ? latestLegs.includes(key) : latestLegs[i] === key));
    }
    const unmatched = protectedRow.fillsTruncated ? 'unknown' : 'provisional';
    fills(latest).forEach((f, i) => check(f.settlement === (protectedLegs.includes(latestLegs[i]) ? 'settled' : unmatched)));
    checkComparison(d, previous);
    // Never replace a point that the node could not compare. Preserve
    // it for a retry against a node with the required history.
    if (latest.fillsTruncated || protectedRow.fillsTruncated || (previous && !d.comparison.fillComparisonComplete)) {
      return { doc: d, anchor: previous };
    }
    const anchor = Object.freeze({ network, contract, order, block: tip, root: d.latest.root });
    retained.set(anchor, snapshotKey(d.latest));
    return { doc: d, anchor };
  }

  async function readOrder(rpc, id, network, anchor, current) {
    const order = id.trim().toLowerCase();
    if (!isHash(order)) throw new Error('Enter a nonzero 128-character hexadecimal order ID.');
    const previous = anchor?.order === order && anchor.network === network ? anchor : null;
    const tip = (await rpc('getSink', {})).sink;
    if (!current()) return null;
    check(isHash(tip));
    const key = [tip, order, ...(previous ? [previous.block, previous.root] : [])].join('/');
    const reply = await rpc('getPalwFenceSchedule', { view: orderView, key });
    if (!current()) return null;
    const result = checkOrder(reply, network, tip, order, previous);
    // A stable tip alone does not pin the protected prefix. Compare the
    // complete wire observation even if a restarted node reused a generation.
    if (result.doc.latest) {
      const raw = reply.viewJson, daa = reply.nowDaa;
      const again = await rpc('getPalwFenceSchedule', { view: orderView, key });
      if (!current()) return null;
      if (again?.available !== true || again.found !== true || again.viewJson !== raw || again.nowDaa !== daa) {
        throw new Error('Market publication changed. Check the order again.');
      }
    }
    if ((await rpc('getSink', {})).sink !== tip) throw new Error('Selected tip changed. Check the order again.');
    return current() ? result : null;
  }

  // A saved point is only a request for another node read. No row, amount,
  // order ID, endpoint URL or wallet material is written to storage.
  function orderHistory(env = root, now = () => Date.now()) {
    const prefix = 'mo:order-comparison:v1:';
    const epochKey = prefix + 'epoch';
    const lifetime = 30 * 86400000;
    const unavailable = () => new Error('Saved comparisons need secure browser storage. Uncheck Remember to check only on this page.');
    const conflict = () => new Error('Saved comparisons changed in another tab. Check the order again.');
    const invalid = () => new Error('The saved comparison point is damaged. Clear saved comparisons before saving a new one.');

    // The lock covers synchronous storage only. Do not block another
    // window (including Delete) while waiting for RPC or Web Crypto.
    async function locked(fn) {
      if (!env.navigator?.locks?.request) throw unavailable();
      return env.navigator.locks.request(prefix, () => {
        try { return fn(env.localStorage); }
        catch (err) {
          if (err?.name === 'Error') throw err;
          throw unavailable();
        }
      });
    }
    const hex = bytes => Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('');
    const nonce = () => hex(env.crypto.getRandomValues(new Uint8Array(16)));
    async function digest(value) {
      const data = new TextEncoder().encode(JSON.stringify(value));
      return hex(new Uint8Array(await env.crypto.subtle.digest('SHA-256', data)));
    }
    function checkTime(at) {
      const time = now();
      if (!Number.isSafeInteger(at) || at <= 0 || at > time) throw invalid();
      if (time - at >= lifetime) throw new Error('Saved comparison expired. Clear saved comparisons to start again.');
    }
    async function decode(key, raw, network, order) {
      if (raw === null) return null;
      let point;
      try {
        if (raw.length > 1536) throw invalid();
        point = JSON.parse(raw);
      } catch { throw invalid(); }
      const { block, root, contract, snapshot, at, revision, check } = point || {};
      const parts = typeof contract === 'string' ? contract.split('/') : [];
      const fields = { block, root, contract, snapshot, at, revision };
      if (!isHash(block) || !isHash(root) || !isHash(snapshot,64) || !isHash(revision,32)
        || parts.length !== 4 || !parts.every((part,i) => isHash(part, i < 2 ? 128 : 64))
        || !isHash(check,64) || raw !== JSON.stringify({ ...fields, check })
        || await digest([key, fields]) !== check) throw invalid();
      checkTime(at);
      return { anchor:Object.freeze({ block, root, contract, network, order }), snapshot, at };
    }

    function target(id, network, endpoint) {
      const order = id.trim().toLowerCase();
      if (!isHash(order)) throw new Error('Enter a nonzero 128-character hexadecimal order ID.');
      if (!env.crypto?.subtle || !env.crypto.getRandomValues) throw unavailable();
      let url;
      try { url = new URL(endpoint); } catch { throw unavailable(); }
      if (!['ws:', 'wss:'].includes(url.protocol) || !network) throw unavailable();
      return { order, scope:[orderView, network, url.href, order] };
    }

    async function compare(rpc, id, network, endpoint, current) {
      const { order, scope } = target(id, network, endpoint);
      // A shared random epoch prevents a delayed first read (no existing
      // point) from recreating history after a clear in another tab.
      const epoch = await locked(storage => {
        if (!current()) return null;
        let token = storage.getItem(epochKey);
        if (token == null) {
          token = nonce();
          storage.setItem(epochKey, token);
        }
        if (!isHash(token,32)) throw invalid();
        return token;
      });
      if (!current() || !epoch) return null;
      const key = prefix + await digest(scope);
      const raw = await locked(storage => {
        if (storage.getItem(epochKey) !== epoch) throw conflict();
        return storage.getItem(key);
      });
      const saved = await decode(key, raw, network, order);
      if (!current()) return null;
      const result = await readOrder(rpc, order, network, saved?.anchor, current);
      if (!result || !current()) return null;
      const d = result.doc, before = d.comparison?.previous;
      if (before && await digest(snapshotKey(before)) !== saved.snapshot) {
        throw new Error('The node returned different details for the saved point. History was not updated.');
      }
      let replacement = null;
      let note = saved ? 'Saved point unchanged. The comparison is incomplete.' : 'No complete observation to save.';
      if (d.latest && !d.latest.row.fillsTruncated && !d.settled.row.fillsTruncated
          && (!saved || (before && d.comparison.fillComparisonComplete))) {
        const { block, root, contract } = result.anchor;
        const fields = { block, root, contract, snapshot:await digest(snapshotKey(d.latest)), at:now(), revision:nonce() };
        replacement = JSON.stringify({ ...fields, check:await digest([key, fields]) });
        note = saved ? 'Compared with the saved point and updated it on this device.' : 'First comparison point saved on this device.';
      }
      return locked(storage => {
        if (!current()) return null;
        if (storage.getItem(epochKey) !== epoch || storage.getItem(key) !== raw) throw conflict();
        if (saved) checkTime(saved.at);
        if (replacement) storage.setItem(key, replacement);
        return { ...result, note };
      });
    }

    async function forget(id, network, endpoint) {
      const key = prefix + await digest(target(id, network, endpoint).scope);
      return locked(storage => {
        // Invalidate outstanding writes, including first reads in other tabs.
        storage.removeItem(epochKey);
        storage.removeItem(key);
      });
    }

    function clear() {
      return locked(storage => {
        storage.removeItem(epochKey);
        // Storage key order can change when an entry is removed.
        const keys = [];
        for (let i = 0; i < storage.length; i++) {
          const key = storage.key(i);
          if (key?.startsWith(prefix)) keys.push(key);
        }
        for (const key of keys) storage.removeItem(key);
      });
    }
    return { compare, forget, clear };
  }

  function describeOrder(d) {
    const lines = [];
    const refs = ['Order  ' + d.order, 'Network  ' + d.network + ' · DAA ' + d.daa, 'Selected block  ' + d.tip];
    const anchor = a => a.block + '\nRoot  ' + a.root;
    if (d.previousAnchor) refs.push('Previous block  ' + anchor(d.previousAnchor));
    if (!d.latest) {
      lines.push(d.status === 'safety-stop' ? 'Safety stop. The node cannot reconcile the market states.'
        : 'Pending. The node has no stable market snapshot yet.');
      lines.push('Amounts and history comparison unavailable.');
      return { summary: lines.join('\n'), details: refs.join('\n') };
    }
    const row = d.latest.row, protectedRow = d.settled.row, change = d.comparison;
    const value = n => n ?? 'unknown';
    const fillId = f => '#' + f.tradeSequence + '/' + f.tradeIndex;
    const fill = f => fillId(f) + ' · ' + f.lots + ' lots at ' + f.priceSompi + ' sompi/lot';
    const context = r => r.status === 'not-found' ? 'not observed' : r.status + ' · ' + r.settlement;
    lines.push('Selected  ' + context(row), 'Protected  ' + context(protectedRow));
    if (d.status === 'provisional') lines.push('Provisional results may change after a reorganization.');
    if (d.status === 'not-observed') lines.push('No selected record. Cancellation and execution are unconfirmed.');
    if (row.fillsTruncated || protectedRow.fillsTruncated) lines.push('Incomplete fill history. Totals may include other fills.');
    if (change) {
      if (change.relation === 'previous-unavailable') {
        lines.push('Previous snapshot unavailable. Changes to earlier results are unknown.');
      } else {
        const reorg = ['off-branch', 'rolled-back'].includes(change.relation);
        lines.push((reorg ? 'Reorganization · ' : 'Since last check · ') + change.relation
          + ' · ' + (change.rowChanged ? 'order changed' : 'order unchanged'));
        if (!change.fillComparisonComplete) lines.push('Incomplete history comparison. Some removed fills may be missing.');
        const prior = change.previous.row;
        if (change.rowChanged) lines.push('Previous status  ' + prior.status);
        if (reorg && row.status !== 'not-found') {
          lines.push('Order visible on the selected branch. A new submission is not established.');
          if (prior.status !== 'not-found') {
            for (const [name, label] of [['feeSompi','Order fees'], ['grossSompi','Gross'], ['sellerNetSompi','Seller net']]) {
              if (prior[name] != null && row[name] != null && prior[name] !== row[name]) {
                lines.push(label + ' changed  ' + prior[name] + ' → ' + row[name] + ' sompi');
              }
            }
          }
        }
        if (reorg && prior.status === 'cancelled' && prior.cancelTransaction !== row.cancelTransaction) {
          lines.push('Previous cancellation withdrawn.');
        }
        for (const i of change.removedFillIndices) {
          const f = prior.fills[i];
          lines.push('Withdrawn fill  ' + fill(f));
          refs.push('Withdrawn ' + fillId(f) + ' block  ' + f.block);
        }
        if (change.removedClearingReceipt) lines.push('Withdrawn auction receipt  ' + change.removedClearingReceipt);
      }
    }
    if (row.status !== 'not-found') {
      if (row.model) refs.push('Model  ' + row.model);
      if (row.lots !== undefined) {
        lines.push('', (row.buy ? 'Buy' : 'Sell') + ' · ' + row.lots + ' lots · ' + row.lotAtoms + ' POSITION atoms/lot',
          'Filled  ' + row.filledLots + ' · Unfilled  ' + row.unfilledLots + ' · Still open  ' + row.remainingLots);
      } else lines.push('Historical cancellation. Original and unfilled quantities unavailable.');
      if (row.status === 'cancelled') refs.push('Cancellation  ' + row.cancelTransaction, 'Cancelled in block  ' + row.cancelBlock);
      if (row.status === 'open' || row.status === 'closed') {
        const round = listingRound(row);
        lines.push('Auction round  ' + round + ' of 40 · close at ' + (round * 900000n) + ' ms after listing');
      }
      if (row.clearing) {
        lines.push(row.filledLots === '0' ? 'Auction closed without a fill for this order.'
          : 'Auction fill  ' + row.priceSompi + ' sompi/lot · ' + row.settlement);
        refs.push('Auction receipt  ' + row.clearing.receipt);
      }
      if (row.tick != null) lines.push('Limit tick  ' + row.tick);
      if (row.maxFeeSompi != null) lines.push('Fee cap  ' + row.maxFeeSompi + ' sompi');
      if (row.expiresMs != null) lines.push('Expiry  ' + row.expiresMs + ' market ms · deadline DAA ' + row.deadlineDaa);
      lines.push('Held  ' + row.heldSompi + ' sompi · ' + row.heldAtoms + ' POSITION atoms',
        'Released  ' + value(row.releasedSompi) + ' sompi · ' + value(row.releasedAtoms) + ' POSITION atoms');
      if (row.grossSompi != null) lines.push('Gross  ' + row.grossSompi + ' sompi');
      lines.push(row.feeSompi == null ? 'Fees calculated across the seller’s round. Exact order fee unavailable.'
        : 'Order fees  ' + row.feeSompi + ' sompi');
      if (row.burnSompi != null && row.creatorSompi != null) {
        lines.push('Order burn  ' + row.burnSompi + ' sompi · Creator  ' + row.creatorSompi + ' sompi');
      }
      if (row.sellerNetSompi != null) lines.push('Seller net  ' + row.sellerNetSompi + ' sompi');
      if (row.priceImprovementSompi != null && row.buy) lines.push('Price improvement  ' + row.priceImprovementSompi + ' sompi');
      for (const f of fills(row)) {
        lines.push('', 'Fill ' + fill(f) + ' · ' + f.settlement,
          'Buyer paid  ' + f.costSompi + ' sompi · Seller net  ' + f.sellerNetSompi + ' sompi',
          'Burn  ' + f.burnSompi + ' sompi · Creator  ' + f.creatorSompi + ' sompi (both sides)');
        refs.push('Fill ' + fillId(f) + ' block  ' + f.block);
      }
    }
    refs.push('Selected root  ' + d.latest.root, 'Selected batch clock  ' + d.latest.elapsedMs + ' ms',
      'Protected block  ' + anchor(d.settled), 'Protected DAA  ' + d.settled.daa,
      'Publication  ' + d.generation, 'Genesis  ' + d.genesis, 'Profile  ' + d.profileId,
      'Consensus parameters  ' + d.consensusParamsId, 'Schedule  ' + d.consensusScheduleId);
    return { summary: lines.join('\n'), details: refs.join('\n') };
  }

  function checkBalance(view) {
    const s = view.settlement;
    if (s == null) return; // Legacy replies have no settled balance.
    const valid = isHash(view.parent) && isHash(view.root) && isHash(s.profile)
      && decimal(view.balanceAtoms) && s.externalAtoms === '0'
      && (s.safe === null || (isHash(s.safe?.block) && isHash(s.safe?.root)));
    const empty = s.settled === null && s.settledAtoms === null;
    const confirmed = s.safe && matches(s.settled, s.safe) && decimal(s.settledAtoms);
    if (valid && (
      (s.status === 'safetyStop' && s.safe === null && empty)
      || (s.status === 'pending' && empty && s.safe?.block !== view.parent)
      || (s.status === 'provisional' && confirmed && s.safe.block !== view.parent)
      || (s.status === 'settled' && confirmed && s.safe.block === view.parent
        && s.safe.root === view.root && s.settledAtoms === view.balanceAtoms))) return;
    throw new Error('Inconsistent POSITION settlement. No balance shown.');
  }

  const capacityView = 'moe3-market-capacity-v1';
  function capacityCheck(ok) {
    if (!ok) throw new Error('Inconsistent market capacity response. No estimates shown.');
  }
  function count(v) {
    capacityCheck(decimal(v) && BigInt(v) <= 18446744073709551615n);
    return BigInt(v);
  }

  function describeCapacity(reply, tip, claim, network) {
    capacityCheck(reply?.available === true && reply.found === true && typeof reply.viewJson === 'string'
      && reply.viewJson.length <= 16384);
    const doc = JSON.parse(reply.viewJson);
    const daa = Number.isSafeInteger(reply.nowDaa) ? String(reply.nowDaa) : reply.nowDaa;
    capacityCheck(doc?.kind === capacityView && doc.version === 1 && doc.tip === tip && doc.claim === claim
      && doc.daa === daa && decimal(daa) && doc.network === network && isHash(doc.genesis)
      && isHash(doc.profileId) && isHash(doc.consensusParamsId, 64) && isHash(doc.consensusScheduleId, 64)
      && doc.admissionGuaranteed === false && doc.externalWithdrawalAuthorized === false);
    const s = doc.sample;
    if (doc.status === 'pending' || doc.status === 'safety-stop') {
      capacityCheck(s === null);
      return doc.status === 'pending' ? 'Pending. A complete market replay is unavailable.'
        : 'Safety stop. No capacity or permit counts available.';
    }
    capacityCheck(doc.status === 'observed' && isHash(s?.latestRoot) && isHash(s.checkpoint?.block)
      && isHash(s.checkpoint.root) && decimal(s.generation));
    const lines = ['Unsettled market history · DAA ' + daa];
    function usage(key, label) {
      const d = s[key];
      const used = count(d.used), left = count(d.remaining);
      capacityCheck(used + left === count(d.limit) && d.limit !== '0');
      lines.push(label + '  ' + used + ' of ' + d.limit + ' · ' + left + ' left');
      return left;
    }
    usage('suffixBlocks', 'Blocks');
    const blocks = count(s.suffixBlocks.used);
    capacityCheck((blocks === 0n) === (tip === s.checkpoint.block)
      && (blocks !== 0n || s.latestRoot === s.checkpoint.root) && count(s.marketBlocks) <= blocks);
    lines.push('Blocks with market activity  ' + s.marketBlocks);
    usage('orders', 'Orders');
    usage('cashFlows', 'Cash flows');
    usage('deltaBytes', 'Delta bytes');
    usage('changedKeys', 'Changed keys');
    usage('diskBytes', 'Retained bytes');
    usage('peakAccountBucket', 'Busiest account bucket');
    usage('peakModelBucket', 'Busiest model bucket');
    capacityCheck(count(s.cashFlows.used) <= count(s.orders.used) && count(s.deltaBytes.used) <= count(s.diskBytes.used));
    const r = s.acceptedRate;
    if (r === null) lines.push('Carrier rate unavailable for this interval.');
    else {
      const total = count(r.acceptedCarriers), control = count(r.controlTotal), tx = count(r.execTx);
      const ms = count(r.elapsedMs);
      capacityCheck(blocks > 0n && total >= blocks && control <= blocks
        && control === count(r.palw) + count(r.heartbeat) + count(r.base) + count(r.otherControl)
        && total === control + tx + count(r.execSlice) && total + count(r.emptySlots) === count(r.slotSpan)
        && r.heartbeatPpm === String(count(r.heartbeat) * 1000000n / total));
      function rate(n, value) {
        if (!ms) { capacityCheck(value === null); return 'unavailable'; }
        const scaled = n * 1000000000n / ms;
        capacityCheck(value === String(scaled));
        return (scaled / 1000000n) + '.' + String(scaled % 1000000n).padStart(6, '0') + ' BPS';
      }
      lines.push('', 'Accepted  ' + rate(total, r.acceptedMicroBps) + ' over ' + ms + ' ms of consensus time',
        'EXEC_TX  ' + tx + ' · ' + rate(tx, r.execTxMicroBps) + ' · EXEC_SLICE  ' + r.execSlice,
        'PALW  ' + r.palw + ' · Heartbeat  ' + r.heartbeat + ' · BASE  ' + r.base + ' · Other control  ' + r.otherControl,
        'Empty slots  ' + r.emptySlots + ' of ' + r.slotSpan);
    }
    const b = s.claimBudget;
    if (b === null) {
      if (claim) lines.push('No permit budget observed for this Claim.');
    } else {
      capacityCheck(claim && isHash(b.budget) && isHash(b.finalId) && typeof b.provisional === 'boolean'
        && count(b.issuedDaa) <= count(daa) && count(b.expiryDaa) >= count(b.issuedDaa)
        && count(b.issued) === count(b.reserved) + count(b.consumed) + count(b.invalidated) + count(b.expired) + count(b.unreserved)
        && (count(daa) <= count(b.expiryDaa) || (b.reserved === '0' && b.unreserved === '0')));
      lines.push('', 'Claim permits  ' + b.issued + ' issued · ' + b.reserved + ' reserved · ' + b.consumed + ' consumed',
        b.unreserved + ' unreserved · ' + b.expired + ' expired · ' + b.invalidated + ' invalidated');
    }
    lines.push('', 'These counts do not guarantee admission, execution or settlement.',
      'Selected block  ' + tip, 'Root  ' + s.latestRoot,
      'Protected block  ' + s.checkpoint.block, 'Root  ' + s.checkpoint.root, 'Publication  ' + s.generation);
    return lines.join('\n');
  }

  function describeRound(reply, tip, claim, network, round) {
    capacityCheck(reply?.available === true && reply.found === true && typeof reply.viewJson === 'string'
      && reply.viewJson.length <= 16384);
    const doc = JSON.parse(reply.viewJson), s = doc?.sample;
    capacityCheck(doc?.kind === 'moe3-market-round-supply-v1' && doc.version === 1 && doc.tip === tip
      && doc.claim === claim && doc.signedRound === round && doc.readOnly === true
      && doc.admissionGuaranteed === false && doc.signingAuthorized === false && doc.externalWithdrawalAuthorized === false);
    if (doc.status === 'pending' || doc.status === 'safety-stop') {
      capacityCheck(s === null);
      return 'Round ' + round + ' · ' + doc.status + '. Permit unknown.';
    }
    capacityCheck(doc.status === 'observed' && s?.market?.status === 'observed');
    const base = describeCapacity({...reply,viewJson:JSON.stringify(s.market)},tip,claim,network);
    const m = s.market.sample, b = m.claimBudget, lane = s.producer;
    const candidate = count(s.candidateDaa);
    capacityCheck(candidate >= count(s.market.daa));
    const status = !b ? 'no-budget' : b.consumed === b.issued ? 'consumed'
      : b.invalidated !== '0' && b.reserved === '0' && b.unreserved === '0' ? 'invalidated'
      : candidate > count(b.expiryDaa) ? 'expired' : b.reserved !== '0' ? 'reserved'
      : b.unreserved !== '0' ? 'awaiting-reservation' : 'exhausted';
    capacityCheck(s.reservationStatus === status);
    const bytes = count(m.reserveBytesPerOrder), keys = count(m.reserveKeysPerOrder);
    capacityCheck(bytes > 0n && keys > 0n);
    const dimensions = [['suffixBlocks',1n],['orders',1n],['deltaBytes',bytes],['diskBytes',bytes],['changedKeys',keys]];
    const short = dimensions.filter(([k,n]) => count(m[k].remaining) < n).map(([k]) => k);
    const ceiling = m.suffixBlocks.remaining === '0' ? 0n : dimensions.slice(1)
      .map(([k,n]) => count(m[k].remaining)/n).reduce((a,b) => a < b ? a : b);
    capacityCheck(s.globalOrderCapacityExhausted === (short.length > 0)
      && JSON.stringify(s.globalOrderShortfalls) === JSON.stringify(short)
      && count(m.nextTemplateGlobalOrderCeiling) === ceiling);
    const index = n => Number.isInteger(n) && n >= 0 && n <= 65535;
    let permit;
    if (lane?.status === 'lane-unobserved') {
      capacityCheck(lane.claimPermit === null);
      permit = 'Unknown';
    } else if (lane?.status === 'candidate-permit') {
      capacityCheck(status === 'reserved' && lane.claimPermit === true && index(lane.childIndex)
        && index(lane.permitIndex) && BigInt(lane.childIndex) < count(b.issued)
        && b.budget.endsWith('ffff') && lane.permitId === b.budget.slice(0,-4) + lane.childIndex.toString(16).padStart(4,'0')
        && isHash(lane.scheduleId) && isHash(lane.templateAnchor) && isHash(lane.reservation));
      for (const k of ['clockSlot','scheduleGeneration','scheduleRound']) count(lane[k]);
      permit = 'Candidate only · ' + lane.permitId;
    } else {
      capacityCheck(lane?.claimPermit === false && ['no-scheduled-permit','other-purpose',
        b ? 'different-budget' : 'no-claim-budget'].includes(lane.status));
      permit = 'No matching permit · ' + lane.status;
    }
    return ['Signed round  ' + round + ' · Candidate DAA  ' + candidate, 'Reservation  ' + status,
      'Claim permit  ' + permit, 'Global order ceiling  ' + ceiling + (short.length ? ' · Limited by ' + short.join(', ') : ''),
      '', base].join('\n');
  }

  async function readCapacity(rpc, id, network, current, signedRound = '') {
    const claim = id.trim().toLowerCase() || null;
    if (claim && !isHash(claim)) throw new Error('Enter a nonzero 128-character Claim ID or leave it blank.');
    const round = signedRound.trim();
    if (round && !claim) throw new Error('A signed round needs a Claim ID.');
    if (round) count(round);
    const tip = (await rpc('getSink', {})).sink;
    if (!current()) return null;
    capacityCheck(isHash(tip));
    const key = tip + (claim ? '/' + claim : '') + (round ? '/round/' + round : '');
    const request = () => rpc('getPalwFenceSchedule', {view:capacityView, key});
    const reply = await request();
    if (!current()) return null;
    const summary = round ? describeRound(reply, tip, claim, network, round) : describeCapacity(reply, tip, claim, network);
    if (JSON.parse(reply.viewJson).status === 'observed') {
      const again = await request();
      if (!current()) return null;
      if (!again?.available || !again.found || again.viewJson !== reply.viewJson || again.nowDaa !== reply.nowDaa)
        throw new Error('Market publication changed. Read capacity again.');
    }
    if ((await rpc('getSink', {})).sink !== tip) throw new Error('Selected tip changed. Read capacity again.');
    return current() ? summary : null;
  }

  const api = { read, describe, track, readOrder, describeOrder, readCapacity, orderHistory };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.MisakaPositionRead = api;
})(globalThis);
