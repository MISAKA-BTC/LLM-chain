// Node 24+ offline only. Arguments: age34 directory, Node SDK binding directory,
// optional --legacy for bindings predating PALW balance metadata (still must pass rollback).
'use strict';
// Chrome serves this same file as its module driver with the mock installed before WASM.
const browser = typeof window !== 'undefined' && typeof document !== 'undefined';
const assert = browser ? Object.assign(ok => { if (!ok) throw new Error('check failed'); }, {
    equal: (a, b) => { if (!Object.is(a, b)) throw new Error('mismatch'); },
    match: (value, pattern) => { if (typeof value !== 'string' || !pattern.test(value)) throw new Error('bad id'); },
}) : require('node:assert/strict');
const delay = ms => new Promise(done => setTimeout(done, ms));
const later = browser ? callback => setTimeout(callback, 0) : setImmediate;
const [root, bindings, flag] = browser ? [] : process.argv.slice(2);
const legacy = flag === '--legacy';
let phase = 'fixtures';
let socket;
let score = 30722;
let mode = 'clear';
let daaEvents = 0;
let sinkReads = 0;
let factsReads = 0;
let subscriptions = 0;
let scans = 0;
let scanSize = 1;
let addressSubscriptions = 0;
let addressRemovals = 0;
let lastMethod;
let timestampReply;
const networkId = 'testnet-12';
const endpoint = 'ws://127.0.0.1:1';
let branch = 0;
const sink = () => branch.toString(16).padStart(8, '0') + score.toString(16).padStart(120, '0');
const key = p => p.transactionId + ':' + p.index;

function fixture() {
    const { readFileSync } = require('node:fs');
    const { resolve } = require('node:path');
    const { createHash } = require('node:crypto');
    assert(root && bindings && (!flag || legacy));
    const hash = bytes => createHash('sha256').update(bytes).digest('hex');
    const manifest = readFileSync(resolve(root, 'sdk.sha256'));
    assert.equal(hash(manifest), '57eae66629f2dae9e8f73c6380926c55260b0f8a04bf8727cd3ce7794ef6c70f');
    const pins = new Map(manifest.toString().trim().split('\n').map(line => {
        const [pin, file] = line.split(/\s+/);
        return [file, pin];
    }));
    const read = name => {
        const data = readFileSync(resolve(root, name));
        assert.equal(hash(data), pins.get(name));
        return JSON.parse(data);
    };
    const inputs = read('d/inputs.json');
    const history = read('sdk-check.json').rows;
    assert.equal(inputs.length, 3);
    assert.equal(new Set(inputs.map(row => key(row.outpoint))).size, 3);
    inputs.forEach(({outpoint, utxoEntry}, i) => {
        assert.equal(utxoEntry.isCoinbase, false);
        assert.equal(utxoEntry.blockDaaScore, 30623);
        assert.equal(history[i].outpoint, key(outpoint));
        assert.equal(history[i].amount, utxoEntry.amount);
        const prior = read('d/' + i + '.json').rows.find(row => row.age === 99);
        assert.deepEqual(prior.view.balance, ['0', String(utxoEntry.amount), '0']);
        assert(prior.steps.some(({next, view}) => next === 99 && view.m === 1 && view.balance[0] === String(utxoEntry.amount)));
    });
    return inputs;
}

