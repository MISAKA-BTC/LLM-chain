// Offline Node SDK regression. Pass the built bindings as the first argument.
'use strict';
const assert = require('node:assert/strict');
const { Header } = require(require('node:path').resolve(process.argv[2]));

function nativeHeaderWidth() {
    // Identical first halves make silent truncation visible.
    const id = n => '15'.repeat(32) + n.toString(16).padStart(2, '0').repeat(32);
    const raw = {
        version: 1, parentsByLevel: [[id(1)], [id(1)], [id(2)]],
        hashMerkleRoot: id(3), acceptedIdMerkleRoot: id(4),
        utxoCommitment: id(5), pruningPoint: id(6),
        timestamp: 1n, bits: 23, nonce: 1n, daaScore: 1n, blueScore: 1n, blueWork: 1n,
    };
    const header = new Header(raw);
    try {
        const hash = header.finalize();
        assert.equal(hash.length, 128);
        assert.deepEqual(header.parentsByLevel, raw.parentsByLevel);
        for (const name of ['hashMerkleRoot', 'acceptedIdMerkleRoot', 'utxoCommitment', 'pruningPoint']) {
            assert.equal(header[name], raw[name]);
            for (const bytes of [32, 63, 65]) {
                const wrong = '07'.repeat(bytes);
                assert.throws(() => new Header({ ...raw, [name]: wrong }));
                assert.throws(() => { header[name] = wrong; });
                assert.equal(header[name], raw[name]);
            }
            header[name] = id(8);
            assert.notEqual(header.finalize(), hash);
            header[name] = raw[name];
            assert.equal(header.finalize(), hash);
        }
        for (const bytes of [32, 63, 65]) {
            const wrong = '07'.repeat(bytes);
            assert.throws(() => new Header({ ...raw, hash: wrong }));
            assert.throws(() => new Header({ ...raw, parentsByLevel: [[wrong]] }));
            assert.throws(() => { header.parentsByLevel = [[wrong]]; });
            assert.deepEqual(header.parentsByLevel, raw.parentsByLevel);
        }
        assert.equal(header.finalize(), hash);
    } finally {
        header.free();
    }
}
nativeHeaderWidth();
