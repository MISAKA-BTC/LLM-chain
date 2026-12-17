// T12-WALLET-016. Node 24+; arguments: parent of epoch37 and epoch35, Node SDK directory.
// The forward SDK totals are public. The reverse direction and address re-subscription
// are in-memory RPC replays of just the two boundary coins, not live chain events.
'use strict';
const assert = require('node:assert/strict');
const {createHash} = require('node:crypto');
const {readFileSync} = require('node:fs');
const {resolve} = require('node:path');
const {connect, advance, counters, until, delay, key} = require('./t12-wallet-rollback.cjs');

const born = 30143;
const total = 1343768n;
let stage = 'inputs';

function fixture(root) {
    const hash = raw => createHash('sha256').update(raw).digest('hex');
    const manifest = readFileSync(resolve(root, 'epoch37/inputs.sha256'));
    assert.equal(hash(manifest), '4cacdeb7924c70e83457f1d21520abfecf1978e9268dcc227a8d927d38d47a26');
    const pins = new Map(manifest.toString().trim().split('\n').map(line => {
        const [pin, file] = line.split(/\s+/);
        return [file, pin];
    }));
    function pinned(file, pin) {
        const bytes = readFileSync(resolve(root, file));
        assert.equal(hash(bytes), pin);
        return JSON.parse(bytes);
    }
    const read = file => pinned('epoch37/' + file, pins.get(file));
    const outputs = pinned('epoch35/individual-1797376037.json',
        'b85cc773a6c0b4675e009bd4b1b468a5d5f0c2b31baa9d9c6386aaf0ae7c2f42').rows;
    const {matched, amountDelta} = read('at501-verified.json');
    const baseline = matched[499];
    const origins = read('origin.json');
    const tx = origins.a.origin.transactions[0];
    const scriptPublicKey = tx.outputs[0].scriptPublicKey;
    const address = tx.outputs[0].verboseData.scriptPublicKeyAddress;
    const inputs = baseline.boundary.map(([transactionId, index, amount, blockDaaScore, isCoinbase]) => {
        const outpoint = {transactionId, index};
        const matches = outputs.filter(o => o.outpoint === key(outpoint));
        assert.equal(matches.length, 1);
        const row = matches[0];
        assert(row.present && row.isCoinbase && isCoinbase);
        assert.equal(row.scriptVersion, 0);
        assert.equal('0000' + row.scriptHex, scriptPublicKey);
        assert.equal(row.amount, amount);
        assert.equal(row.blockDaaScore, born);
        assert.equal(blockDaaScore, born);
        assert.equal(index, 0);
        return {address, outpoint, utxoEntry: {amount, blockDaaScore, isCoinbase, scriptPublicKey}};
    });
    assert.deepEqual(inputs.map(x => x.utxoEntry.amount), [692854, 650914]);
    assert.equal(new Set(inputs.map(x => key(x.outpoint))).size, 2);
    assert.deepEqual(amountDelta, [0, Number(total), -Number(total)]);
    for (const label of 'abcd') {
        const {origin, accepted} = origins[label];
        assert.equal(origin.header.daaScore, born - 1);
        assert.equal(accepted.header.daaScore, born);
        assert.equal(accepted.verboseData.selectedParentHash, origin.header.hash);
        assert.equal(origin.transactions[0].verboseData.transactionId, inputs[0].outpoint.transactionId);
        assert.equal(origin.transactions[0].outputs[0].value, inputs[0].utxoEntry.amount);
    }
    for (const age of [499, 500, 501]) {
        const row = matched[age];
        const visible = age >= 500;
        assert(row.match && row.exact && row.age === age && row.score === age + born);
        assert.deepEqual(row.boundary, baseline.boundary.map(v => [...v.slice(0, 5), age]));
        assert.deepEqual(row.amounts, baseline.amounts.map((v, i) => v + (visible ? amountDelta[i] : 0)));
        assert.deepEqual(row.counts, visible ? [8654, 89, 99] : [8654, 87, 101]);
        assert.deepEqual(row.sdk, [row.amounts[0], row.amounts[1], 0]);
        // The public SDK filter tracked the first outpoint. The second is bound to
        // the same destination and amount by the independent full outpoint inventory.
        assert.deepEqual(row.mature, []);
        assert.deepEqual(row.pending, visible ? [[inputs[0].outpoint.transactionId, 0, '692854', '30143', true]] : []);
        const peers = read('age' + age + '.json');
        for (const label of 'abcd') {
            const {first, last, u, idx} = peers[label];
            assert(idx && u.available);
            assert.deepEqual(first, last);
            assert.equal(first[0], row.tip);
            assert.equal(first[1], row.score);
            assert.equal(u.sink, row.tip);
            assert.equal(u.virtualDaa, row.score);
            assert.equal(u.outpoints.length, 1);
            assert.equal(u.outpoints[0].outpoint, key(inputs[0].outpoint));
            assert(u.outpoints[0].present && u.outpoints[0].isCoinbase);
            assert.equal(u.outpoints[0].amount, 692854);
            assert.equal(u.outpoints[0].blockDaaScore, born);
        }
    }
    return inputs;
}

