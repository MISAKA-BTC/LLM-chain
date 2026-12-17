// Node 24+. Offline replay of the five accrual43 Worker outputs with clear PALW locks.
'use strict';
const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const {createHash} = require('node:crypto');
const {connect, advance, until, delay, key, counters} = require('./t12-wallet-rollback.cjs');
const bytes = readFileSync(process.argv[2]);
assert.equal(createHash('sha256').update(bytes).digest('hex'), 'b41e1156ff22ee59ea5f462a5132a39e56371b7fae20355c0b58da41daf3ec14');
const inputs = JSON.parse(bytes);
const keys = rows => rows.map(x => key(x.outpoint)).sort();
const sum = rows => rows.reduce((s,x) => s + BigInt(x.utxoEntry.amount),0n);
const seq = [31658,31659,31660,31661,31662,31663,31664,31665,31664,31663,31662,31661,31660,31659,31658,30658,31665];
async function run() {
    const errors = [];
    const records = [];
    let balance;
    const {api,accounts:[ctx]} = await connect(inputs, seq[0], ({type,data}) => {
        if (type === 'balance') balance=data.balance;
        if (['disconnect','error','utxo-proc-error'].includes(type)) errors.push(type);
        if (['pending','maturity','stasis'].includes(type)) records.push({type, data});
    }, 5);
    assert.equal(api.sourceCommit(), process.env.RUSTY_KASPA_EXPECTED_COMMIT);
    await ctx.trackAddresses([inputs[0].address],BigInt(seq[0]));
    await until(() => ctx.balance?.palwLocksKnown && ctx.getPending().length === 5);
    const observed = [];
    for (const [i,daa] of seq.entries()) {
        if (i) await advance(daa);
        await delay(50);
        assert.deepEqual(errors,[]);
        const age = x => daa - x.utxoEntry.blockDaaScore;
        const m = inputs.filter(x => age(x)>=1000);
        const p = inputs.filter(x => age(x)>=500 && age(x)<1000);
        assert.deepEqual(keys(ctx.getPending()),keys(p));
        assert.equal(ctx.matureLength,m.length);
        assert.deepEqual(keys(ctx.getMatureRange(0,5)),keys(m));
        const b=ctx.balance;
        assert(b.palwLocksKnown);
        assert.deepEqual([b.pending,b.mature,b.matureTotal,b.matureRestricted,balance.stasisUtxoCount],
                         [sum(p),sum(m),sum(m),0n,5-p.length-m.length]);
        observed.push([daa,m.length,Number(b.mature)]);
    }
    assert.equal(records.length,15);
    assert.equal(records.filter(x => x.type === 'stasis').length,5);
    for (const {data} of records) {
        const born = BigInt(data.blockDaaScore);
        const progress = [290n,999n,1000n,-1n].map(delta => data.maturityProgress(born+delta));
        assert.deepEqual(progress,['29','99','','0']);
    }
    console.log(JSON.stringify({observed, events:records.length, ...counters()}));
}
setTimeout(()=>process.exit(2),25000);
run().then(()=>process.exit(0), e=>{console.error(e.stack.slice(0,400));process.exit(1)});
