// Offline Testnet-12 comparison. Run with Node 24+, passing the audit's overlap.json,
// native t12-wallet-unsigned JSON output and one Node or ES module binding directory.
// The explicit entries API has no node connection. Check connected Wallet selectors
// separately with the same fixture in the UtxoProcessor regression.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { basename, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

// With --repro in place of the reference, run exactly one original r3 case per
// process. The separate full native comparison remains required after reproduction.
const [fixture, reference, bindings, target, slot, mode, expectation] = process.argv.slice(2);
const reproduce = reference === '--repro' || reference === '--positive';
if (reproduce) {
    assert(['0', '4'].includes(slot) && (target === 'nodejs' || slot === '0'));
    assert(['control', 'estimate', 'create', 'generator'].includes(mode));
}
assert(['nodejs', 'web'].includes(target), 'target must be nodejs or web');
const module = await import(pathToFileURL(resolve(bindings, 'kaspa.js')));
const api = target === 'nodejs' ? module.default : module;
if (target === 'web') {
    await api.default({ module_or_path: readFileSync(resolve(bindings, 'kaspa_bg.wasm')) });
}
// Original r3 packages predate sourceCommit. A new candidate must identify
// itself independently of its JS package name or the directory it came from.
if (!reproduce) {
    const variant = basename(resolve(bindings));
    assert(target === 'nodejs' ? variant === 'nodejs-sdk' : ['web-core', 'web-sdk'].includes(variant));
    assert.equal(typeof api.Wallet, variant === 'web-core' ? 'undefined' : 'function', 'wrong Wallet binding');
    const revision = api.sourceCommit();
    assert.match(revision, /^[a-f0-9]{40}$/);
    if (process.env.RUSTY_KASPA_EXPECTED_COMMIT !== undefined) {
        assert.equal(revision, process.env.RUSTY_KASPA_EXPECTED_COMMIT);
    }
}
const native = reproduce ? null : JSON.parse(readFileSync(reference, 'utf8'));
// Audit rows also contain fractional wall times. Only integer tokens can
// require lossless BigInt parsing, never round a sompi value via Number.
function readFixture(json) {
    return JSON.parse(json, (_, value, ctx) =>
        typeof value === 'number' && !Number.isSafeInteger(value) && /^-?[0-9]+$/.test(ctx.source)
            ? BigInt(ctx.source) : value);
}
assert.deepEqual(readFixture('[0.76593,1,9007199254740993]'), [0.76593, 1, 9007199254740993n]);
const { rows } = readFixture(readFileSync(fixture, 'utf8'));
const networkId = 'testnet-12';
// Original r3 inputs exceed standard storage mass. Keep the original case
// observable. Use a separate, explicitly labelled control for successful payments.
const amount = reference === '--repro' ? 1_000_000n : 100_000_000n;
let tested = 0;
let eligible = 0;

function summary(pending, allowed) {
    const tx = pending.transaction;
    assert(tx.inputs.length > 0);
    for (const input of tx.inputs) {
        const { transactionId, index } = input.previousOutpoint;
        assert(allowed.has(transactionId + ':' + index));
        assert.equal(input.signatureScript?.length ?? 0, 0);
        assert.equal(input.sigOpCount, 1);
    }
    assert.equal(pending.minimumSignatures, 1);
    assert.equal(pending.aggregateInputAmount, pending.aggregateOutputAmount + pending.feeAmount);
    const mass = api.calculateTransactionMass(networkId, tx, 1);
    assert(mass > 0n && mass <= pending.mass);
    assert(api.calculateTransactionFee(networkId, tx, 1) > 0n);
    assert(api.updateTransactionMass(networkId, tx, 1));
    assert.equal(tx.mass, mass);
    return {
        id: pending.id, fees: String(pending.feeAmount), mass: String(pending.mass),
        change: String(pending.changeAmount), input: String(pending.aggregateInputAmount),
        output: String(pending.aggregateOutputAmount)
    };
}

