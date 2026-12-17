'use strict';
const {test} = require('node:test');
const assert = require('node:assert/strict');
const {createHash} = require('node:crypto');
const {probe, main} = require('./t12-wallet-reconnect.cjs');

const peer = createHash('sha256').update('peer').digest('hex');
function fixture(changes = {}) {
    let session = 0;
    let stopped = false;
    const api = {
        Encoding: {Borsh: 0, SerdeJson: 1},
        ConnectStrategy: {Fallback: 0},
        RpcClient: class {
            constructor({url, networkId, encoding}) {
                assert.equal(url, 'ws://127.0.0.1:1234');
                assert.equal(networkId, 'testnet-12');
                assert.equal(encoding, 0);
                this.isConnected = false;
            }
            async connect() {
                this.isConnected = true;
                session++;
                this.emit({type: 'connect'});
                if (changes.extra) this.emit({type: 'connect'});
            }
            async disconnect() { this.isConnected = false; this.emit({type: 'disconnect'}); }
            async getInfo() {
                return {isSynced: true, isUtxoIndexed: true, p2pId: session === 2 && changes.peer ? 'other' : 'peer'};
            }
            async getServerInfo() {
                return {networkId: 'testnet-12', hasUtxoIndex: true, isSynced: true, ...changes.server};
            }
            async getBlockDagInfo() {
                return {network: 'testnet-12', sink: String(session).repeat(128), virtualDaaScore: 100n, ...changes.dag};
            }
        },
        UtxoProcessor: class {
            constructor({rpc, networkId}) { Object.assign(this, {rpc, networkId}); }
            addEventListener(cb) { this.rpc.emit = cb; }
            async start() { this.isActive = true; }
            async stop() { assert.equal(this.rpc.isConnected, false); stopped = true; }
        },
    };
    return {run: () => probe(api, 'Borsh', 1234, peer), stopped: () => stopped};
}

test('a later sink on the same peer survives reconnect', async () => {
    const f = fixture();
    const result = await f.run();
    assert.deepEqual(result.transitions, ['connect', 'disconnect', 'connect', 'disconnect']);
    assert.notEqual(result.samples[0].sink, result.samples[1].sink);
    assert(f.stopped());
});

test('reject a changed peer, stale server, wrong chain, invalid sink or unexpected event', async () => {
    for (const changes of [{peer: true}, {server: {isSynced: false}}, {server: {hasUtxoIndex: false}},
        {dag: {network: 'mainnet'}}, {dag: {sink: '0'.repeat(128)}}, {extra: true}]) {
        const f = fixture(changes);
        await assert.rejects(f.run, assert.AssertionError);
        assert(f.stopped());
    }
});

test('reject invalid ports before loading the bindings', async () => {
    for (const pair of [['0', '1'], ['9', '9'], ['1', '65536'], ['1', '80/path']]) {
        await assert.rejects(main(['.', '1'.repeat(40), peer, peer, peer, ...pair]), assert.AssertionError);
    }
});
