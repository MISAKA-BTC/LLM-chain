#!/usr/bin/env python3
"""Finite existing-clock controller. No Job, stage, certificate, signature or node lifecycle scheduler."""
import argparse
from contextlib import ExitStack,closing
import fcntl
import hashlib
import importlib
import json
import os
from pathlib import Path
import shutil
import signal
import sys
import time
sys.dont_write_bytecode=True
from controller_preparation_v1 import (CLOCK_ROOT,EV,FLEET_LOCK,FLOOR,HERE,NATIVE_LOCK,ROOT,
    checked,load_prepared,public_json,reference,topology_address)
from runtime_clock_ack_v1 import BoundClockAcknowledgements
from resident_permit_v1 import (bootstrap_packet_conflict,hash64,need,read_public_packet,
    resident_decision,uint)

COINBASE="01"+"00"*19
PORTS=tuple(range(38120,38124))

def encode(value):return (json.dumps(value,sort_keys=True,separators=(",",":"))+"\n").encode()
def save(path,value):
    with Path(path).open("xb") as f:f.write(encode(value))
    return reference(path)
def atomic(path,raw):
    path=Path(path);tmp=path.with_name("."+path.name+"."+str(os.getpid())+".tmp")
    created=False
    try:
        with tmp.open("xb") as f:
            created=True;f.write(raw);f.flush();os.fsync(f.fileno())
        os.replace(tmp,path)
    finally:
        if created and tmp.exists():tmp.unlink()
def absent(path):need(not Path(path).exists() and not Path(path).is_symlink(),"foreign live control file exists: "+str(path))

class OwnedPermit:
    """Only bytes written by this invocation may be replaced or parked."""
    def __init__(self,path,out):
        self.path=Path(path);self.out=Path(out);self.raw=None;self.attempted=set();self.writes=0;self.parks=[]
        absent(self.path)
    def check(self):
        if self.raw is None:absent(self.path)
        else:
            need(not self.path.is_symlink() and self.path.is_file()
                 and self.path.read_bytes()==self.raw,"live permit changed outside this controller")
    def put(self,value):
        self.check();raw=encode(value)
        if raw==self.raw:return
        self.attempted.add(raw) # Record ownership before rename, including interruption after it.
        atomic(self.path,raw);self.raw=raw;self.writes+=1
    def park(self,label):
        if not self.path.exists() and not self.path.is_symlink():
            self.raw=None;self.attempted.clear();return None
        need(not self.path.is_symlink() and self.path.is_file()
             and self.path.read_bytes() in self.attempted,"foreign permit preserved during cleanup")
        target=self.out/("permit-"+str(len(self.parks)+1).zfill(5)+"-"+label+".json")
        absent(target);os.replace(self.path,target)
        self.raw=None;self.attempted.clear()
        result=reference(target);self.parks.append(result);return result

def native_bound(inputs,head,templates):
    need(len(templates)==4,"four native templates required")
    clocks=[{"blue":t["header"]["blueScore"],"daa":t["header"]["daaScore"]} for t in templates]
    need(len({t["daa"] for t in clocks})==1,"four native next DAA scores differ")
    for t in clocks:
        need(uint(t["blue"]) and uint(t["daa"]) and t["blue"]==head["blue"]+1
             and t["daa"]>=head["daa"],"native template is not one forward selected edge")
        need(t["blue"]<inputs["beforeBlue"] and t["daa"]<inputs["beforeDaa"],
             "next native edge reaches an exclusive reviewed boundary")
    return clocks

def clock_target(origin,stamp,last,opens):
    need(all(uint(x) for x in (origin,stamp,last,opens)) and last>=origin,
         "invalid retained clock input")
    # This is the existing pace_to.py formula. No PALW period or Court term is changed.
    return min(opens+1,last+120000,origin+(stamp-origin)*100)

def empty_body(block):
    txs=block["transactions"]
    need(isinstance(txs,list) and len(txs)==1 and txs[0]["subnetworkId"]==COINBASE,
         "unexpected body in the two-edge adoption scope; hold without clearing or rollback")