function response(method, params, inputs) {
    switch (method) {
        case 'getServerInfo':
            return {rpcApiVersion: 1, rpcApiRevision: 0, serverVersion: '1.1.0', networkId,
                isSynced: true, hasUtxoIndex: true, virtualDaaScore: score};
        case 'subscribe':
            if (params.UtxosChanged) addressSubscriptions++;
            return {id: ++subscriptions};
        case 'unsubscribe':
            assert.equal(scanSize, 2);
            assert(params.UtxosChanged);
            addressRemovals++;
            return {};
        case 'getUtxosByAddresses': {
            const entries = inputs.filter(row => params.addresses.includes(row.address));
            assert.equal(entries.length, scanSize);
            assert.equal(params.addresses.length, 1);
            scans++;
            return {entries};
        }
        case 'getDaaScoreTimestampEstimate':
            if (timestampReply) return {timestamps: timestampReply(params.daaScores)};
            return {timestamps: params.daaScores.map(s => 1700000000000 + s)};
        case 'getSink':
            sinkReads++;
            return {sink: sink()};
        case 'getPalwProducerFacts':
            assert.equal(params.classId, '');
            assert.equal(params.withBond, false);
            factsReads++;
            return {
                available: mode !== 'unknown', chainPoint: sink(), daaScore: score,
                lockedBondOutpoints: mode === 'reserved' || mode === 'exclusive' ? inputs.map(row => key(row.outpoint)) : [],
                // Keep the old response shape in all other modes.
                ...(mode === 'exclusive' ? {exclusiveFeeOutpoints: inputs.map(row => key(row.outpoint))} : {}),
                classId: '', artifactRoot: '', classTarget: '0', pwu: 0, isBaseClass: false,
                minTraceRetentionDaa: 0, epochIndex: 0, epochBudgetBlocks: 0, epochProducedBlocks: 0,
                bondKnown: false, bondRegisteredPubkey: '', bondOperatorId: '', bondCollateral: 0,
                bondReservedExposure: '0', bondExposureCeiling: '0', bondClaimExposure: '0',
                notReadyReason: '', fpCertified: false, fpQuantaPerCanonicalJob: 0,
                fpMaxQuantaPerReceipt: 0, fpDecodeRulesArmed: false, palwRetentionDir: '',
                panelDaArmed: false, promptIdsMerkle: false, fpDecodeConstraintArmed: false,
                classPromptIdsMerkle: false, bondCommitted: '0', bondProducerFloorShortfall: 0,
                bondAccuserExposure: '0'
            };
        case 'getDnsConfirmation':
            return {
                available: false, blockHash: '', workDepth: '0', requiredWorkDepth: '0', stakeDepth: '0',
                requiredStakeDepth: '0', powConfirmed: false, dnsConfirmed: false, rolloutStage: 0,
                expectedDnsConfirmationSeconds: 0, workReorgRiskUpperBound: '', stakeReorgRiskUpperBound: '',
                dnsReorgRiskConservativeBound: '', note: '', health: 0, lastDnsConfirmedAnchor: '',
                lastDnsConfirmedAnchorDaaScore: 0, blockFound: false, blockIsDnsFinal: false,
                blockIsConfirmedAnchor: false, blockDaaScore: 0, vltState: '', vltShadowActive: false,
                vltWeightFenceReached: false, vltFinalityActive: false, vltTotalWeight: '0',
                vltQuorumWeight: '0', vltSnapshotEpoch: 0, vltSnapshotRoot: '', vltGaugesDaaScore: 0
            };
        default:
            throw new Error('unexpected RPC');
    }
}

function installTransport(inputs) {
    // No server, resolver or fallback socket. Fail closed if a binding bypasses the shim.
    if (!browser) {
        require('node:net').Socket.prototype.connect = globalThis.fetch = () => { throw new Error('network disabled'); };
    }
    class Replay extends EventTarget {
        static CONNECTING = 0;
        static OPEN = 1;
        static CLOSING = 2;
        static CLOSED = 3;
        readyState = Replay.CONNECTING;
        constructor(url) {
            super();
            assert.equal(new URL(url).origin, endpoint);
            assert(!socket);
            this.url = url;
            socket = this;
            later(() => {
                this.readyState = Replay.OPEN;
                this.emit('open');
            });
        }
        emit(type, data) {
            const event = type === 'message' ? new MessageEvent(type, {data}) : new Event(type);
            this.dispatchEvent(event);
            this['on' + type]?.(event);
        }
        send(frame) {
            const raw = typeof frame === 'string' ? frame : new TextDecoder().decode(frame);
            // Echo the wire ID without passing a potentially 64-bit number through Number.
            const request = JSON.parse(raw, (name, value, ctx) => name === 'id' ? ctx.source : value);
            lastMethod = request.method;
            assert.match(request.id, /^\d+$/);
            const params = response(request.method, request.params, inputs);
            const body = JSON.stringify({method: request.method, params});
            const reply = '{"id":' + request.id + ',' + body.slice(1);
            later(() => this.emit('message', reply));
        }
        close() {
            this.readyState = Replay.CLOSED;
            this.emit('close');
        }
    }
    Object.defineProperty(globalThis, 'WebSocket', {value: Replay, configurable: false, writable: false});
}

