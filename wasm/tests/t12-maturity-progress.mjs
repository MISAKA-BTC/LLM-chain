// Offline. Node 24+ with either the Node SDK or a web binding directory.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { basename, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const directory = resolve(process.argv[2]);
const variant = basename(directory);
assert(['nodejs-sdk', 'web-sdk', 'web-core'].includes(variant));
const module = await import(pathToFileURL(resolve(directory, 'kaspa.js')));
const api = variant === 'nodejs-sdk' ? module.default : module;
if (variant !== 'nodejs-sdk') {
    await api.default({ module_or_path: readFileSync(resolve(directory, 'kaspa_bg.wasm')) });
}
const commit = api.sourceCommit();
assert.match(commit, /^[a-f0-9]{40}$/);
assert.equal(commit, process.env.RUSTY_KASPA_EXPECTED_COMMIT);
const max = (1n << 64n) - 1n;
let checks = 0;
for (const coinbase of [true, false]) {
    const period = coinbase ? 1000n : 100n;
    const check = (born, current, expected) => {
        const value = api.getTransactionMaturityProgress(born, current, 'testnet-12', coinbase);
        assert.equal(value, expected, JSON.stringify([coinbase, String(born), String(current), value, expected]));
        checks++;
    };
    // Sweep every age including the exact 29% boundary, then rewind before birth.
    const born = 30664n;
    for (let age = 0n; age < period; age++) {
        check(born, born + age, String(age * 100n / period));
    }
    check(born, born + period, '');
    check(born, born + period + 1n, '');
    check(born, born - 1n, '0');
    check(max, 0n, '0');
    check(max - period + 1n, max, '99');
    check(max - period, max, '');
    check(born, born + period - 1n, '99');
}
console.log(JSON.stringify({variant, commit, checks}));
