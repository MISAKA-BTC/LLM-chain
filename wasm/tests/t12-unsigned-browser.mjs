// Standalone real-browser counterpart of t12-unsigned-wallet.mjs. No account,
// wallet connection or signer is constructed. Never put input data into the DOM.
const result = document.getElementById('result');
let stage = 'load';
let trapped = false;
for (const event of ['error', 'unhandledrejection']) {
    addEventListener(event, ev => {
        trapped = true;
        const err = ev.reason ?? ev.error;
        result.textContent = err instanceof EvalError ? 'fail:dynamic-code' : 'fail:trap';
        // A synchronous exception escaping a WASM callback may strand its Promise.
        // Release the load barrier without exposing the error or its input data.
        void fetch('./finish').catch(() => {});
    });
}
function check(condition) {
    if (!condition) throw new Error('check failed');
}
async function refusal(action, pattern) {
    try {
        await action();
    } catch (error) {
        check(!(error instanceof WebAssembly.RuntimeError) && pattern.test(String(error)));
        return;
    }
    throw new Error('missing refusal');
}

async function compare() {
    const api = await import('./kaspa.js');
    await api.default();
    const { accounts, native } = await (await fetch('./cases.json')).json();
    const networkId = 'testnet-12';
    let tested = 0;
    const all = new Set();
    check(accounts.length === 6 && native.length === 6);

    function verify(pending, expected, allowed, spent) {
        const tx = pending.transaction;
        check(tx.inputs.length > 0 && pending.minimumSignatures === 1);
        for (const input of tx.inputs) {
            const point = input.previousOutpoint.transactionId + ':' + input.previousOutpoint.index;
            check(allowed.has(point) && !spent.has(point));
            spent.add(point);
            check((input.signatureScript?.length ?? 0) === 0 && input.sigOpCount === 1);
        }
        check(pending.aggregateInputAmount === pending.aggregateOutputAmount + pending.feeAmount);
        const mass = api.calculateTransactionMass(networkId, tx, 1);
        check(mass > 0n && mass <= pending.mass && api.calculateTransactionFee(networkId, tx, 1) > 0n);
        check(api.updateTransactionMass(networkId, tx, 1) && tx.mass === mass);
        const actual = {
            id: pending.id, fees: String(pending.feeAmount), mass: String(pending.mass),
            change: String(pending.changeAmount), input: String(pending.aggregateInputAmount),
            output: String(pending.aggregateOutputAmount),
        };
        check(Object.keys(actual).every(key => expected[key] === actual[key]));
    }

    for (const account of accounts) {
        stage = 'inputs';
        const address = new api.Address(account.address);
        const allowed = new Set();
        const entries = account.coins.map(coin => {
            check(!all.has(coin.outpoint));
            all.add(coin.outpoint);
            allowed.add(coin.outpoint);
            const [transactionId, index] = coin.outpoint.split(':');
            const scriptPublicKey = api.payToAddressScript(address);
            check(api.addressFromScriptPublicKey(scriptPublicKey, networkId).toString() === account.address);
            return {
                address, outpoint: { transactionId, index: Number(index) }, amount: BigInt(coin.sompi),
                blockDaaScore: BigInt(coin.blockDaaScore), isCoinbase: coin.coinbase, scriptPublicKey,
            };
        });
        const params = {
            networkId, entries, outputs: [{ address, amount: 100_000_000n }], changeAddress: address, priorityFee: 0n,
        };
        const original = { ...params, outputs: [{ address, amount: 1_000_000n }] };
        stage = 'refusal';
        const massError = /^Storage mass exceeds maximum$/;
        await refusal(() => api.estimateTransactions(original), massError);
        await refusal(() => api.createTransactions(original), massError);
        const rejected = new api.Generator(original);
        await refusal(() => rejected.next(), massError);
        stage = 'retry';
        await refusal(() => rejected.next(), /generator failed/);
        await refusal(() => rejected.estimate(), /generator failed/);

        stage = 'control';
        const expected = native[tested];
        const estimate = await api.estimateTransactions(params);
        const batch = await api.createTransactions(params);
        check(expected.length > 0 && batch.transactions.length === expected.length && estimate.transactions === expected.length);
        check(estimate.fees === expected.reduce((n, tx) => n + BigInt(tx.fees), 0n));
        check(estimate.mass === expected.reduce((n, tx) => n + BigInt(tx.mass), 0n));
        stage = 'parity';
        const batchSpent = new Set(), generatorSpent = new Set();
        const generator = new api.Generator(params);
        for (const [i, tx] of expected.entries()) {
            verify(batch.transactions[i], tx, allowed, batchSpent);
            verify(await generator.next(), tx, allowed, generatorSpent);
        }
        check(await generator.next() === null);
        stage = 'network';
        await refusal(() => new api.Generator({ ...params, networkId: 'testnet-13' }), /network/i);
        tested++;
    }
    check(tested === 6 && all.size === 73);
    stage = 'storage';
    for (const invalid of [0, -1, 1.5, NaN, Infinity, 1n, '1', Number.MAX_SAFE_INTEGER + 1]) {
        check(api.calculateStorageMass(networkId, [invalid], [1_000_000]) === undefined);
        check(api.calculateStorageMass(networkId, [2_000_000], [invalid]) === undefined);
    }
    for (const invalid of [null, undefined, 2_000_000]) {
        check(api.calculateStorageMass(networkId, invalid, [1_000_000]) === undefined);
    }
    check(api.calculateStorageMass(networkId, [Number.MAX_SAFE_INTEGER], [1_000_000]) === 1_000_000n);
    check(api.calculateStorageMass(networkId, [2_000_000], [1_000_000]) === 500_000n);
}

try {
    await compare();
    await new Promise(resolve => setTimeout(resolve, 0));
    if (!trapped) result.textContent = 'pass:6:73';
} catch {
    result.textContent = 'fail:' + stage;
} finally {
    // Release the pending load event only after all asynchronous checks finish.
    await fetch('./finish');
}