async function until(ready) {
    const end = Date.now() + 3500;
    while (!ready()) {
        if (Date.now() > end) throw new Error('transition timed out');
        await delay(10);
    }
}

function check(ctx, input, age) {
    // Inspect the pending index before a balance getter can reconcile it.
    const pending = ctx.getPending();
    assert.equal(pending.length, Number(age < 100));
    const b = ctx.balance;
    assert(ctx.isActive && b);
    const amount = BigInt(input.utxoEntry.amount);
    const mature = age >= 100;
    const visible = mature && mode === 'clear';
    if (legacy) {
        assert(!('palwLocksKnown' in b), 'legacy mode requires pre-lock bindings');
    } else {
        assert.equal(b.palwLocksKnown, mode !== 'unknown');
        assert.equal(b.matureTotal, mature ? amount : 0n);
        assert.equal(b.matureRestricted, mode === 'unknown' ? undefined : mode === 'reserved' && mature ? amount : 0n);
    }
    assert.equal(b.pending, mature ? 0n : amount);
    assert.equal(b.mature, visible ? amount : 0n);
    assert.equal(b.outgoing, 0n);
    assert.equal(ctx.matureLength, Number(visible));
    const selected = ctx.getMatureRange(0, legacy ? ctx.matureLength : 1);
    assert.equal(selected.length, Number(visible));
    for (const row of [...pending, ...selected]) {
        assert.equal(key(row.outpoint), key(input.outpoint));
        assert.equal(BigInt(row.amount), amount);
        assert.equal(BigInt(row.blockDaaScore), 30623n);
        assert.equal(row.isCoinbase, false);
    }
}

async function connect(inputs, initialScore, onEvent = () => {}, entriesPerScan = 1, timestamps = undefined) {
    timestampReply = timestamps;
    score = initialScore;
    scanSize = entriesPerScan;
    phase = 'load';
    installTransport(inputs);
    const api = browser ? await import('./kaspa.js') : require(require('node:path').resolve(bindings, 'kaspa.js'));
    if (browser) await api.default();
    if (!browser && !legacy && require.main === module) {
        const fs = require('node:fs');
        const tmp = fs.mkdtempSync(require('node:path').join(require('node:os').tmpdir(), 'wallet-delivery-'));
        process.once('exit', () => fs.rmSync(tmp, {recursive: true, force: true}));
        api.setDefaultStorageFolder(tmp);
    }
    const rpc = new api.RpcClient({url: endpoint, networkId, encoding: api.Encoding.SerdeJson});
    const processor = new api.UtxoProcessor({networkId, rpc});
    const accounts = Array.from({length: inputs.length / scanSize}, () => new api.UtxoContext({processor}));
    let connected = false;
    processor.addEventListener(event => {
        if (event.type === 'connect') connected = true;
        if (event.type === 'daa-score-change') daaEvents++;
        onEvent(event);
    });
    phase = 'connect';
    await processor.start();
    await rpc.connect({strategy: api.ConnectStrategy.Fallback, url: endpoint, timeoutDuration: 3000});
    await until(() => connected);
    return {processor, accounts, api, rpc};
}

function counters() {
    return {daaEvents, scans, addressSubscriptions, addressRemovals, factsReads, sinkReads};
}

async function advance(next) {
    const previous = {daaEvents, sinkReads, factsReads};
    score = next;
    const update = {VirtualDaaScoreChanged: {virtualDaaScore: score}};
    socket.emit('message', JSON.stringify({method: 'virtualDaaScoreChangedNotification', params: update}));
    await until(() => daaEvents > previous.daaEvents && (legacy ||
        (factsReads > previous.factsReads && sinkReads >= previous.sinkReads + 2)));
    return previous;
}

// Drive the wallet iterator, not an exported array of previously mature coins.
// The destination and change both belong to the fixture. No signer or submission.
function payment(api, ctx, input) {
    const address = new api.Address(input.address);
    return {entries: ctx, networkId, outputs: [{address, amount: 100_000_000n}],
        changeAddress: address, priorityFee: 0n};
}

