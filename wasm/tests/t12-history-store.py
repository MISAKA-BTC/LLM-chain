"""Run in an isolated Chrome profile with a web binding of t12-history-store.rs."""
import runpy,sys
from pathlib import Path
p=Path(sys.argv[1])
test=runpy.run_path(str(Path(__file__).with_name('t12-unsigned-browser.py')))
driver=b"""
let state="load";
try {
const {default:init,probe_history,legacy_seed,legacy_name,legacy_id}=await import('./kaspa.js');
await init();state='storage';
const version=VERSION;
const name=legacy_name(),id=legacy_id(),data=legacy_seed();
if(version){
await new Promise((resolve,reject)=>{
const q=indexedDB.open(name,version);
q.onupgradeneeded=()=>{
const st=q.result.createObjectStore("transactions");
for(const key of ["id","timestamp","data"])st.createIndex(key,key,{unique:true});
st.add({id,data,timestamp:version===1?123:new Date(123456)},id)
};
q.onerror=()=>reject(q.error);q.onsuccess=()=>{q.result.close();resolve()}
});
}
const res=await probe_history(false,!!version);
if(res==="pass"){
await new Promise((resolve,reject)=>{
const q=indexedDB.open(name);
q.onerror=()=>reject(q.error);
q.onsuccess=()=>{
const db=q.result;
const store=db.transaction('transactions').objectStore('transactions');
if(db.version!==3||store.index("timestamp").unique||!store.index("id").unique)return reject();
store.get(id).onsuccess=e=>{
const row=e.target.result;
db.close();
if(row.timestamp.getTime()!==123456||row.data.length!==data.length||!row.data.every((b,i)=>b===data[i]))return reject();
resolve()
}
}
})
}

state=res.split(':')[0];
} catch(e){state='trap'}
document.getElementById('result').textContent=state==='pass'?state:'fail:'+state;
await fetch('./finish')
"""
for v in [0,2,1]:
    r=test['compare']('/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',[(p/f).read_bytes() for f in ('kaspa.js','kaspa_bg.wasm')],b'{}',driver.replace(b'VERSION',str(v).encode()),success='pass',extra_stages=('legacy','missing','insert','note','timestamp','read','range','duplicate'))
    print('IndexedDB',v,r)
    assert r=='pass'
