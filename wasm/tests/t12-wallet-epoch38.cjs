// Node 24+ offline replay. Arguments: parent of epoch38 and age34, Node SDK directory.
// Public observations cover forward motion. The reversals and re-subscriptions are local.
'use strict';
const assert = require('node:assert/strict');
const {createHash} = require('node:crypto');
const {readFileSync} = require('node:fs');
const {resolve} = require('node:path');
const {gunzipSync} = require('node:zlib');
const {connect, advance, counters, until, delay, key} = require('./t12-wallet-rollback.cjs');

let stage = 'fixtures';

function fixture(root) {
    function read(file, pin) {
        const bytes = readFileSync(resolve(root, file));
        assert.equal(createHash('sha256').update(bytes).digest('hex'), pin);
        return JSON.parse(file.endsWith('.gz') ? gunzipSync(bytes) : bytes);
    }
    const origins = read('epoch38/origins.json', '13673d14d8dc307db410ba015073135b5dffe666f59d5dddedcb2ed25d853ca6');
    const {rows} = read('epoch38/done38-matched.json', 'dfbeea2bc3c85441277a236dc914b752df059634e8360cc1f2592c6aad2cd780');
    const fees = read('epoch38/fee-verified.json', '9e3c45e42677107da884c20a8b8b6f53917522a3a937da2b2a48dbe1322e242c');
    const pages = [
        read('age34/address3.gz', '7646d5ba81b6dd31cc3fd6ad7c35d2de80b413416b87639369891317fa8934a5'),
        read('age34/address0.gz', '6d4c08e80d52b0abb03717d3a8780a2e8ab6f3b1aadf82a2f19eea352c9c21b3'),
    ];
    assert.equal(new Set(pages.map(p => p.addr)).size, 2);
    assert.deepEqual(origins.map(o => [o.amount, o.originDaa, o.registered, o.threshold]),
        [[663334, 29648, 29649, 30649], [1467979, 29649, 29650, 30650]]);
    const forward = rows.filter(r => r.score >= 30648);
    assert.deepEqual(forward.map(r => r.score), [30648, 30649, 30650, 30651]);
    for (const row of forward) {
        assert(row.exact && row.match);
        assert.deepEqual(row.sdk, [...row.amounts.slice(0, 2), 0]);
        assert.deepEqual(row.ages, origins.map(o => row.score - o.registered));
        const tuple = o => [o.id, 0, String(o.amount), String(o.registered), true];
        assert.deepEqual(row.mature, origins.filter(o => row.score >= o.threshold).map(tuple));
        assert.deepEqual(row.pending, origins.filter(o => row.score < o.threshold).map(tuple).reverse());
        for (const o of origins) {
            assert.deepEqual(row.boundary.find(v => v[0] === o.id),
                [o.id, 0, o.amount, o.registered, true, row.score - o.registered]);
        }
    }
    // A separate spend and a younger coin affect the full wallet's pending balance.
    assert.equal(fees.parent, forward[1].child);
    assert.equal(fees.selected, forward[2].tip);
    assert.equal(fees.registered, forward[2].child);
    assert.equal(fees.fee, 758850);
    const controls = forward[3].boundary.filter(v => v[5] <= 500);
    assert.deepEqual(controls.map(v => v.slice(1)), [[0, 639214, 30151, true, 500], [0, 703789, 30152, true, 499]]);
    for (const [i, mature] of [663334, 1467979, 0].entries()) {
        const [before, after] = [forward[i], forward[i + 1]];
        assert.equal(after.amounts[0] - before.amounts[0], mature);
        assert.equal(after.amounts[1] - before.amounts[1], -mature - (i === 1 ? fees.fee : 0) + (i === 2 ? controls[0][2] : 0));
    }
    // Recover the exact address and script for each outpoint from the earlier public inventory.
    const pairs = pages.map(({addr, script, rows}, i) => {
        const o = origins[i];
        return [[o.id, 0, o.amount, o.registered, true], controls[i]].map(([transactionId, index, amount, blockDaaScore, isCoinbase]) => {
            const outpoint = {transactionId, index};
            assert.deepEqual(rows.filter(v => v[0] === key(outpoint)), [[key(outpoint), amount, blockDaaScore, isCoinbase]]);
            return {address: addr, outpoint, utxoEntry: {amount, blockDaaScore, isCoinbase, scriptPublicKey: script}};
        });
    });
    assert.equal(new Set(pairs.flat().map(x => key(x.outpoint))).size, 4);
    return pairs;
}

