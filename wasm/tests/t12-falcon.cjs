// Offline compatibility test: node t12-falcon.cjs /path/to/sdk /path/to/misaka
'use strict';
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const { FalconEvmWallet } = require(path.resolve(process.argv[2]));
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
    assert.throws(() => sign(id(9)));
    assert.throws(() => sign(digest, 9n));
    assert.throws(() => sign(digest, 13n));
    assert.throws(() => sign(digest, 10n, true));
} finally {
    wallet?.free();
    fs.rmSync(keyFile, { force: true });
    fs.rmdirSync(home);
}