async function run() {
    assert.equal(process.argv.length, 4);
    const inputs = fixture(process.argv[2]);
    const ids = inputs.map(x => x.outpoint.transactionId).sort();
    const addresses = [inputs[0].address];
    const events = [];
    let callbackError;
    function capture(event) {
        try {
            const {type, data} = event;
            if (type === 'balance') events.push({type, balance: data.balance});
            if (type === 'daa-score-change') events.push({type, score: Number(data.currentDaaScore)});
            if (['pending', 'stasis', 'maturity', 'reorg'].includes(type)) {
                events.push({type, id: String(data.id), born: Number(data.blockDaaScore)});
            }
            if (['error', 'utxo-proc-error', 'disconnect'].includes(type)) throw new Error('processor event');
        } catch (error) {
            callbackError = error; // the WASM callback boundary catches thrown exceptions
        }
    }
    stage = 'connect';
    const {accounts: [ctx]} = await connect(inputs, born + 499, capture, 2);
    let age = 499;
    let transitions = 0;
    const snapshots = new Map();
    async function check(offset, change, isScan) {
        const shown = age >= 500;
        const count = shown ? 2 : 0;
        const pending = shown ? total : 0n;
        const current = () => events.slice(offset);
        await until(() => callbackError || current().some(e => e.type === 'balance' && e.balance.palwLocksKnown
            && BigInt(e.balance.pending) === pending));
        await delay(30);
        if (callbackError) throw callbackError;
        const batch = current();
        const scores = batch.filter(e => e.type === 'daa-score-change').map(e => e.score);
        assert.deepEqual(scores, isScan ? [] : [born + age]);
        const notices = batch.filter(e => e.id !== undefined);
        assert.deepEqual(notices.map(e => e.id).sort(), change ? ids : []);
        for (const notice of notices) {
            assert.equal(notice.type, shown ? 'pending' : 'stasis');
            assert.equal(notice.born, born);
        }
        transitions += notices.length;
        // Refreshes may announce the balance again. Their final amount and
        // membership must be unchanged even for a repeated notification.
        const balances = batch.filter(e => e.type === 'balance').map(e => e.balance);
        for (const b of balances) {
            assert.equal(BigInt(b.mature), 0n);
            assert.equal(BigInt(b.pending), pending);
            assert.equal(b.pendingUtxoCount, count);
            assert.equal(b.stasisUtxoCount, 2 - count);
            assert.equal(b.matureUtxoCount, 0);
        }
        assert.equal(balances.at(-1).palwLocksKnown, true);
        const rows = ctx.getPending();
        assert.equal(rows.length, count);
        assert.deepEqual(rows.map(row => key(row.outpoint)).sort(), shown ? inputs.map(x => key(x.outpoint)).sort() : []);
        for (const row of rows) {
            assert.equal(BigInt(row.blockDaaScore), BigInt(born));
            assert.equal(row.isCoinbase, true);
            assert.equal(BigInt(row.amount), BigInt(inputs.find(x => key(x.outpoint) === key(row.outpoint)).utxoEntry.amount));
        }
        const b = ctx.balance;
        assert(ctx.isActive && b.palwLocksKnown);
        assert.deepEqual([b.mature, b.matureTotal, b.matureRestricted, b.pending, b.outgoing], [0n, 0n, 0n, pending, 0n]);
        assert.equal(ctx.matureLength, 0);
        assert.equal(ctx.getMatureRange(0, 2).length, 0);
        const view = [b.mature, b.pending, rows.map(row => key(row.outpoint)).sort()];
        if (snapshots.has(age)) assert.deepEqual(view, snapshots.get(age));
        snapshots.set(age, view);
    }
    async function subscribe() {
        const before = counters();
        stage = 'subscribe-' + age;
        if (before.scans) {
            await ctx.clear();
            await until(() => counters().addressRemovals === before.addressRemovals + 1);
            assert.equal(ctx.getPending().length, 0);
            assert.equal(ctx.balance, undefined);
        }
        const offset = events.length;
        await ctx.trackAddresses(addresses, BigInt(born + age));
        await until(() => counters().addressSubscriptions === before.addressSubscriptions + 1);
        assert.equal(counters().scans, before.scans + 1);
        await check(offset, false, true);
    }
    await subscribe();
    for (const target of [499, 500, 500, 501, 501, 500, 499, 499, 500, 500]) {
        stage = age + '-to-' + target;
        const offset = events.length;
        const change = (target >= 500) !== (age >= 500);
        age = target;
        const before = counters();
        await advance(born + age);
        await check(offset, change, false);
        assert.equal(counters().scans, before.scans);
        if (stage === '500-to-499' || (stage === '499-to-500' && snapshots.has(501))) await subscribe();
    }
    const {daaEvents, addressSubscriptions, addressRemovals, scans} = counters();
    assert.deepEqual([daaEvents, transitions, addressSubscriptions, addressRemovals, scans], [10, 6, 3, 2, 3]);
    return {outputs: 2, pendingSompi: Number(total), daaEvents, transitions, addressSubscriptions, addressRemovals,
        scans, publicRollbackObserved: false, liveReconnectTested: false};
}

function fail(error) {
    console.error(JSON.stringify({stage, failure: error?.code || error?.name || 'binding error',
        line: error?.stack?.match(/t12-wallet-rollback-coinbase\.cjs:(\d+)/)?.[1], ...counters()}));
    process.exit(1);
}
process.on('uncaughtException', fail);
process.on('unhandledRejection', fail);
setTimeout(() => fail(new Error('deadline')), 25000);
run().then(result => { console.log(JSON.stringify(result)); process.exit(0); }, fail);
