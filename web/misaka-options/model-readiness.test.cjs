const assert = require('node:assert/strict');
const {classify,seatCount,cell,panelCell,refresh} = require('./model-readiness.js');
const id = 'a'.repeat(128), parent = 'f'.repeat(128), bond = 'd'.repeat(128)+':0';
const model = {available:true,found:true,classId:id,readySeats:8,requiredReadySeats:7,registryState:'Active'};
const admissionFor = (classId, miningAuthorized = true) => ({kind:'palwMad2Admission',selectedBlock:parent,selectedDaa:30467,
  nowDaa:30468,commonAdmissionActive:true,model:{model:classId,miningAuthorized}});
const admissionReply = view => ({available:true,found:true,nowDaa:view.nowDaa,viewJson:JSON.stringify(view)});
const permitFor = (classId, changes = {}) => ({available:true,bondKnown:true,notReadyReason:'',classId,daaScore:30468,
  chainPoint:parent,lockedBondOutpoints:[bond],...changes});
const decision = (m, facts, economics, complete, admission = admissionFor(id)) =>
  classify(m, facts.map(facts => ({facts,bond})), economics, complete, admission, id);
assert.equal(decision(model,[permitFor(id)],{claimsFinal:0},true).label,'Ready');
assert.equal(decision(model,[permitFor(id)],{claimsFinal:0},true).history,'Final 0');
assert.equal(decision({...model,readySeats:0},[permitFor(id,{notReadyReason:'class not admitting'})],{claimsFinal:0},true).label,'Not ready');
assert.equal(decision({...model,readySeats:0},[permitFor(id)],{claimsFinal:0},true).label,'Ready'); // Floor: no Panel quorum gate.
assert.equal(decision(model,[permitFor(id,{bondKnown:false})],null,true).label,'Registered only');
assert.equal(decision(null,[],null,false).label,'Unknown');
assert.equal(decision({available:true,found:false},[permitFor(id)],null,true).label,'Unknown');
const held = decision(model,[permitFor(id,{notReadyReason:'epoch budget exhausted'})],
  {ledger:{available:true,finals:12,producerNamedSompi:'5'}},true);
assert.equal(held.label,'Not ready');
assert.equal(held.history,'Final 12 · reward recorded');
assert.equal(decision(model,[],null,false).label,'Unknown');
assert.equal(decision(model,[],{ledger:{available:false,finals:99},claimsFinal:2},true).history,'Final 2');
assert.equal(decision(model,[permitFor(id)],null,true,admissionFor(id,false)).label,'Not ready');
assert.equal(decision(model,[permitFor(id)],null,true,null).label,'Unknown');
const oldReply = admissionFor(id,false);
delete oldReply.commonAdmissionActive;
assert.equal(decision(model,[permitFor(id)],null,true,oldReply).label,'Unknown');
const prior = {...oldReply,commonAdmissionActive:false};
assert.equal(decision(model,[permitFor(id)],null,true,prior).label,'Ready');
assert.equal(decision(model,[permitFor(id,{chainPoint:'1'.repeat(128)})],null,false,prior).label,'Unknown');
assert.equal(decision(model,[permitFor(id,{notReadyReason:'retired'})],null,true,prior).label,'Not ready');
assert.equal(decision(model,[permitFor(id)],null,true,admissionFor('b'.repeat(128))).label,'Unknown');
for (const mismatched of [{lockedBondOutpoints:['e'.repeat(128)+':0']},{lockedBondOutpoints:[]},
  {chainPoint:'0'.repeat(128)},{daaScore:30469},{classId:'b'.repeat(128)}]) {
  assert.notEqual(decision(model,[permitFor(id,mismatched)],null,false).label,'Ready');
}
assert.equal(seatCount(model),8);
assert.equal(seatCount({...model,readySeats:0}),0);
assert.equal(seatCount({...model,readySeats:null}),null);
assert.equal(seatCount({...model,available:false}),null);
assert.equal(seatCount({...model,readySeats:'8'}),null);
assert.equal(seatCount({...model,readySeats:-1}),null);
(async () => {
  const rec = {classId:id};
  await refresh([rec], async method => {
    if (method === 'getPalwModel') return {...model,readySeats:0};
    if (method === 'getPalwPanelSeats') return {available:true,seats:[]};
    if (method === 'getPalwClassPanelStatus') return {available:true,found:true,status:{panelSize:1,requiredReadySeats:0}};
    return {available:true,classes:[]};
  });
  assert.match(panelCell(rec),/>0<\/span>/);
  assert.match(panelCell(rec),/Registry profile threshold 7/);
  assert.match(panelCell(rec),/Seats per new Panel 1/);
  assert.match(panelCell(rec),/Pre-ready seats required for this Panel profile 0/);
  const missing = {classId:'b'.repeat(128)};
  await refresh([missing], async () => { throw new Error('RPC down'); });
  assert.match(panelCell(missing),/>—<\/span>/);
  const floor = {classId:'c'.repeat(128)};
  let asked = false;
  const denied = {classId:'e'.repeat(128)};
  await refresh([floor,denied], async (method, params) => {
    if (method === 'getPalwModel') return {...model,classId:params.classId,readySeats:0};
    if (method === 'getPalwPanelSeats') return {available:true,seats:[{bondOutpoint:bond}]};
    if (method === 'getPalwFenceSchedule') {
      assert.equal(params.view,'mad2-admission');
      return admissionReply(admissionFor(params.key,params.key === floor.classId));
    }
    if (method === 'getPalwProducerFacts') {
      assert.deepEqual(params,{classId:floor.classId,bondTransactionId:'d'.repeat(128),bondIndex:0,withBond:true});
      asked=true;
      return permitFor(floor.classId);
    }
    return {available:true,classes:[]};
  });
  assert.equal(asked,true);
  assert.match(cell(floor),/>Ready<\/span>/);
  assert.match(cell(denied),/>Not ready<\/span>/);
  const legacy = {classId:'9'.repeat(128)};
  await refresh([legacy], async (method, params) => {
    if (method === 'getPalwModel') return {...model,classId:params.classId};
    if (method === 'getPalwPanelSeats') return {available:true,seats:[{bondOutpoint:bond}]};
    if (method === 'getPalwFenceSchedule') return admissionReply({...admissionFor(legacy.classId,false),commonAdmissionActive:false});
    if (method === 'getPalwProducerFacts') return permitFor(legacy.classId);
    return {available:true,classes:[]};
  });
  assert.match(cell(legacy),/>Ready<\/span>/);
  assert.match(cell(legacy),/prior contract/);
  console.log('model readiness: eligibility, Final history and Panel count tests passed');
})().catch(error => { console.error(error); process.exitCode = 1; });