async function run() {
    assert.equal(process.argv.length, 4);
    const pairs = fixture(process.argv[2]);
    const events = [];
    const owners = [];
    let callbackError;
    function capture({type, data}) {
        try {
            if (type === 'balance' && data.balance.palwLocksKnown) events.push({type, owner: data.id, balance: data.balance});
            if (type === 'daa-score-change') events.push({type, score: Number(data.currentDaaScore)});
            if (['pending', 'maturity', 'stasis', 'reorg'].includes(type)) {
                events.push({type, id: String(data.id), registered: Number(data.blockDaaScore)});
            }
            if (['error', 'utxo-proc-error', 'disconnect'].includes(type)) throw new Error('processor event');
        } catch (err) {
            callbackError = err;
        }
    }
    let score = 30648;
    stage = 'connect';
    const {accounts} = await connect(pairs.flat(), score, capture, 2);
    assert.equal(accounts.length, 2);
    const ids = rows => rows.map(row => key(row.outpoint)).sort();
    const sum = rows => rows.reduce((n, row) => n + BigInt(row.utxoEntry.amount), 0n);
    async function check(offset, notices, scan) {
        const batch = () => events.slice(offset);
        await until(() => callbackError || batch().filter(e => e.type === 'balance').length >= 2);
        await delay(30);
        if (callbackError) throw callbackError;
        assert.deepEqual(batch().filter(e => e.type === 'daa-score-change').map(e => e.score), scan ? [] : [score]);
        assert.deepEqual(batch().filter(e => e.id !== undefined), notices);
        const balances = batch().filter(e => e.type === 'balance');
        assert.deepEqual([...new Set(balances.map(e => e.owner))].sort(), [...owners].sort());
        for (const [i, ctx] of accounts.entries()) {
            const age = x => score - x.utxoEntry.blockDaaScore;
            const mature = pairs[i].filter(x => age(x) >= 1000);
            const pending = pairs[i].filter(x => age(x) >= 500 && age(x) < 1000);
            // Read the pending index before any getter that can repair a stale mature entry.
            const held = ctx.getPending();
            assert.deepEqual(ids(held), ids(pending));
            const ready = ctx.getMatureRange(0, 2);
            assert.deepEqual(ids(ready), ids(mature));
            assert.equal(ctx.matureLength, mature.length);
            for (const row of [...held, ...ready]) {
                const source = pairs[i].find(x => key(x.outpoint) === key(row.outpoint)).utxoEntry;
                assert.equal(row.amount, BigInt(source.amount));
                assert.equal(row.blockDaaScore, BigInt(source.blockDaaScore));
                assert.equal(row.isCoinbase, true);
            }
            const b = ctx.balance;
            assert(ctx.isActive && b.palwLocksKnown);
            assert.deepEqual([b.mature, b.matureTotal, b.matureRestricted, b.pending, b.outgoing],
                [sum(mature), sum(mature), 0n, sum(pending), 0n]);
            const v = balances.findLast(e => e.owner === owners[i]).balance;
            assert(BigInt(v.mature) === b.mature && BigInt(v.pending) === b.pending
                && v.matureUtxoCount === mature.length && v.pendingUtxoCount === pending.length
                && v.stasisUtxoCount === 2 - mature.length - pending.length);
        }
    }
    async function subscribe() {
        stage = 'subscribe-' + score;
        const before = counters();
        if (before.scans) {
            for (const ctx of accounts) {
                await ctx.clear();
                assert.equal(ctx.balance, undefined);
                assert.equal(ctx.getPending().length, 0);
                assert.equal(ctx.matureLength, 0);
            }
            await until(() => counters().addressRemovals === before.addressRemovals + 2);
        }
        const offset = events.length;
        // Bind each context to the ID observed while tracking its address alone.
        for (const [i, ctx] of accounts.entries()) {
            const start = events.length;
            await ctx.trackAddresses([pairs[i][0].address], BigInt(score));
            const updates = () => events.slice(start).filter(e => e.type === 'balance');
            await until(() => callbackError || updates().length);
            if (callbackError) throw callbackError;
            const owner = updates()[0].owner;
            assert.match(owner, /^[0-9a-f]+$/);
            if (!before.scans) owners.push(owner);
            assert.equal(owners[i], owner);
        }
        assert.equal(new Set(owners).size, 2);
        await until(() => counters().addressSubscriptions === before.addressSubscriptions + 2);
        assert.equal(counters().scans, before.scans + 2);
        await check(offset, [], true);
    }
    await subscribe();
    for (const next of [30649, 30649, 30650, 30650, 30651, 30650, 30649, 30648, 30648, 30649, 30650, 30651]) {
        stage = score + '-to-' + next;
        const offset = events.length;
        const notices = [];
        function expect(type, x) {
            notices.push({type, id: x.outpoint.transactionId, registered: x.utxoEntry.blockDaaScore});
        }
        if (next > score && next === 30649) expect('maturity', pairs[0][0]);
        if (next > score && next === 30650) expect('maturity', pairs[1][0]);
        if (next > score && next === 30651) expect('pending', pairs[0][1]);
        if (score === 30651 && next === 30650) expect('stasis', pairs[0][1]);
        score = next;
        const before = counters();
        await advance(score);
        await check(offset, notices, false);
        assert.equal(counters().scans, before.scans);
    }
    // First verify re-promotion in the original contexts, then compare a fresh scan.
    await subscribe();
    const mature = accounts.reduce((n, ctx) => n + ctx.balance.mature, 0n);
    const pending = accounts.reduce((n, ctx) => n + ctx.balance.pending, 0n);
    assert.deepEqual([mature, pending], [2131313n, 639214n]);
    const {daaEvents, addressSubscriptions, addressRemovals, scans} = counters();
    assert.deepEqual([daaEvents, addressSubscriptions, addressRemovals, scans], [12, 4, 2, 4]);
    const maturityEvents = events.filter(e => e.type === 'maturity').length;
    assert.equal(maturityEvents, 4);
    return {addresses: 2, matureSompi: Number(mature), separatePendingSompi: Number(pending), maturityEvents, daaEvents,
        scans, addressSubscriptions, addressRemovals, publicRollbackObserved: false, liveReconnectTested: false};
}

function fail(error) {
    console.error(JSON.stringify({stage, failure: error?.code || error?.name || 'binding error',
        line: error?.stack?.match(/t12-wallet-epoch38\.cjs:(\d+)/)?.[1], ...counters()}));
    process.exit(1);
}
process.on('uncaughtException', fail);
process.on('unhandledRejection', fail);
setTimeout(() => fail(new Error('deadline')), 25000);
run().then(result => { console.log(JSON.stringify(result)); process.exit(0); }, fail);