async function refused(action, expected) {
    try {
        await action();
    } catch (error) {
        assert.equal(error, expected);
        return;
    }
    throw new Error('unavailable input did not prevent generation');
}

async function checkGeneration(api, ctx, input, age, previousGenerator) {
    const params = payment(api, ctx, input);
    if (previousGenerator) {
        // A previously valid iterator must read the new maturity and lock state.
        assert(age === 99 || mode !== 'clear');
        if (mode === 'unknown') {
            // Refresh fails before advancing the iterator. A retry must re-read the node.
            for (let i = 0; i < 2; i++)
                await refused(() => previousGenerator.next(), 'PALW collateral status is unavailable for the selected ledger');
        } else {
            await refused(() => previousGenerator.next(), 'Insufficient funds');
            await refused(() => previousGenerator.next(), 'generator failed; create a new generator');
        }
    }
    if (age < 100 || mode !== 'clear') {
        const reason = mode === 'unknown'
            ? 'PALW collateral status is unavailable for the selected ledger' : 'Insufficient funds';
        await refused(() => api.estimateTransactions(params), reason);
        await refused(() => api.createTransactions(params), reason);
        await refused(() => new api.Generator(params).next(), reason);
    } else {
        const estimate = await api.estimateTransactions(params);
        const batch = await api.createTransactions(params);
        assert.equal(estimate.transactions, 1);
        assert.equal(batch.transactions.length, 1);
        const generator = new api.Generator(params);
        for (const pending of [batch.transactions[0], await generator.next()]) {
            assert.equal(pending.id, batch.transactions[0].id);
            assert.equal(pending.minimumSignatures, 1);
            assert.equal(pending.aggregateInputAmount, BigInt(input.utxoEntry.amount));
            assert.equal(pending.aggregateOutputAmount, params.outputs[0].amount + pending.changeAmount);
            assert.equal(pending.aggregateInputAmount, pending.aggregateOutputAmount + pending.feeAmount);
            assert.equal(pending.feeAmount, estimate.fees);
            assert.equal(pending.mass, estimate.mass);
            assert(pending.feeAmount > 0n && pending.mass > 0n);
            const tx = pending.transaction;
            assert.equal(tx.inputs.length, 1);
            const spent = tx.inputs[0];
            assert.equal(key(spent.previousOutpoint), key(input.outpoint));
            assert.equal(spent.signatureScript?.length ?? 0, 0);
            assert.equal(spent.sigOpCount, 1);
            const outputs = tx.outputs;
            assert.equal(outputs.length, 2);
            assert.equal(outputs[0].value, params.outputs[0].amount);
            assert.equal(outputs[1].value, pending.changeAmount);
            for (const output of outputs) {
                assert.equal(api.addressFromScriptPublicKey(output.scriptPublicKey, networkId)?.toString(), input.address);
            }
        }
        assert.equal(await generator.next(), null);
    }
    // Planning alone must not reserve, debit, or reclassify the input.
    check(ctx, input, age);
}

