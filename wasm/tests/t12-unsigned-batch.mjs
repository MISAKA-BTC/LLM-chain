// Offline T12-SDK-024 regression. Node 24+. Set RUSTY_KASPA_EXPECTED_COMMIT
// to the pinned 40-character candidate. Run with the original overlap.json,
// t12-wallet-unsigned native JSON, and the directory containing nodejs-sdk,
// web-sdk and web-core. Each r3 entry is a new process, including on failure.
// Web bindings execute as ES modules in Node. This is not a browser test.
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';

const expectedRevision = process.env.RUSTY_KASPA_EXPECTED_COMMIT;
assert.match(expectedRevision, /^[a-f0-9]{40}$/, 'missing or invalid RUSTY_KASPA_EXPECTED_COMMIT');
const args = process.argv.slice(2);
assert.equal(args.length, 3, 'expected overlap.json, native.json, bindings-root');
const [fixture, reference, root] = args.map(x => resolve(x));
const driver = fileURLToPath(new URL('./t12-unsigned-wallet.mjs', import.meta.url));
const variants = [['nodejs-sdk', [0, 4]], ['web-sdk', [0]], ['web-core', [0]]];
const sha = path => createHash('sha256').update(readFileSync(path)).digest('hex');
function inputs() {
    const files = [fixture, reference, driver, fileURLToPath(import.meta.url)];
    for (const [variant] of variants) {
        for (const name of ['kaspa.js', 'kaspa_bg.wasm']) files.push(join(root, variant, name));
        if (variant.startsWith('web-')) files.push(join(root, variant, 'package.json'));
    }
    return files.map(sha);
}
const hashes = inputs();
const [overlap, native, test, runner, ...artifacts] = hashes;
assert.notDeepEqual(artifacts.slice(2, 4), artifacts.slice(5, 7), 'Web SDK and Web Core are identical');
assert.equal(overlap, 'f223429ca916984669ccd95af5a00882759e391fc3effeaa7056189233761ae0', 'wrong audit inputs');
assert.equal(JSON.parse(readFileSync(reference, 'utf8')).length, 6, 'expected six funded rows');
const report = {
    node: process.version, expectedRevision, overlap, native, test, runner, bindings: {}, results: [],
    expectedMassRefusals: 0, successfulControls: 0, parityPasses: 0
};

function run(variant, target, flags, expected, check) {
    const start = process.hrtime.bigint();
    const out = spawnSync(process.execPath, [driver, fixture, flags[0], join(root, variant), target, ...flags.slice(1)], {
        encoding: 'utf8', timeout: 45000, maxBuffer: 1024 * 1024
    });
    const elapsedMs = Number(process.hrtime.bigint() - start) / 1e6;
    const series = flags.length > 1 ? flags[0].slice(2) : 'native';
    const row = { variant, series, expected, slot: flags[1], mode: flags[2], exit: out.status, elapsedMs, ok: false };
    report.results.push(row);
    try {
        assert(!out.error && !out.signal, out.error?.message ?? out.signal ?? 'process error');
        assert(!/panicked|RuntimeError|unreachable|AssertionError/i.test(out.stderr), 'unexpected trap or assertion');
        check(out);
        row.ok = true;
    } catch (e) {
        row.reason = e.message.slice(0, 250);
        row.diagnostic = (out.stderr ?? '').slice(-900);
    }
}

for (const [variant, slots] of variants) {
    const target = variant.split('-')[0];
    report.bindings[variant] = { js: artifacts.shift(), wasm: artifacts.shift() };
    if (target === 'web') report.bindings[variant].package = artifacts.shift();
    for (const slot of slots.map(String)) {
        for (const mode of ['control', 'estimate', 'create', 'generator']) {
            for (const series of ['--repro', '--positive']) {
                const refuse = series === '--repro' && mode !== 'control';
                const expected = refuse ? 'over-mass' : mode === 'control' ? 'address' : 'valid-payment';
                const flags = [series, slot, mode];
                if (refuse) flags.push('--expect-mass-refusal');
                run(variant, target, flags, expected, out => {
                    assert.equal(out.status, 0);
                    if (refuse) {
                        assert.deepEqual(JSON.parse(out.stdout),
                            { target, slot, mode, sompi: '1000000', refusal: 'storage-mass' });
                        report.expectedMassRefusals++;
                        return;
                    }
                    const result = JSON.parse(out.stdout);
                    assert.deepEqual([result.target, result.mode, result.slot, result.sompi],
                        [target, mode, slot, series === '--repro' ? '1000000' : '100000000']);
                    assert(result.eligible > 0);
                    if (mode !== 'control') report.successfulControls++;
                });
            }
        }
    }
    run(variant, target, [reference], 'parity-and-retry', out => {
        assert.equal(out.status, 0);
        const { revision, ...result } = JSON.parse(out.stdout);
        assert.deepEqual(result, { target, tested: 6, eligible: 73, unsigned: true });
        assert.equal(revision, expectedRevision, 'unexpected source revision');
        report.bindings[variant].revision = revision;
        report.parityPasses++;
    });
}
report.stable = JSON.stringify(inputs()) === JSON.stringify(hashes);
report.ok = report.stable && report.results.length === 35 && report.results.every(r => r.ok)
    && report.expectedMassRefusals === 12
    && report.successfulControls === 12 && report.parityPasses === 3;
console.log(JSON.stringify(report, null, 2));
if (!report.ok) process.exitCode = 1;
