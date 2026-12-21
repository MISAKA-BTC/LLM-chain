// Offline compatibility test: node t12-falcon.cjs /path/to/sdk /path/to/misaka
'use strict';
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const { FalconEvmWallet, quoteFalconCall } = require(path.resolve(process.argv[2]));
const home = fs.mkdtempSync(path.join(os.tmpdir(), 'misaka-falcon-'));
const keyFile = path.join(home, 'test.sk');
let wallet;
try {
    const publicKey = Buffer.from(execFileSync(path.resolve(process.argv[3]), [
        '--network', 'devnet-1', '--output', 'json', 'wallet', 'falcon', 'generate', '--out', keyFile
    ], { cwd: home, env: { PATH: process.env.PATH, HOME: home } }).toString().trim(), 'hex');
    assert.equal(publicKey.length, 897);
    const secret = fs.readFileSync(keyFile);
    try {
        wallet = new FalconEvmWallet(secret);
    } finally {
        secret.fill(0);
    }
    assert.deepEqual(Buffer.from(wallet.publicKey()), publicKey);
    const digest = execFileSync('python3', ['-c',
        'import hashlib, sys; sys.stdout.buffer.write(hashlib.blake2b(sys.stdin.buffer.read(),key=b"MISAKA/evm/falcon-padded-512/key/v2").digest())'
    ], { input: publicKey });
    const id = n => Buffer.alloc(64, n);
    const fee = Buffer.alloc(16);
    fee[15] = 2;
    const sign = (key = digest, daa = 10n, dual = false) => wallet.signCall(
        id(1), id(2), id(3), 0n, id(4), dual, true, 4n, 42, 4n, 10n, 0n, key, daa, 12n,
        117n, Buffer.alloc(20, 3), Buffer.alloc(32), 90000n, fee, fee, Buffer.from('bid')
    );
    const raw = Buffer.from(sign());
    assert.equal(raw.subarray(0, 8).toString(), 'LMC-EVM2');
    assert.deepEqual(raw.subarray(-897 - 666, -666), publicKey);
    assert.equal(raw.readBigUInt64BE(192), 117n);
    const quote = quoteFalconCall(117n, Buffer.alloc(20, 3), Buffer.alloc(32), 90000n, fee, fee, Buffer.from('bid'));
    try {
        assert.equal(quote.wireBytes, raw.length);
        assert.equal(quote.intrinsicGas, 21048n);
        assert.equal(quote.verifications, 1);
        assert.equal(Buffer.from(quote.gasFeeCap).readBigUInt64BE(24), 180000n);
        assert.deepEqual(quote.gasFeeCap, quote.maximumDebit);
    } finally {
        quote.free();
    }
    const hex = n => id(n).toString('hex');
    const snapshot = {
        selected: hex(5), daa: 10, network: hex(2), owner: hex(3),
        address: raw.subarray(172, 192).toString('hex'), normalActive: true,
        account: { generation: 0, keyCommitment: hex(4), dualRequired: false, falcon: [0, digest.toString('hex')] },
        evmExists: true, balance: (180000).toString(16).padStart(64, '0'), nonce: 117,
        depositLocked: false, positionOrSettlement: false
    };
    const selected = (patch = {}, gas = 90000n, value = Buffer.alloc(32), nonce = 117n) => wallet.signSelectedCall(
        id(5), typeof patch === 'string' ? patch : JSON.stringify({ ...snapshot, ...patch }), id(1), id(2), id(3), 0n, id(4),
        4n, 42, 4n, 10n, 0n, digest, 10n, 12n, nonce, Buffer.alloc(20, 3), value,
        gas, fee, fee, Buffer.from('bid')
    );
    // The randomized signature can differ. Every signed field must match.
    assert.deepEqual(Buffer.from(selected()).subarray(0, -666), raw.subarray(0, -666));
    for (const patch of [{ nonce: 118 }, { selected: hex(7) }, { normalActive: false },
        { account: null }, { account: { ...snapshot.account, dualRequired: true } },
        { account: { ...snapshot.account, falcon: [1, digest.toString('hex')] } },
        { balance: (179999).toString(16).padStart(64, '0') }, { evmExists: false }]) {
        assert.throws(() => selected(patch));
    }
    const view = JSON.stringify(snapshot);
    const wide = 9007199254740993n;
    const precise = view.replace('"nonce":117', '"nonce":' + wide);
    assert.equal(Buffer.from(selected(precise, 90000n, Buffer.alloc(32), wide)).readBigUInt64BE(192), wide);
    assert.throws(() => selected(JSON.stringify(JSON.parse(precise)), 90000n, Buffer.alloc(32), wide));
    assert.throws(() => selected(view.replace('"nonce":117', '"nonce":118,"nonce":117')));
    assert.throws(() => selected(view.replace('"falcon":', '"unknown":')));
    assert.throws(() => selected(view + ' '.repeat(8192)));
    const dest = Buffer.alloc(20, 3);
    const wideQuote = quoteFalconCall(wide, dest, Buffer.alloc(32), 21000n, Buffer.alloc(16, 255), fee, Buffer.alloc(0));
    try {
        const cap = BigInt('0x' + Buffer.from(wideQuote.gasFeeCap).toString('hex'));
        assert.equal(cap, 21000n * ((1n << 128n) - 1n));
    } finally {
        wideQuote.free();
    }
    for (const bad of [
        [117n, dest, Buffer.alloc(32), 21000n, Buffer.alloc(16), fee, Buffer.alloc(0)],
        [117n, dest, Buffer.alloc(32), 21000n, fee, fee, Buffer.from([0])],
        [117n, Buffer.alloc(0), Buffer.alloc(32), 21000n, fee, fee, Buffer.alloc(0)],
        [(1n << 64n) - 1n, dest, Buffer.alloc(32), 21000n, fee, fee, Buffer.alloc(0)]
    ]) {
        assert.throws(() => quoteFalconCall(...bad));
    }
    assert.throws(() => selected({}, 21047n));
    assert.throws(() => selected({}, 90000n, Buffer.alloc(32, 255)));
    assert.throws(() => sign(id(9)));
    assert.throws(() => sign(digest, 9n));
    assert.throws(() => sign(digest, 13n));
    assert.throws(() => sign(digest, 10n, true));
} finally {
    wallet?.free();
    fs.rmSync(keyFile, { force: true });
    fs.rmdirSync(home);
}