def checkpoint(peers,observe,sink,inputs):
    obs=observe(peers,sink);head=obs["checkpoint"]
    need(all(head[k]==v for k,v in inputs["metadataAfter"].items()),"native genesis/params/schedule changed")
    need(all(n["sink"]==sink for n in obs["nodes"]),"selected head moved during native observation")
    need(head["blue"]<inputs["beforeBlue"] and head["daa"]<inputs["beforeDaa"],"native exclusive boundary reached")
    return obs

def body_receipt(peers,sink,mode):
    bodies=[p.call("getBlock",{"hash":sink,"includeTransactions":True})["block"] for p in peers]
    common=None;hashes=[]
    for b in bodies:
        need(b["header"]["hash"]==sink and b["verboseData"]["hash"]==sink
             and b["verboseData"]["isChainBlock"] is True and b["verboseData"]["isHeaderOnly"] is False,
             "full selected body is unavailable")
        if mode=="activation":empty_body(b)
        public={"header":b["header"],"transactions":b["transactions"]}
        need(common is None or common==public,"four native selected bodies differ")
        common=public;hashes.append(hashlib.sha256(encode(public)).hexdigest())
    return {"body":bodies[0],"fourNativeBodySha256":hashes}

def route(peers,inputs,mode,sink,virtual,next_daa):
    if mode=="canonical-setup":
        c=inputs["canonicalPacket"];packet,ref=read_public_packet(c["packet"]["path"])
        need(packet is not None and {k:ref[k] for k in ("path","sha256")}==c["packet"],
             "exact native canonical preparation packet changed or disappeared")
        need(packet.get("genesis")==inputs["metadataAfter"]["genesis"]
             and packet.get("pinned_block")==c["miningParent"]==inputs["initialParent"]["block"],
             "canonical packet changed its native initial parent")
        first=sink==c["miningParent"]
        permit={"sink":sink,"daa":virtual}
        if first:permit["requireLocalPaidPacket"]=True
        return {"permit":permit,"reason":"exact-initial-native-canonical-packet" if first else
                "ordinary-following-initial-native-edge","publicPacket":ref,
                "nativePreparation":c["nativeInspection"],"nativeTemplateDaa":next_daa,
                "nativeCanonicalAdmissionInferred":False}
    if mode in ("activation","lease-setup"):
        if mode=="activation":
            for peer in peers:
                pool=peer.call("getMempoolEntries",{"includeOrphanPool":False,"filterTransactionPool":False})
                need(pool["mempoolEntries"]==[],"current pool conflicts with an empty adoption edge")
        packets=[]
        for path in inputs["localPacketPaths"]:
            packet,ref=read_public_packet(path)
            need(not bootstrap_packet_conflict(packet,sink,next_daa),
                 "current local publication conflicts with ordinary-only initial setup")
            packets.append({"path":path,"observed":ref,"currentConflict":False})
        return {"permit":{"sink":sink,"daa":virtual},
                "reason":"finite-adoption-empty-edge" if mode=="activation" else "finite-native-lease-setup",
                "publicPackets":packets,"nativeTemplateDaa":next_daa}
    packet,ref=read_public_packet(inputs["publisher"]["packetPath"])
    result=resident_decision(packet,inputs["publisher"],inputs["metadataAfter"]["genesis"],sink,next_daa)
    result["permit"]["daa"]=virtual # Permit binds native virtual; envelope expiry uses native template DAA.
    result["nativeTemplateDaa"]=next_daa
    result["publicPacket"]=ref
    return result

def libraries():
    # Only the hash-pinned public helpers are imported, after load_prepared checks them.
    scripts=ROOT/"mac-devnet-2b67d21d6/scripts/drills"
    sys.path.insert(0,str(scripts))
    sys.path.insert(0,str(ROOT/"t12-candidate-88501446"))
    rpc=importlib.import_module("misaka_wrpc_json")
    fleet=importlib.import_module("palw_fleet_pin")
    clock=importlib.import_module("clock_acknowledgements")
    return rpc.WsRpc,fleet.observe,clock

