// Offline Node SDK scan. Supply the five-reward input, SDK directory and normal, short or long.
'use strict';
const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const {createHash} = require('node:crypto');
const {connect, until, delay} = require('./t12-wallet-rollback.cjs');
const bytes = readFileSync(process.argv[2]);
assert.equal(createHash('sha256').update(bytes).digest('hex'), 'b41e1156ff22ee59ea5f462a5132a39e56371b7fae20355c0b58da41daf3ec14');
const [seed] = JSON.parse(bytes);
const mode = process.argv[4];
assert(['normal', 'short', 'long'].includes(mode));
const count = mode === 'normal' ? 2005 : 5;
const inputs = Array.from({length:count}, (_,i) => ({
    address:seed.address, outpoint:{transactionId:(i+1).toString(16).padStart(128,'0'), index:0},
    utxoEntry:{...seed.utxoEntry,blockDaaScore:30659 + i%19}
}));
async function run() {
    const calls = [], seen = new Map(), errors = [];
    function times(scores) {
        calls.push(scores.length);
        const result = scores.map(x=>1700000000000+x);
        if (mode === 'short') result.pop();
        if (mode === 'long') result.push(0);
        return result;
    }
    let failure;
    const {api,accounts:[ctx]} = await connect(inputs,31651,({type,data})=>{
        try {
            if (type === 'error') errors.push(type);
            if (type !== 'discovery') return;
            const id = String(data.id);
            assert(!seen.has(id));
            assert.equal(BigInt(data.unixtimeMsec),1700000000000n+BigInt(data.blockDaaScore));
            assert.equal(data.maturityProgress(BigInt(data.blockDaaScore)+290n),'29');
            seen.set(id,Number(data.blockDaaScore));
        } catch(e) { failure = e; }
    },count,times);
    assert.equal(api.sourceCommit(),process.env.RUSTY_KASPA_EXPECTED_COMMIT);
    await ctx.trackAddresses([seed.address]);
    await until(()=>failure || ctx.balance?.palwLocksKnown);
    await delay(80);
    if (failure) throw failure;
    assert.equal(ctx.getPending().length,count);
    assert.equal(ctx.matureLength,0);
    assert.equal(ctx.balance.pending,BigInt(seed.utxoEntry.amount)*BigInt(count));
    if (mode === 'normal') {
        assert.deepEqual(calls,[...Array(15).fill(128),85]);
        assert.equal(errors.length,0);
        assert.equal(seen.size,count);
        for (const row of inputs) assert.equal(seen.get(row.outpoint.transactionId),row.utxoEntry.blockDaaScore);
    } else {
        assert.deepEqual(calls,[5]);
        assert.equal(errors.length,1);
        assert.equal(seen.size,0);
    }
    console.log(JSON.stringify({mode,count,calls,discovered:seen.size,errors:errors.length}));
}
setTimeout(()=>process.exit(2),30000);
run().then(()=>process.exit(0),e=>{console.error(e.stack.slice(0,400));process.exit(1)});