async function checkExternalDelivery(ctx) {
    const invalid = 'invalid market subject or pinned contract';
    const id = '1'.repeat(128);
    await refused(() => ctx.rememberExternalDelivery(id, id, id, id, '{}'), invalid);
    await refused(() => ctx.readExternalDelivery(id, id, id, id, 'wallet-market-v1:' + '1'.repeat(64)), invalid);
    await refused(() => ctx.readExternalDelivery(id, id, id, id, 'wallet-external-delivery-v1:' + 'A'.repeat(64)), invalid);
    if (browser) return;
    // Independent V1 Borsh fixture, using only the Node runner's temporary storage.
    const hash = i => Buffer.alloc(64, i).toString('hex');
    const [network, genesis, owner, asset, destination, source, policy] = [1, 2, 3, 4, 5, 6, 7].map(hash);
    const amount = '9007199254740993', nonce = '18446744073709551615';
    const quantity = Buffer.alloc(16);
    quantity.writeBigUInt64LE(BigInt(amount));
    const sequence = Buffer.alloc(8);
    sequence.writeBigUInt64LE(BigInt(nonce));
    const request = require('node:crypto').createHash('blake2b512').update('MISAKA/market/external/request/v1')
        .update(network + genesis + owner + asset, 'hex').update(quantity).update(destination, 'hex')
        .update(sequence).update(source + policy, 'hex').digest('hex');
    const scope = [genesis, policy, source, request];
    const record = {
        kind: 'recorded-external-delivery-v1', readOnly: true, resendAuthorized: false,
        genesis, policy, source, request, safetyStop: false, status: 'awaiting-provider-lookup',
        currentFulfillment: null, recordedReceipt: null,
        reservation: {network, owner, asset, destination, amount, nonce, protectedBlock: hash(8), protectedRoot: hash(9)},
        journalEvidence: {stopRequest: null, handoff: 'provider-outcome-unknown', resumeCondition: 'lookup-original-request',
            frontier: {block: hash(8), root: hash(9)}, originalAcceptance: {
                source: {block: hash(10), transaction: hash(11)}, intent: {block: hash(12), transaction: hash(13)}
            }}
    };
    const pending = JSON.stringify(record);
    const first = await ctx.rememberExternalDelivery(...scope, pending);
    assert.match(first, /^wallet-external-delivery-v1:[0-9a-f]{64}$/);
    record.recordedReceipt = {request, externalReference: hash(14)};
    record.status = record.journalEvidence.handoff = 'receipt-recorded';
    record.journalEvidence.resumeCondition = 'recheck-recorded-receipt';
    const received = JSON.stringify(record);
    const second = await ctx.rememberExternalDelivery(...scope, received);
    assert(first !== second);
    assert.equal(await ctx.readExternalDelivery(...scope, first), pending);
    assert.equal(await ctx.readExternalDelivery(...scope, second), received);
    await refused(() => ctx.readExternalDelivery(genesis, policy, hash(15), request, second),
        'external delivery belongs to another genesis, policy, source or request');
    const delta = JSON.parse(await ctx.compareExternalDelivery(...scope, first, second));
    assert.equal(delta.recordedReceipt, 'right-only');
    assert.equal(delta.currentFulfillment, null);
    assert.equal(delta.chronology, null);
    assert.equal(delta.resendAuthorized, false);
    assert.equal(delta.resumeCondition, 'recheck-recorded-receipt');
    assert.equal(JSON.parse(await ctx.compareExternalDelivery(...scope, second, first)).recordedReceipt, 'left-only');
    await refused(() => ctx.compareExternalDelivery(...scope, first, first + '0'), invalid);
    record.currentFulfillment = true;
    await refused(() => ctx.rememberExternalDelivery(...scope, JSON.stringify(record)), invalid);
    assert.equal(await ctx.readExternalDelivery(...scope, first), pending);
}

