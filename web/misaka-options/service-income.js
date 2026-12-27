// Node observation only. No Wallet instance, trusted contract, signing or spend API.
(function (root) {
  'use strict';
  const view = 'resident-service-income-v2';
  const unknown = 'Service income unknown. No matching payment was confirmed by this read.';
  const isHash = (x, width = 128) => typeof x === 'string' && x.length === width && /^[0-9a-f]+$/.test(x) && !/^0+$/.test(x);
  const isIndex = x => Number.isInteger(x) && x >= 0 && x <= 0xffffffff;
  function requireMatch(test) {
    if (!test) throw new Error('Inconsistent service income response.');
  }
  function u64(text) {
    requireMatch(typeof text === 'string' && /^(0|[1-9][0-9]{0,19})$/.test(text));
    const n = BigInt(text);
    requireMatch(n <= 18446744073709551615n);
    return n;
  }
  const hex = bytes => Array.from(bytes, n => n.toString(16).padStart(2, '0')).join('');

  // Borsh layout of NativeServiceIncomeV1 and its ServiceIncomeEventV1 rows.
  // Only the index and vector length are JS numbers. Conventionally displayed
  // Hash64 bytes are already in wire order.
  function journal(doc) {
    const row = doc.state;
    const data = new Uint8Array(408 + 468 * row.contributions.length);
    const view = new DataView(data.buffer);
    let offset = 0;
    function hash(value) {
      requireMatch(isHash(value));
      for (let i = 0; i < value.length; i += 2) data[offset++] = parseInt(value.slice(i, i + 2), 16);
    }
    function index(n) { requireMatch(isIndex(n)); view.setUint32(offset, n, true); offset += 4; }
    function amount(text) { view.setBigUint64(offset, u64(text), true); offset += 8; }
    hash(doc.genesis); hash(row.recipient); hash(row.allocationBlock); hash(row.allocationRoot);
    hash(row.paymentBlock); hash(row.transactionId); index(row.index); amount(row.outputSompi);
    amount(row.paymentUtxoDaa); index(row.contributions.length);
    for (const c of row.contributions) {
      hash(c.claim); hash(c.work); hash(row.protocolProfile); hash(c.awardBlock);
      hash(c.fundingTransactionId); index(c.fundingIndex); hash(row.allocationBlock);
      amount(row.allocationDaa); hash(row.recipient); amount(c.serviceSompi);
    }
    requireMatch(offset === data.length);
    return data;
  }

  // The app's existing Keccak-f permutation, with the SHA3-512 rate and
  // suffix used by NativeServiceIncomeV1::id (different from EVM selectors).
  function incomeId(bytes, keccakF) {
    const domain = new TextEncoder().encode('MISAKA/autonomous/native-service-income/v1');
    const size = domain.length + bytes.length;
    const padded = new Uint8Array(Math.ceil((size + 1) / 72) * 72);
    padded.set(domain); padded.set(bytes, domain.length);
    padded[size] = 0x06;
    padded[padded.length - 1] |= 0x80;
    const lanes = new Array(25).fill(0n);
    const words = new DataView(padded.buffer);
    for (let i = 0; i < padded.length; i += 72) {
      for (let j = 0; j < 9; j++) lanes[j] ^= words.getBigUint64(i + j * 8, true);
      keccakF(lanes);
    }
    const out = new DataView(new ArrayBuffer(64));
    for (let i = 0; i < 8; i++) out.setBigUint64(i * 8, lanes[i], true);
    return hex(new Uint8Array(out.buffer));
  }

  function checkDirect(row, query, tip, daa, creditDaa) {
    const spend = row.directSpend;
    if (!query.successor) {
      requireMatch(row.sourceLive === true && spend === null);
      return;
    }
    const offer = spend?.acceptedOffer;
    requireMatch(row.sourceLive === false && spend?.offer === query.successor && offer?.id === query.successor
      && offer.version === 2 && offer.minimalReview === true && offer.class === row.class
      && isHash(spend.job) && offer.job === spend.job && isHash(spend.transactionId)
      && spend.transactionId !== row.transactionId && isIndex(spend.carrierIndex) && spend.carrierIndex > 0
      && spend.changeIndex === 0 && typeof spend.changeLive === 'boolean');
    const carrier = spend.carrierBlock, accepting = spend.acceptingBlock, credit = row.paymentAcceptingBlock;
    const carried = u64(offer.accepted?.daa), accepted = u64(spend.acceptingDaa);
    requireMatch(isHash(carrier) && isHash(accepting) && offer.accepted.block === carrier && credit !== tip
      && ![row.allocationBlock, row.paymentBlock, tip].includes(carrier)
      && ![row.allocationBlock, row.paymentBlock, credit, carrier].includes(accepting)
      && creditDaa <= carried && carried <= accepted && accepted <= daa
      && (carrier !== credit || carried === creditDaa) && (accepting !== tip || accepted === daa));
    const change = u64(spend.changeSompi), fee = u64(spend.feeSompi);
    requireMatch(change > 0n && fee > 0n && change + fee === u64(row.outputSompi));
  }

  function checkPayment(doc, query, tip, daa) {
    const row = doc.state;
    requireMatch(row?.claim === query.claim && row.recipient === query.recipient && isHash(row.class)
      && isHash(row.reservation) && isHash(row.incomeId) && isHash(row.incomeJournalSha256, 64)
      && Array.isArray(row.contributions) && row.contributions.length > 0 && row.contributions.length <= 64);
    const credit = row.paymentAcceptingBlock, creditDaa = u64(row.paymentUtxoDaa);
    const paymentDaa = u64(row.paymentDaa);
    requireMatch(isHash(credit) && row.allocationBlock !== row.paymentBlock
      && ![row.allocationBlock, row.paymentBlock].includes(credit)
      && ![row.allocationBlock, row.paymentBlock].includes(tip)
      && u64(row.allocationDaa) <= paymentDaa && paymentDaa <= creditDaa && creditDaa <= daa
      && (credit !== tip || creditDaa === daa));
    const work = new Set();
    let sum = 0n, previous = '', requested = false;
    for (const c of row.contributions) {
      const share = u64(c.serviceSompi);
      requireMatch(share > 0n && isHash(c.claim) && previous < c.claim && !work.has(c.work));
      work.add(c.work);
      previous = c.claim;
      sum += share;
      if (c.claim === query.claim) {
        requireMatch(['work', 'awardBlock', 'serviceSompi', 'fundingTransactionId', 'fundingIndex'].every(k => c[k] === row[k]));
        requested = true;
      }
    }
    requireMatch(requested && sum === u64(row.outputSompi));
    checkDirect(row, query, tip, daa, creditDaa);
  }

  function describe(doc, network) {
    const row = doc.state;
    const lines = [
      'Node observation · ' + network + ' · selected DAA ' + doc.selectedDaa,
      'This Claim’s service share  ' + row.serviceSompi + ' sompi',
      'One payment output  ' + row.outputSompi + ' sompi · ' + row.contributions.length + ' contribution(s)',
      'The share is included in the output. Count this outpoint only once.',
      'Payment output  ' + row.transactionId + ':' + row.index,
      'Payment output status  ' + (row.sourceLive ? 'unspent at this observation' : 'spent directly by the successor Job')
    ];
    const spend = row.directSpend;
    if (spend) {
      lines.push('', 'Direct successor offer  ' + spend.offer, 'Job  ' + spend.job,
        'Fee from the whole output  ' + spend.feeSompi + ' sompi',
        'Change  ' + spend.changeSompi + ' sompi · ' + (spend.changeLive ? 'unspent' : 'already spent'),
        'Change output  ' + spend.transactionId + ':' + spend.changeIndex, 'Spend accepted at DAA  ' + spend.acceptingDaa,
        'Spend accepting block  ' + spend.acceptingBlock);
    } else lines.push('Successor spending history was not requested.');
    lines.push('', 'Claim  ' + row.claim, 'Recipient payload  ' + row.recipient, 'Class  ' + row.class,
      'Award block  ' + row.awardBlock, 'Allocation block  ' + row.allocationBlock,
      'Coinbase block  ' + row.paymentBlock + ' · DAA ' + row.paymentDaa,
      'Payment accepting block  ' + row.paymentAcceptingBlock + ' · UTXO DAA ' + row.paymentUtxoDaa,
      'Selected block  ' + doc.selectedBlock, 'Native state root  ' + doc.nativePostStateRoot,
      'Genesis  ' + doc.genesis, 'Minimal activation  ' + doc.nativeMinimalActivation,
      'Income ID  ' + row.incomeId, 'Journal SHA-256  ' + row.incomeJournalSha256,
      'Import epoch  ' + doc.importEpoch + ' · publication ' + doc.virtualGeneration,
      '', 'Payment breakdown by Claim');
    for (const c of row.contributions) lines.push(c.claim + '  ' + c.serviceSompi + ' sompi');
    return lines.join('\n');
  }

  async function read(rpc, fields, network, current, keccakF, subtle = root.crypto?.subtle) {
    const query = {};
    for (const name of ['claim', 'recipient', 'successor']) {
      const value = fields[name]?.trim().toLowerCase() || '';
      if (name !== 'successor' || value) requireMatch(isHash(value));
      query[name] = value;
    }
    requireMatch(query.claim !== query.successor);
    if (!current()) return null;
    const info = await rpc('getServerInfo', {});
    if (!current()) return null;
    requireMatch(typeof network === 'string' && network.length > 0 && info?.networkId === network);
    const tip = (await rpc('getSink', {}))?.sink;
    if (!current()) return null;
    requireMatch(isHash(tip));
    const key = [tip, query.claim, query.recipient, ...(query.successor ? ['job', query.successor] : [])].join('/');
    const reply = await rpc('getPalwFenceSchedule', {view, key});
    if (!current()) return null;
    if (reply?.available !== true || reply.found !== true) return unknown;
    const raw = reply.viewJson;
    requireMatch(typeof raw === 'string' && raw.length <= 131072 && new TextEncoder().encode(raw).length <= 131072);
    const doc = JSON.parse(raw);
    const daa = u64(Number.isSafeInteger(reply.nowDaa) ? String(reply.nowDaa) : reply.nowDaa);
    requireMatch(doc?.version === 2 && doc.kind === view && doc.found === true && doc.readOnly === true
      && doc.spendingAuthorized === false && doc.selectedBlock === tip && u64(doc.selectedDaa) === daa
      && isHash(doc.nativePostStateRoot) && isHash(doc.consensusParamsId, 64) && isHash(doc.consensusScheduleId, 64)
      && isHash(doc.nativeMinimalActivation) && doc.nativeMinimalActivation === doc.configuredMinimalActivation);
    u64(doc.importEpoch); u64(doc.virtualGeneration);
    checkPayment(doc, query, tip, daa);
    const bytes = journal(doc);
    requireMatch(incomeId(bytes, keccakF) === doc.state.incomeId && subtle);
    const digest = await subtle.digest('SHA-256', bytes);
    if (!current()) return null;
    requireMatch(hex(new Uint8Array(digest)) === doc.state.incomeJournalSha256);
    const again = await rpc('getPalwFenceSchedule', {view, key});
    if (!current()) return null;
    if (again?.available !== true || again.found !== true || again.viewJson !== raw || again.nowDaa !== reply.nowDaa) {
      return 'Service income unknown. The publication changed. Read the payment again.';
    }
    const after = (await rpc('getSink', {}))?.sink;
    if (!current()) return null;
    if (after !== tip) return 'Service income unknown. The selected block changed. Read the payment again.';
    return describe(doc, network);
  }

  function mount(form, output, rpc, network, track, keccakF) {
    const begin = track(form, output);
    form.addEventListener('submit', async event => {
      event.preventDefault();
      const current = begin();
      output.textContent = 'Reading the selected payment…';
      try {
        const fields = Object.fromEntries(new FormData(form));
        const result = await read(rpc, fields, network, current, keccakF);
        if (current()) output.textContent = result;
      } catch {
        if (current()) output.textContent = unknown;
      }
    });
  }

  if (typeof module !== 'undefined' && module.exports) module.exports = {read, mount};
  else root.MisakaServiceIncome = {mount};
})(globalThis);