def verify_runtime(prepared,reader,inputs):
    name="verify_activation_runtime" if prepared["mode"]=="activation" else "verify_controller_runtime"
    hook=getattr(reader,name,None);need(callable(hook),"current native runtime verification hook is absent")
    proof=hook(prepared["input"])
    need(proof.get("schema")=="same-four-minimal-running-runtime-verification-v1"
         and proof.get("status")=="PASS" and proof.get("nodeOperations")==0
         and proof.get("clockAcknowledgements")==inputs["clockAcknowledgements"]
         and proof.get("launchReceipt")==inputs["clockAcknowledgements"]["launchReceipt"],
         "current native runtime/log provenance differs")
    for name in ("runtimeOperation","launchReceipt","processProof"):checked(proof[name])
    return proof

def run(prepared,reader,inputs,out,permit):
    WsRpc,observe,clock_api=libraries()
    v=CLOCK_ROOT;clock=v/"clock.json";reply=v/"heartbeat-slot.json"
    origin=public_json(inputs["clockLineage"]["origin"])
    need(uint(origin),"existing clock origin is not the original finite integer")
    genesis=inputs["metadataAfter"]["genesis"];mode=prepared["mode"]
    topology=public_json(inputs["topology"])
    address=topology_address(topology)
    state,_=read_public_packet(clock)
    need(set(state)=={"version","genesis","timestampMs"} and type(state["version"]) is int
         and state["version"]==1 and state["genesis"]==genesis and uint(state["timestampMs"])
         and state["timestampMs"]>=origin,"retained clock state/lineage differs")
    last=state["timestampMs"];clock_before=save(out/"clock-before.json",state)
    acks=BoundClockAcknowledgements(clock_api,inputs["clockAcknowledgements"])
    t0=time.monotonic();start_ms=last;seen=t0;initial=inputs["initialParent"]
    head=None;previous=None;edges=[];routes=[];route_key=None;clock_writes=0;markers={}
    last_obs=None;ack_receipts=[]
    def write_clock(target):
        nonlocal last,clock_writes
        actual,_=read_public_packet(clock)
        need(actual=={"version":1,"genesis":genesis,"timestampMs":last},"clock changed outside retained controller")
        need(last<target<=last+120000 and uint(target),"clock is not one bounded forward command")
        if not acks.at(last):return
        ack_receipts.append(save(out/("clock-ack-"+str(len(ack_receipts)+1).zfill(5)+".json"),acks.last_evidence))
        atomic(clock,encode({"version":1,"genesis":genesis,"timestampMs":target}))
        last=target;clock_writes+=1
    def request_slot(sink,daa):
        path=v/("heartbeat-slot-"+sink+"-"+str(daa)+".request")
        if not path.exists():
            with path.open("xb"):pass
            s=path.stat();markers[path]=(s.st_dev,s.st_ino)
        else:need(not path.is_symlink() and path.is_file(),"invalid slot request path")
        return path
    try:
        with ExitStack() as stack:
            peers=[stack.enter_context(closing(WsRpc(port=port,timeout=8))) for port in PORTS]
            for p in peers:
                need(p.call("getInfo")["isSynced"] is True and p.call("getConnectedPeerInfo")["peerInfo"],
                     "four native peers must already be synchronized; no startup override")
            while True:
                need(time.monotonic()-t0<inputs["maxWallSeconds"],"finite wall budget exhausted")
                need(time.monotonic()-seen<=240,"selected tip stalled")
                need(shutil.disk_usage(v).free>=FLOOR,"retained disk reserve exhausted")
                absent(v/"floor-parent");permit.check()
                dags=[p.call("getBlockDagInfo") for p in peers]
                sink=dags[0]["sink"];virtual=dags[0]["virtualDaaScore"]
                need(hash64(sink) and uint(virtual),"invalid native current parent")
                if any((d["sink"],d["virtualDaaScore"])!=(sink,virtual) for d in dags):
                    time.sleep(.06);continue
                if sink!=previous:
                    permit.park("observed-edge")
                    obs=checkpoint(peers,observe,sink,inputs);current=obs["checkpoint"]
                    if previous is None:
                        need({k:current[k] for k in ("block","blue","daa")}==initial,
                             "actual native initial parent differs from verified public inputs")
                        save(out/"before.json",obs)
                    else:
                        need(current["parent"]==previous and current["blue"]==head["blue"]+1
                             and current["daa"]>=head["daa"],"selected suffix is not one forward native edge")
                        body=body_receipt(peers,sink,mode)
                        edge={"index":len(edges)+1,"after":obs,"body":body,
                              "nativeAcceptanceOfJobsOrWorkInferred":False}
                        if mode=="activation":
                            proof=reader.verify_activation_edge(prepared["input"],{"block":sink},len(edges)+1)
                            need(proof["checkpoint"]=={k:current[k] for k in ("block","blue","daa")},
                                 "native activation hook returned another child")
                            edge["activationProof"]=save(out/("activation-proof-"+str(len(edges)+1)+".json"),proof)
                        ref=save(out/("edge-"+str(len(edges)+1).zfill(4)+".json"),edge);edges.append(ref)
                        print(json.dumps({"edge":len(edges),"checkpoint":current,"evidence":ref}),flush=True)
                    previous=sink;head=current;last_obs=obs;seen=time.monotonic();route_key=None
                    if len(edges)==inputs["allowedChildren"]:break
                need(virtual>=head["daa"] and virtual<inputs["beforeDaa"],"native virtual DAA is outside reviewed bounds")
                templates=[p.call("getBlockTemplate",{"payAddress":address,"extraData":[]})["block"] for p in peers]
                clocks=native_bound(inputs,head,templates)
                if mode=="activation":
                    for t in templates:empty_body(t)
                decision=route(peers,inputs,mode,sink,virtual,clocks[0]["daa"])
                # Same-parent publication is re-read on every pass: a newly written
                # current envelope may promote an ordinary permit without a stage selector.
                fresh=[p.call("getBlockDagInfo") for p in peers]
                if any((d["sink"],d["virtualDaaScore"])!=(sink,virtual) for d in fresh):
                    time.sleep(.06);continue
                marker=request_slot(sink,virtual)
                permit.put(decision["permit"])
                key=encode(decision)
                if key!=route_key:
                    ref=save(out/("route-"+str(len(routes)+1).zfill(5)+".json"),
                             {"parent":head,"virtualDaa":virtual,"decision":decision})
                    routes.append(ref);route_key=key
                slot,_=read_public_packet(reply)
                if slot is not None and (slot.get("sink"),slot.get("daa"))==(sink,virtual):
                    need(uint(slot.get("opensMs")),"native slot report has an invalid opening time")
                    now=time.monotonic();stamp=time.time_ns()//1000000
                    target=clock_target(origin,stamp,last,slot["opensMs"])
                    if target>last and target<=start_ms+(now-t0)*prepared["rate"]*1000:
                        write_clock(target)
                    elif target<=last and not marker.exists():request_slot(sink,virtual)
                time.sleep(.06)
            final=checkpoint(peers,observe,previous,inputs)
            need(final["checkpoint"]==last_obs["checkpoint"],"selected head drift after finite target")
        checked(inputs["clockLineage"]["origin"]);acks.assert_current()
        return {"status":"PASS_FINITE_NATIVE_EDGES","selectedChildren":len(edges),"edges":edges,
                "after":save(out/"after.json",final),"routes":routes,"clockBefore":clock_before,
                "clockAfter":save(out/"clock-after.json",{"version":1,"genesis":genesis,"timestampMs":last}),
                "clockWrites":clock_writes,"clockOrigin":inputs["clockLineage"]["origin"],
                "currentProcessClockAcknowledgements":ack_receipts,
                "nativeJobWorkAcceptance":"NOT_INFERRED",
                "schedule":"unchanged native params/schedule and original clock lineage"}
    finally:
        # Never remove somebody else's request or restore the clock.
        for path,identity in markers.items():
            if path.exists():
                s=path.lstat()
                if (s.st_dev,s.st_ino)==identity and not path.is_symlink() and path.is_file() and path.stat().st_size==0:
                    path.unlink()