async function checkSameTipReservation(api, rpc, ctx, input) {
    const params = payment(api, ctx, input);
    const pending = await new api.Generator(params).next();
    assert(Array.isArray(await ctx.pendingPaymentIds()));
    // Invalid owner/profile inputs fail locally. No signing or dispatch.
    assert.equal(typeof pending.signMlDsa87Checked, 'function');
    const id = '1'.repeat(128);
    assert.equal(typeof rpc.getMoe3OwnerBook, 'function');
    for (const owner of ['0'.repeat(128), 'A'.repeat(128), id + '/']) {
        let diagnostic;
        try { await rpc.getMoe3OwnerBook(id, id, owner); }
        catch (err) { diagnostic = JSON.parse(String(err)).misakaRpcErrorV1; }
        assert(diagnostic && JSON.stringify(diagnostic).includes('invalid market network or book identifier'));
    }
    await refused(() => ctx.observeMoe3Position(id, id, id, undefined, id + ':00'), 'invalid market subject or pinned contract');
    await refused(() => ctx.observeMoe3ActionReceipt(id, '{}'), 'invalid market subject or pinned contract');
    await refused(() => ctx.observeMarketPayoutReceipt(id, '{}'), 'invalid market subject or pinned contract');
    await checkExternalDelivery(ctx);
    const badPin = 'invalid market subject or pinned contract';
    await refused(() => ctx.rememberMoe3ActionReceipt(id, '{}'), badPin);
    // An ordered reply or a digest without the trusted local pin cannot
    // create a saved handle or supply a target from another transaction.
    for (const raw of [
        JSON.stringify({kind:'moe3-action-acceptance-v2', orderedWriters:[], transaction:id}),
        JSON.stringify({kind:'moe3-action-checkpoint-v2', orderedDigest:id}),
        JSON.stringify({kind:'moe3-action-acceptance-v3', orderedWriters:[{transaction:id,applied:null}]}),
        JSON.stringify({kind:'moe3-action-checkpoint-v4', orderedDigest:id}),
        JSON.stringify({kind:'moe3-action-acceptance-v4', orderedWriters:[{transaction:id,applied:false,refundRecord:{}}]}),
        JSON.stringify({kind:'moe3-action-checkpoint-v5', orderedDigest:id}),
        JSON.stringify({kind:'moe3-action-acceptance-v5', orderedWriters:[{transaction:id,applied:false,windowRecord:{}}]}),
        JSON.stringify({kind:'moe3-action-checkpoint-v6', orderedDigest:id}),
        JSON.stringify({kind:'moe3-funded-refund-v1', fundedRefund:{transaction:id, sompi:'100'}}),
        JSON.stringify({kind:'moe3-refund-payment-v1', status:'credited', credit:{transactionId:id, index:0}}),
    ]) {
        await refused(() => ctx.rememberMoe3ActionReceipt(id, raw), badPin);
        await refused(() => ctx.observeMoe3ActionReceipt(id, raw), badPin);
    }
    await refused(() => ctx.rememberMarketPayoutReceipt(id, '{}'), badPin);
    assert.equal(typeof ctx.rememberMoe3OrderUpdate, 'function');
    // Neither a displayed cancellation nor an edited local marker may be
    // promoted to a trusted original by the direct or saved-handle path.
    const orderContract = JSON.stringify({
        kind:'moe3-order-contract-v1', network:networkId, genesis:id,
        consensusParamsId:'2'.repeat(64), consensusScheduleId:'3'.repeat(64), profileId:'4'.repeat(128),
        activationDaa:'10', burnOnly:true, bookJson:JSON.stringify({
            activation_daa:10, max_step_ms:500, lot_atoms:1, max_tick:150, max_orders:8, max_lots:50,
            mdc:null, listing:{reference:100, low:95, high:105, max_matches:4},
        }),
    });
    const edited = JSON.stringify({kind:'moe3-cancellation-checkpoint-v1', link:{orderId:id}, cursor:null, check:id});
    let localError;
    try { await rpc.getMoe3OrderUpdate(orderContract, id, undefined, edited); }
    catch (err) { localError = JSON.parse(String(err)).misakaRpcErrorV1; }
    assert(localError && JSON.stringify(localError).includes('invalid local signed cancellation checkpoint'));
    for (const read of [
        () => ctx.rememberMoe3OrderUpdate(orderContract, id, undefined, edited),
        () => ctx.observeMoe3OrderUpdate(orderContract, id, undefined, edited),
    ]) {
        let rejected = false;
        try { await read(); } catch (_) { rejected = true; }
        assert(rejected);
    }
    // A replacement must name another original even before opening storage.
    await refused(() => ctx.rememberMoe3OrderUpdate('{}', id, id, '{}'), badPin);
    await refused(() => ctx.observeMoe3OrderUpdate('{}', id, id, undefined), badPin);
    for (const tail of ['../', 'A'.repeat(64), '1'.repeat(63), '0'.repeat(64) + '/']) {
        const reference = 'wallet-market-v1:' + tail;
        await refused(() => ctx.observeMoe3ActionReceipt(id, reference), badPin);
        await refused(() => ctx.observeMarketPayoutReceipt(id, reference), badPin);
        await refused(() => ctx.observeMoe3OrderUpdate('{}', id, undefined, reference), badPin);
    }
    // A well-formed but absent handle must not fall back to a peer receipt.
    const absent = 'wallet-market-v1:' + '0'.repeat(64);
    const missing = 'missing or damaged local market checkpoint';
    await refused(() => ctx.observeMoe3ActionReceipt(id, absent), missing);
    await refused(() => ctx.observeMarketPayoutReceipt(id, absent), missing);
    await refused(() => ctx.observeMoe3OrderUpdate('{}', id, undefined, absent), missing);
    await refused(() => ctx.observeMoe3MarketCapacity('{}', id, '18446744073709551615'), 'invalid market subject or pinned contract');
    assert.equal(typeof ctx.observeMoe3OrderUpdate, 'function');
    await refused(() => ctx.observeModelDisplay('1'.repeat(128), 'A'.repeat(128)), 'invalid display identifier');
    await refused(() => ctx.observePqAccount('{}', '2'.repeat(128)), 'invalid or unapproved PQ account read contract');
    await refused(() => ctx.observePqAccount('{}', '2'.repeat(64)), 'invalid or unapproved PQ account read contract');
    await refused(() => ctx.observePqAccountAt('{}', id, '2'.repeat(64)), 'invalid or unapproved PQ account read contract');
    const badProfile = 'invalid or unapproved PQ account read contract';
    const badAccount = 'invalid PQ account checkpoint or trusted profile';
    const pqContract = JSON.stringify({
        view: 'paid-native-pq-account-v1', network: networkId, genesis: id,
        consensusParamsId: '2'.repeat(64), consensusScheduleId: '3'.repeat(64),
        owner: id, activationDaa: '100', legacyReserved: false, falcon: null
    });
    const missingPq = 'wallet-pq-observation-v1:' + '0'.repeat(64);
    await refused(() => ctx.rememberPqAccount('{}', id), badProfile);
    // A requested acceptance is a full block id within the pinned owner
    // profile. Never substitute the current tip or a market receipt.
    for (const block of ['0'.repeat(128), '2'.repeat(64), 'z'.repeat(128)]) {
        await refused(() => ctx.rememberPqAccountAt(pqContract, id, block), badProfile);
        await refused(() => ctx.recheckPqAccountAt(pqContract, id, missingPq, block), badProfile);
    }
    await refused(() => ctx.rememberPqAccountAt(pqContract, '2'.repeat(128), id), badProfile);
    await refused(() => ctx.recheckPqAccountAt(pqContract, id, absent, id), badAccount);
    await refused(() => ctx.recheckPqAccountAt(pqContract, id, missingPq, id), missing);
    await refused(() => ctx.readSavedPqAccount(pqContract, '2'.repeat(128), missingPq), badProfile);
    await refused(() => ctx.readSavedPqAccount(pqContract, id, absent), badAccount);
    await refused(() => ctx.readSavedPqAccount(pqContract, id, missingPq), missing);
    await refused(() => ctx.recheckPqAccount(pqContract, id, missingPq), missing);
    await refused(() => ctx.recheckPqAccount(pqContract, id, 'wallet-pq-observation-v1:' + 'A'.repeat(64)), badAccount);
    const beforeRecovery = factsReads;
    const backup = pending.serializeToSafeJSON();
    await refused(() => ctx.recoverSignedPayment(pending.id, backup, '0'.repeat(64)), 'invalid local signed payment backup');
    const digest = Array.from(new Uint8Array(await globalThis.crypto.subtle.digest('SHA-256', new TextEncoder().encode(backup))))
        .map(b => b.toString(16).padStart(2, '0')).join('');
    await refused(() => ctx.recoverSignedPayment(pending.id, backup, digest), 'missing payment signing intent');
    assert.equal(factsReads, beforeRecovery);
    await refused(() => ctx.resumeSignedPayment(pending.id, 'bad', 1n), 'invalid signed payment review');
    await refused(() => ctx.resumeSignedPayment(pending.id, '0'.repeat(64), -1n), 'invalid maximum payment fee');
    const view = sink();
    const reads = factsReads;
    const expected = 'transaction input (' + input.outpoint.transactionId + ', ' + input.outpoint.index
        + ') is locked by PALW or reserved by the node';
    // No notification, no signer and no actual submission. Both operations
    // must stop at the remote input check even with a prepared transaction.
    mode = 'exclusive';
    try {
        await refused(() => pending.signChecked(rpc, []), expected);
        await refused(() => pending.submit(rpc), expected);
        assert(factsReads >= reads + 2);
        assert.equal(pending.transaction.inputs[0].signatureScript?.length ?? 0, 0);
    } finally {
        mode = 'clear';
    }
    const next = await new api.Generator(params).next();
    assert.equal(next.id, pending.id);
    assert.equal(sink(), view);
}

