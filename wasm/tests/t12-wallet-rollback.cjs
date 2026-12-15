// Node 24+ offline only. Arguments: age34 directory, Node SDK binding directory,
// optional --legacy for bindings predating PALW balance metadata (still must pass rollback).
'use strict';
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { resolve } = require('node:path');
const { createHash } = require('node:crypto');
const { setTimeout: delay } = require('node:timers/promises');

const [root, bindings, flag] = process.argv.slice(2);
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
let lastMethod;
const networkId = 'testnet-12';
const endpoint = 'ws://127.0.0.1:1';
const sink = () => score.toString(16).padStart(128, '0');
const key = p => p.transactionId + ':' + p.index;

function fixture() {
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
            return {id: ++subscriptions};
        case 'getUtxosByAddresses': {
            const entries = inputs.filter(row => params.addresses.includes(row.address));
            assert.equal(entries.length, 1);
            assert.equal(params.addresses.length, 1);
            scans++;
            return {entries};
        }
        case 'getDaaScoreTimestampEstimate':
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
                lockedBondOutpoints: mode === 'reserved' ? inputs.map(row => key(row.outpoint)) : [],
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
    require('node:net').Socket.prototype.connect = globalThis.fetch = () => { throw new Error('network disabled'); };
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
            setImmediate(() => {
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
            const raw = typeof frame === 'string' ? frame : Buffer.from(frame).toString();
            // Echo the wire ID without passing a potentially 64-bit number through Number.
            const request = JSON.parse(raw, (name, value, ctx) => name === 'id' ? ctx.source : value);
            lastMethod = request.method;
            assert.match(request.id, /^\d+$/);
            const params = response(request.method, request.params, inputs);
            const body = JSON.stringify({method: request.method, params});
            const reply = '{"id":' + request.id + ',' + body.slice(1);
            setImmediate(() => this.emit('message', reply));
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

async function run() {
    const inputs = fixture();
    phase = 'load';
    installTransport(inputs);
    const api = require(resolve(bindings, 'kaspa.js'));
    const rpc = new api.RpcClient({url: endpoint, networkId, encoding: api.Encoding.SerdeJson});
    const processor = new api.UtxoProcessor({networkId, rpc});
    const accounts = inputs.map(() => new api.UtxoContext({processor}));
    let connected = false;
    processor.addEventListener(event => {
        if (event.type === 'connect') connected = true;
        if (event.type === 'daa-score-change') daaEvents++;
    });
    phase = 'connect';
    await processor.start();
    await rpc.connect({strategy: api.ConnectStrategy.Fallback, url: endpoint, timeoutDuration: 3000});
    await until(() => connected);
    phase = 'initial-99';
    for (const [i, context] of accounts.entries()) {
        await context.trackAddresses([inputs[i].address], BigInt(score));
        check(context, inputs[i], 99);
    }
    assert.equal(scans, 3);
    const modes = legacy ? ['clear'] : ['clear', 'unknown', 'reserved', 'clear'];
    for (const state of modes) {
        mode = state;
        for (const age of [100, 100, 99, 99, 100, 100, 99]) {
            phase = mode + '-' + age;
            const previous = {daaEvents, sinkReads, factsReads};
            score = 30623 + age;
            const update = {VirtualDaaScoreChanged: {virtualDaaScore: score}};
            socket.emit('message', JSON.stringify({method: 'virtualDaaScoreChangedNotification', params: update}));
            await until(() => daaEvents > previous.daaEvents && (legacy ||
                (factsReads > previous.factsReads && sinkReads >= previous.sinkReads + 2)));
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
            assert.equal(daaEvents, previous.daaEvents + 1);
            assert.equal(scans, 3);
        }
    }
    return {outputs: inputs.length, notifications: daaEvents, factsReads, modes, legacy};
}

function fail(error) {
    console.error(JSON.stringify({phase, lastMethod, daaEvents, sinkReads, factsReads,
        failure: error?.code || error?.name || 'binding error', line: error?.stack?.match(/t12-wallet-rollback\.cjs:(\d+)/)?.[1]}));
    process.exit(1);
}
process.on('uncaughtException', fail);
process.on('unhandledRejection', fail);
setTimeout(() => fail(new Error('deadline')), 25000);
run().then(summary => { console.log(JSON.stringify(summary)); process.exit(0); }, fail);
