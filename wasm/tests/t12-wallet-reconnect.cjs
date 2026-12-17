// Node 24+. Two loopback wRPC transports to the same T12 peer. No accounts or keys.
// Arguments: Node SDK directory, source commit, JS SHA256, WASM SHA256,
// expected peer ID SHA256, JSON port, Borsh port.
'use strict';
const assert = require('node:assert/strict');
const {createHash} = require('node:crypto');
const {readFileSync} = require('node:fs');
const {resolve} = require('node:path');
const hash = data => createHash('sha256').update(data).digest('hex');
const networkId = 'testnet-12';
let phase = 'inputs';

async function probe(api, encoding, port, peer) {
    const url = 'ws://127.0.0.1:' + port;
    const rpc = new api.RpcClient({url, networkId, encoding: api.Encoding[encoding]});
    const processor = new api.UtxoProcessor({rpc, networkId});
    const transitions = [];
    const samples = [];
    processor.addEventListener(({type}) => {
        if (type === 'connect' || type === 'disconnect') transitions.push(type);
    });
    async function expect(events) {
        for (let i = 0; i < 200 && transitions.length < events.length; i++) {
            await new Promise(resolve => setTimeout(resolve, 50));
        }
        assert.deepEqual(transitions, events);
    }
    phase = encoding + '/start';
    await processor.start();
    try {
        const expected = [];
        for (let i = 0; i < 2; i++) {
            phase = encoding + '/connect-' + i;
            await rpc.connect({strategy: api.ConnectStrategy.Fallback, url, timeoutDuration: 5000});
            expected.push('connect');
            await expect(expected);
            phase = encoding + '/identity-' + i;
            assert(rpc.isConnected && processor.isActive && processor.networkId === networkId);
            const [server, info, dag] = await Promise.all([rpc.getServerInfo(), rpc.getInfo(), rpc.getBlockDagInfo()]);
            assert.equal(server.networkId, networkId);
            assert.equal(dag.network, networkId);
            assert.equal(server.isSynced, true);
            assert.equal(server.hasUtxoIndex, true);
            assert.equal(info.isSynced, true);
            assert.equal(info.isUtxoIndexed, true);
            assert.equal(hash(info.p2pId), peer);
            assert.match(dag.sink, /^[0-9a-f]{128}$/);
            assert(BigInt('0x' + dag.sink) > 0n && typeof dag.virtualDaaScore === 'bigint' && dag.virtualDaaScore > 0n);
            samples.push({sink: dag.sink, virtualDaa: String(dag.virtualDaaScore)});
            phase = encoding + '/disconnect-' + i;
            await rpc.disconnect();
            expected.push('disconnect');
            await expect(expected);
            assert.equal(rpc.isConnected, false);
        }
        return {encoding, transitions, samples};
    } finally {
        if (rpc.isConnected) await rpc.disconnect();
        await processor.stop();
    }
}

async function main(args) {
    assert.equal(args.length, 7);
    const [dir, revision, js, wasm, peer, jsonPort, borshPort] = args;
    assert.match(revision, /^[0-9a-f]{40}$/);
    for (const digest of [js, wasm, peer]) assert.match(digest, /^[0-9a-f]{64}$/);
    for (const p of [jsonPort, borshPort]) assert(/^[1-9]\d{0,4}$/.test(p) && Number(p) < 65536);
    assert.notEqual(jsonPort, borshPort);
    function check() {
        assert.equal(hash(readFileSync(resolve(dir, 'kaspa.js'))), js);
        assert.equal(hash(readFileSync(resolve(dir, 'kaspa_bg.wasm'))), wasm);
    }
    check();
    const api = require(resolve(dir, 'kaspa.js'));
    assert.equal(api.sourceCommit(), revision);
    const reads = [];
    for (const [encoding, port] of [['SerdeJson', jsonPort], ['Borsh', borshPort]]) {
        reads.push(await probe(api, encoding, port, peer));
    }
    check();
    return {networkId, revision, js, wasm, peer, reads, diagnosticOnly: true};
}

if (require.main === module) {
    const deadline = setTimeout(() => { console.error('timeout', phase); process.exit(2); }, 90000);
    main(process.argv.slice(2)).then(result => {
        clearTimeout(deadline);
        process.stdout.write(JSON.stringify(result) + '\n', () => process.exit(0));
    }).catch(error => {
        console.error(phase, error?.code || error?.name || 'RPC error', error?.stack?.match(/reconnect\.cjs:(\d+)/)?.[1]);
        process.exit(1);
    });
} else {
    module.exports = {probe, main};
}