async function run() {
    const inputs = browser ? await (await fetch('./cases.json')).json() : fixture();
    assert.equal(inputs.length, 3);
    assert.equal(new Set(inputs.map(row => key(row.outpoint))).size, 3);
    const {accounts, api, rpc} = await connect(inputs, score);
    phase = 'initial-99';
    for (const [i, context] of accounts.entries()) {
        await context.trackAddresses([inputs[i].address], BigInt(score));
        check(context, inputs[i], 99);
    }
    assert.equal(scans, 3);
    const modes = legacy ? ['clear'] : ['clear', 'unknown', 'reserved', 'clear'];
    const transitions = modes.flatMap(state => [100, 100, 99, 99, 100, 100, 99].map(age => [state, age]));
    if (!legacy) {
        // Keep age 100 while the selected branch changes under a prepared generator.
        transitions.push(['clear', 100], ['unknown', 100], ['clear', 100],
            ['reserved', 100], ['clear', 100], ['clear', 99]);
    }
    let checkedReservation = false;
    let invalidated = 0;
    for (const [state, age] of transitions) {
        const stale = !legacy && mode === 'clear' && score === 30723 && (age < 100 || state !== 'clear')
            ? accounts.map((ctx, i) => new api.Generator(payment(api, ctx, inputs[i]))) : [];
        if (state !== mode) branch++;
        mode = state;
        phase = mode + '-' + age;
        const previous = await advance(30623 + age);
        // The DAA event precedes pending promotion and asynchronous lock refresh.
        // Require the complete view, then repeat after another turn to catch double credit.
        let failed = [];
        await until(() => {
            failed = [];
            accounts.forEach((ctx, i) => {
                try { check(ctx, inputs[i], age); } catch (err) { failed.push(err); }
            });
            return !failed.length;
        }).catch(() => {
            phase += '-mismatches-' + failed.length;
            throw failed[0];
        });
        await delay(25);
        accounts.forEach((ctx, i) => check(ctx, inputs[i], age));
        if (!legacy) {
            for (const [i, ctx] of accounts.entries()) {
                await checkGeneration(api, ctx, inputs[i], age, stale[i]);
                if (!checkedReservation && mode === 'clear' && age === 100) {
                    await checkSameTipReservation(api, rpc, ctx, inputs[i]);
                    checkedReservation = true;
                }
            }
        }
        assert.equal(daaEvents, previous.daaEvents + 1);
        assert.equal(scans, 3);
        invalidated += stale.length;
    }
    assert.equal(checkedReservation, !legacy);
    assert.equal(invalidated, legacy ? 0 : 21);
    return {outputs: inputs.length, notifications: daaEvents, factsReads, modes, legacy, invalidated};
}