for (const { machine } of (reproduce ? [rows[Number(slot)]] : rows)) {
    const balance = machine[2];
    const ordinary = balance.recent.filter(x => x.mature && !x.bonded && !x.reserved);
    assert.equal(ordinary.length, balance.mature.count);
    assert.equal(ordinary.reduce((n, x) => n + BigInt(x.sompi), 0n), BigInt(balance.mature.sompi));
    if (reproduce) assert(ordinary.length > 0);
    if (!ordinary.length) continue;
    const address = new api.Address(balance.address);
    const allowed = new Set(ordinary.map(x => x.outpoint));
    const entries = ordinary.map(x => {
        const [transactionId, index] = x.outpoint.split(':');
        return {
            address, outpoint: { transactionId, index: Number(index) }, amount: BigInt(x.sompi),
            blockDaaScore: BigInt(x.blockDaaScore), isCoinbase: x.coinbase,
            scriptPublicKey: api.payToAddressScript(address)
        };
    });
    const params = { entries, networkId, outputs: [{ address, amount }], changeAddress: address, priorityFee: 0n };
    if (reproduce) {
        if (expectation === '--expect-mass-refusal') {
            assert(reference === '--repro' && mode !== 'control');
            const attempt = async () => {
                if (mode === 'estimate') return api.estimateTransactions(params);
                if (mode === 'create') return api.createTransactions(params);
                return new api.Generator(params).next();
            };
            await assert.rejects(attempt, err => !(err instanceof WebAssembly.RuntimeError) &&
                String(err) === 'Storage mass exceeds maximum');
            console.log(JSON.stringify({ target, slot, mode, sompi: String(amount), refusal: 'storage-mass' }));
            continue;
        }
        switch (mode) {
            case 'control':
                assert(entries.every(e => api.addressFromScriptPublicKey(e.scriptPublicKey, networkId).toString() === balance.address));
                break;
            case 'estimate': {
                const estimate = await api.estimateTransactions(params);
                assert(estimate.fees > 0n && estimate.mass > 0n && estimate.transactions > 0);
                break;
            }
            case 'create': {
                const batch = await api.createTransactions(params);
                assert(batch.transactions.length > 0);
                console.error('createTransactions returned unsigned candidates');
                for (const pending of batch.transactions) summary(pending, allowed);
                break;
            }
            case 'generator': {
                const pending = await new api.Generator(params).next();
                assert(pending);
                console.error('Generator.next returned an unsigned candidate');
                summary(pending, allowed);
                break;
            }
        }
        console.log(JSON.stringify({ target, slot, mode, sompi: String(amount), eligible: entries.length, version: api.version() }));
        continue;
    }
    if (tested === 0) {
        // Keep the historical mass reproduction independent of this input contract.
        for (const [field, max] of [['sigOpCount', 255], ['minimumSignatures', 65535]]) {
            const refused = err => err === `${field} must be an integer between 0 and ${max}`;
            for (const value of ['1', null, true, 1n, NaN, Infinity, -Infinity, -1, 1.5, max + 1]) {
                const invalid = { ...params, [field]: value };
                assert.throws(() => new api.Generator(invalid), refused);
                await assert.rejects(api.estimateTransactions(invalid), refused);
                await assert.rejects(api.createTransactions(invalid), refused);
            }
            // Parsing the maximum is legal. Generating with it may exceed the mass limit.
            new api.Generator({ ...params, [field]: max }).free();
            for (const value of [undefined, 0, 2]) {
                const pending = await new api.Generator({ ...params, [field]: value }).next();
                assert(pending);
                assert.equal(pending.minimumSignatures, field === 'minimumSignatures' ? value ?? 1 : 1);
                assert(pending.transaction.inputs.every(input =>
                    input.sigOpCount === (field === 'sigOpCount' ? value ?? 1 : 1)));
            }
        }
    }
    const original = { ...params, outputs: [{ address, amount: 1_000_000n }] };
    const massRejection = err => !(err instanceof WebAssembly.RuntimeError) && /Storage mass exceeds maximum/.test(String(err));
    await assert.rejects(async () => api.estimateTransactions(original), massRejection);
    await assert.rejects(async () => api.createTransactions(original), massRejection);
    const rejected = new api.Generator(original);
    await assert.rejects(async () => rejected.next(), massRejection);
    const terminal = err => !(err instanceof WebAssembly.RuntimeError) && /generator failed/.test(String(err));
    await assert.rejects(async () => rejected.next(), terminal);
    await assert.rejects(async () => rejected.estimate(), terminal);
    const estimate = await api.estimateTransactions(params);
    const batch = await api.createTransactions(params);
    assert(batch.transactions.length > 0);
    const actual = batch.transactions.map(tx => summary(tx, allowed));
    assert.deepEqual(actual, native[tested]);
    assert.equal(estimate.transactions, actual.length);
    assert.equal(estimate.fees, actual.reduce((n, tx) => n + BigInt(tx.fees), 0n));
    assert.equal(estimate.mass, actual.reduce((n, tx) => n + BigInt(tx.mass), 0n));
    const generator = new api.Generator(params);
    for (const expected of actual) {
        assert.deepEqual(summary(await generator.next(), allowed), expected);
    }
    assert.equal(await generator.next(), null);
    assert.throws(() => new api.Generator({ ...params, networkId: 'testnet-13' }),
        err => !(err instanceof WebAssembly.RuntimeError) && /network/i.test(String(err)));
    tested++;
    eligible += allowed.size;
}
if (!reproduce) {
    assert.equal(tested, native.length);
    assert.equal(tested, 6);
    assert.equal(eligible, 73);
    for (const invalid of [0, -1, 1.5, NaN, Infinity, 1n, '1', Number.MAX_SAFE_INTEGER + 1]) {
        assert.equal(api.calculateStorageMass(networkId, [invalid], [1_000_000]), undefined);
        assert.equal(api.calculateStorageMass(networkId, [2_000_000], [invalid]), undefined);
    }
    for (const invalid of [null, undefined, 2_000_000]) {
        assert.equal(api.calculateStorageMass(networkId, invalid, [1_000_000]), undefined);
    }
    assert.equal(api.calculateStorageMass(networkId, [Number.MAX_SAFE_INTEGER], [1_000_000]), 1_000_000n);
    assert.equal(api.calculateStorageMass(networkId, [2_000_000], [1_000_000]), 500_000n);
    console.log(JSON.stringify({ target, tested, eligible, unsigned: true, revision: api.sourceCommit() }));
}