def interrupted(signum,frame):raise RuntimeError("finite controller interrupted by signal "+str(signum))

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("action",choices=("execute",))
    p.add_argument("--prepared",nargs=2,required=True,metavar=("PATH","SHA256"))
    p.add_argument("--out",type=Path,required=True);a=p.parse_args()
    need(__debug__ and sys.version_info>=(3,11) and sys.platform=="darwin","unoptimized Python 3.11+ on authorized Mac required")
    os.umask(0o077)
    prepared_ref=dict(zip(("path","sha256"),a.prepared))
    prepared,reader,inputs=load_prepared(prepared_ref)
    need(a.out.is_absolute() and a.out.parent.resolve(strict=True)==HERE and not a.out.exists(),
         "new direct controller evidence directory required")
    with ExitStack() as stack:
        for path,mode in ((NATIVE_LOCK,"r"),(FLEET_LOCK,"r"),(CLOCK_ROOT/"pace.lock","a")):
            handle=stack.enter_context(Path(path).open(mode));fcntl.flock(handle,fcntl.LOCK_EX|fcntl.LOCK_NB)
        prepared,reader,inputs=load_prepared(prepared_ref)
        absent(CLOCK_ROOT/"floor-parent");absent(CLOCK_ROOT/"heartbeat-permit.json")
        a.out.mkdir(mode=0o700)
        save(a.out/"intent.json",{"schema":"same-four-minimal-finite-controller-intent-v1",
             "prepared":prepared_ref,"controllerInputs":inputs,"manualJobOrStageOperations":0,
             "nativeCpuMiningRetained":True,"startsOrStopsNonceHelper":False})
        permit=OwnedPermit(CLOCK_ROOT/"heartbeat-permit.json",a.out)
        result=None;error=None;cleanup=None;runtime_proof=None;phase="verifying-current-native-runtime"
        old={s:signal.getsignal(s) for s in (signal.SIGALRM,signal.SIGTERM,signal.SIGINT)}
        for s in old:signal.signal(s,interrupted)
        signal.setitimer(signal.ITIMER_REAL,inputs["maxWallSeconds"])
        try:
            runtime_proof=save(a.out/"runtime-verification.json",verify_runtime(prepared,reader,inputs))
            phase="finite-native-clock";result=run(prepared,reader,inputs,a.out,permit)
        except BaseException as e:error=e
        finally:
            signal.setitimer(signal.ITIMER_REAL,0)
            try:cleanup=permit.park("final")
            except BaseException as e:
                if error is None:error=e
                cleanup={"error":str(e),"foreignControlFilePreserved":True}
            for s,handler in old.items():signal.signal(s,handler)
        receipt={"schema":"same-four-minimal-finite-controller-operation-v1","prepared":prepared_ref,
                 "status":"HOLD" if error is not None else result["status"],"result":result,
                 "runtimeVerification":runtime_proof,"lastPhase":phase,
                 "error":None if error is None else {"type":type(error).__name__,"message":str(error)},
                 "permitWrites":permit.writes,"parkedOwnedPermits":permit.parks,"finalCleanup":cleanup,
                 "capturedEdges":[reference(p) for p in sorted(a.out.glob("edge-*.json"))],
                 "permitAbsent":not (CLOCK_ROOT/"heartbeat-permit.json").exists(),
                 "startsOrStopsNodes":0,"startsOrStopsNonceHelper":0,"signatures":0,"submissions":0,
                 "manualJobs":0,"manualCertificates":0,"manualRoleStages":0,"poolClears":0,"journalClears":0,
                 "clockOriginChanges":0,"profileChanges":0,"automaticRetry":False,"automaticRollback":False,
                 "nativeJobWorkAcceptance":"NOT_INFERRED"}
        print(json.dumps({"operation":save(a.out/"operation.json",receipt)}),flush=True)
        if error is not None:raise error

if __name__=="__main__":main()