function fail(error) {
    console.error(JSON.stringify({phase, lastMethod, daaEvents, sinkReads, factsReads,
        failure: error?.code || error?.name || 'binding error', line: error?.stack?.match(/t12-wallet-rollback\.cjs:(\d+)/)?.[1]}));
    process.exit(1);
}
if (!browser && require.main !== module) {
    module.exports = {connect, advance, counters, until, delay, key};
} else if (!browser) {
    process.on('uncaughtException', fail);
    process.on('unhandledRejection', fail);
    setTimeout(() => fail(new Error('deadline')), 25000);
    run().then(summary => { console.log(JSON.stringify(summary)); process.exit(0); }, fail);
} else {
    const result = document.getElementById('result');
    let finished = false;
    function finish(status) {
        if (finished) return;
        finished = true;
        result.textContent = status;
        void fetch('./finish').catch(() => {});
    }
    function reject(error) {
        const stage = error instanceof EvalError ? 'dynamic-code' :
            error instanceof WebAssembly.RuntimeError ? 'trap' : phase;
        finish('fail:' + stage);
    }
    addEventListener('error', event => reject(event.error));
    addEventListener('unhandledrejection', event => reject(event.reason));
    setTimeout(() => finish('fail:timeout'), 25000);
    run().then(async summary => {
        assert.equal(summary.notifications, 34);
        assert.equal(summary.outputs, 3);
        assert(summary.factsReads >= 35);
        await delay(0);
        finish('pass:3:34:21');
    }).catch(reject);
}
