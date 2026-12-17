#!/usr/bin/env python3
"""Public-input preparation. This module never operates nodes, clocks, keys or funding."""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import sys
sys.dont_write_bytecode=True
from resident_permit_v1 import need,hash64,uint,unique_fields
from runtime_clock_ack_v1 import validate_ack_projection

ROOT=Path("/Users/wata/Downloads/palw-testnet-work")
EV=ROOT/"rdc-c462-completion-evidence-20261210"
HERE=Path(__file__).resolve().parent
CLOCK_ROOT=ROOT/"mac-devnet-short-court-rolling-three/variable-clock"
NATIVE_LOCK=ROOT/"mac-devnet-2b67d21d6/target/.palw-native-validation.lock"
FLEET_LOCK=ROOT/"t12-candidate-88501446/rdc-p2-live-blue3710/r13-operations/fleet.lock"
FLOOR=24719239750
DEPENDENCIES={
 str(ROOT/"mac-devnet-short-court-rolling-three/pace_to.py"):
  "7bcbf65e2f7c2af1b7a4f63e5702e4d29baca7a029f0e6008ce200e197695b12",
 str(ROOT/"t12-candidate-88501446/clock_acknowledgements.py"):
  "dd51739bc137e977fe739ca6dfd8bbf5f748bb989a72da3e63432dbdcdc55336",
 str(ROOT/"mac-devnet-2b67d21d6/scripts/drills/palw_fleet_pin.py"):
  "bd9e47f76931ee66882a4497dddf5f412551ba3c1ab9fa6cc77b295e7474d578",
 str(ROOT/"mac-devnet-2b67d21d6/scripts/drills/misaka_wrpc_json.py"):
  "abc03536262f13fe812f01b111f8ea7b27fd8fa1d1f2d9c364c31517d94811ad",
 str(ROOT/"mac-devnet-2b67d21d6/scripts/drills/protected_claim_observation.py"):
  "1d95fc6f19d08653e36465efc92bfb4ef212e776f0cb9962255fcefa346c3625",
 str(ROOT/"mac-devnet-2b67d21d6/scripts/drills/rfc12_acceptance_observe.py"):
  "ae0fc02c8703f7bdcb91b02bf0fae8845053540237b1fce64fc570904842a405",
 str(ROOT/"mac-devnet-2b67d21d6/scripts/drills/rfc12_acceptance_judgement.py"):
  "330da3f4fcb2673e53f63f59c93d1b6393fa34606630c4feb4434af9fd6b97d8",
 str(ROOT/"mac-devnet-2b67d21d6/scripts/drills/rfc06_exec_origin_coverage.py"):
  "5f8b9ceb0855b37dee67e37de7e807eeda7d7911112340dcd60d9d2e44771a28",
 str(ROOT/"rdc-same-claim-settlement-20261210/advance_same_claim_current.py"):
  "984c1840770133d7e3351c77fb93139d9516b311b08f6daf6a0267bf3118f202",
}
REQUIREMENTS={
 "schema":"same-four-minimal-controller-input-requirements-v1",
 "activation":{
  "reader":"load_activation_step({path,sha256})",
  "readerOutputSchema":"same-four-minimal-activation-step-v1",
  "edgeHook":"verify_activation_edge(step_ref,{block:actualSelectedHash},index)",
  "children":2,"localPaidPacketPermission":False,
  "needs":["real reviewed source/anchor and descriptor","same-four restart/native startup receipt",
           "actual unchanged clock origin reference","current local-packet/publication conflict review",
           "native first-child and proof-child verification via the edge hook"],
 },
 "leaseSetup":{
  "reader":"load_lease_setup_controller({path,sha256})",
  "readerOutputSchema":"same-four-minimal-lease-setup-controller-inputs-v1",
  "localPaidPacketPermission":False,
  "readyForResidentMining":False,
  "needs":["authenticated adoption/reopen context","actual finite core-authority inspection receipts",
           "ordinary holder installation/launch evidence","finite native child/blue/DAA/wall bounds"],
  "purpose":"native ordinary worker submits the initial lease; controller only advances bounded ordinary edges",
  "automaticResidentPromotion":False,
 },
 "canonicalSetup":{
  "reader":"load_canonical_setup_controller({path,sha256})",
  "readerOutputSchema":"same-four-minimal-canonical-setup-controller-inputs-v1",
  "needs":["actual native prepare-mad2-model-proposal command/stdout/request/packet receipt",
           "exact current pinned parent and producer environment packet path",
           "native adopted profile and finite deadline/fee scope","actual finite setup runtime receipt"],
  "permission":"exact pinned native preparation packet only at the initial parent; following edges are ordinary",
  "nativeInspectionMeaning":"actual native preparation receipt; no separate packet-inspect CLI is assumed",
  "readyForResidentMining":False,"canonicalAdmissionInferred":False,
 },
 "resident":{
  "reader":"load_resident_controller({path,sha256}) — post-adoption ready validator required",
  "readerOutputSchema":"same-four-minimal-resident-controller-inputs-v1",
  "initialActivationContextIsInsufficient":True,
  "needs":["actual post-adoption source anchor","workerRuntime installation receipt",
           "finite native authority inspection receipts","resident publication settings/configuration ID",
           "producer environment packet-path binding","same-four node/binary/profile binding",
           "finite native blue/DAA/children/wall bounds","actual heartbeat/permit/clock/nonce environment binding; native CPU mining remains available"],
 },
 "clockAcknowledgements":{
  "required":"actual current launch receipt, four PID/lstart values, log paths/device/inode/start offsets, native clock-start/ack line fences",
  "retainedParser":"clock_acknowledgements.py, unchanged; paths/offsets are bound by runtime_clock_ack_v1.py",
  "oldProcessAcknowledgementsAllowed":False,
  "runtimeHook":"verify_activation_runtime(input_ref) or verify_controller_runtime(input_ref)",
 },
 "controllerCreatesJobsCertificatesRoleStagesOrSignatures":False,
 "allRuntimeOperationsDuringPreparation":0,
}

def sha(path):
    with Path(path).open("rb") as f:return hashlib.file_digest(f,"sha256").hexdigest()

def reference(path):
    path=Path(path).resolve(strict=True)
    return {"path":str(path),"sha256":sha(path)}

def checked(item):
    need(isinstance(item,dict) and set(item)=={"path","sha256"},"exact public reference required")
    path=Path(item["path"])
    need(path.is_absolute() and path.is_file() and not path.is_symlink()
         and path.resolve(strict=True)==path
         and isinstance(item["sha256"],str) and re.fullmatch("[0-9a-f]{64}",item["sha256"])
         and sha(path)==item["sha256"],"changed/noncanonical public reference")
    return path

def public_json(item):
    path=checked(item)
    need(path.suffix==".json","public JSON receipt/configuration required")
    return json.loads(path.read_bytes(),object_pairs_hook=unique_fields)

def reader(item):
    path=checked(item)
    need(path.suffix==".py" and (path.is_relative_to(EV) or path==HERE/"setup/minimal_worker_setup_v1.py"),"reviewed external public context reader required")
    spec=importlib.util.spec_from_file_location("reviewed_minimal_context_"+item["sha256"][:16],path)
    module=importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

def topology_address(topology):
    need(isinstance(topology,dict) and isinstance(topology.get("node"),list)
         and len(topology["node"])==4,"same four-node topology required")
    rows=topology["node"]
    need([r["seat"] for r in rows]==[1,2,3,4]
         and [r["ports"]["json"] for r in rows]==list(range(38120,38124)),
         "retained same-four seats/RPC ports changed")
    producers=[]
    for row in rows:
        matches=[a.split("=",1)[1] for a in row["argv"] if a.startswith("--palw-heartbeat-miner-address=")]
        need(len(matches)<=1 and "--palw-heartbeat-miner-address" not in row["argv"],
             "ambiguous native heartbeat producer address")
        if matches:
            need(matches[0],"empty heartbeat producer address")
            producers.append((row["seat"],matches[0]))
    need(len(producers)==1 and producers[0][0]==1,"retained single native heartbeat producer changed")
    return producers[0][1]

def validate_inputs(value,mode):
    required={"initialParent","metadataAfter","nodeBinary","topology","clockLineage","nativeValidationLock",
              "fleetLock","beforeBlue","beforeDaa","maxWallSeconds","allowedChildren","allowLocalPaidPacket",
              "localPacketPaths","clockAcknowledgements"}
    need(isinstance(value,dict) and required<=set(value),"incomplete verified controller projection")
    parent=value["initialParent"];meta=value["metadataAfter"]
    need(set(parent)=={"block","blue","daa"} and hash64(parent["block"])
         and uint(parent["blue"]) and uint(parent["daa"]),"exact native initial parent required")
    need(set(meta)=={"genesis","params","schedule"} and hash64(meta["genesis"])
         and all(isinstance(meta[n],str) and re.fullmatch("[0-9a-f]{64}",meta[n])
                 and int(meta[n],16) for n in ("params","schedule")),"exact native metadata required")
    need(type(value["allowedChildren"]) is int and 1<=value["allowedChildren"]<=4096,
         "finite native edge budget required")
    need(type(value["maxWallSeconds"]) is int and 30<=value["maxWallSeconds"]<=7200,
         "finite retained wall budget required")
    need(uint(value["beforeBlue"]) and uint(value["beforeDaa"])
         and parent["blue"]+value["allowedChildren"]<value["beforeBlue"]
         and parent["daa"]<value["beforeDaa"],"exclusive native bounds exhausted")
    need(value["nativeValidationLock"]==str(NATIVE_LOCK) and value["fleetLock"]==str(FLEET_LOCK),
         "shared native/fleet locks changed")
    lineage=value["clockLineage"]
    need(isinstance(lineage,dict) and lineage.get("runRoot")==str(CLOCK_ROOT)
         and lineage.get("origin",{}).get("path")==str(CLOCK_ROOT/"origin.json"),
         "existing clock root/origin lineage required")
    checked(lineage["origin"]);checked(value["nodeBinary"])
    topology=public_json(value["topology"])
    topology_address(topology)
    validate_ack_projection(value["clockAcknowledgements"])
    checked(value["clockAcknowledgements"]["launchReceipt"])
    paths=value["localPacketPaths"]
    need(isinstance(paths,list) and len(paths)==len(set(paths))<=4,"exact installed public local packet paths required")
    for text in paths:
        p=Path(text)
        need(p.is_absolute() and p.suffix==".json" and p.parent.resolve(strict=True)==p.parent,
             "noncanonical public local packet path")
    if mode in ("activation","lease-setup"):
        need(value["allowLocalPaidPacket"] is False and value.get("publisher") is None,
             "initial setup cannot grant resident publication authority")
        if mode=="activation":need(value["allowedChildren"]==2,"adoption requires exactly two native children")
    elif mode=="canonical-setup":
        need(value["allowLocalPaidPacket"] is True and value.get("publisher") is None,
             "canonical setup has no general resident publication authority")
        c=value.get("canonicalPacket")
        need(isinstance(c,dict) and set(c)=={"packet","nativeInspection","miningParent"}
             and c["miningParent"]==parent["block"],"exact native initial canonical packet required")
        packet=public_json(c["packet"]);checked(c["nativeInspection"])
        need(paths==[c["packet"]["path"]] and packet.get("genesis")==meta["genesis"]
             and packet.get("pinned_block")==parent["block"] and hash64(packet.get("source_parent"))
             and packet["source_parent"]!=parent["block"]
             and isinstance(packet.get("model_admission"),dict)
             and isinstance(packet.get("transactions"),list) and len(packet["transactions"])==3,
             "canonical packet differs from its exact native parent/group/producer path")
    elif mode=="resident":
        need(value["allowLocalPaidPacket"] is True,"resident publication authority is absent")
        p=value.get("publisher")
        need(isinstance(p,dict) and
             {"packetPath","journalRoot","configurationId","profile","settings","installationReceipt",
              "authorityInspections"}<=set(p),"installed resident publisher evidence required")
        need(hash64(p["configurationId"]) and hash64(p["profile"]),"native publication configuration ID required")
        packet=Path(p["packetPath"]);journal=Path(p["journalRoot"])
        need(packet.parent==journal and journal.resolve(strict=True)==journal and paths==[str(packet)],
             "single publisher path differs from the actual producer environment")
        settings=public_json(p["settings"])
        need(type(settings.get("version")) is int and settings.get("version")==2 and settings.get("genesis")==meta["genesis"]
             and settings.get("profile")==p["profile"]
             and journal/settings.get("packetName","")==packet,
             "public publication settings differ from installed publisher")
        checked(p["installationReceipt"])
        need(isinstance(p["authorityInspections"],list) and p["authorityInspections"],
             "finite native authority inspection receipts required")
        for receipt in p["authorityInspections"]:checked(receipt)
    else:raise RuntimeError("unknown controller mode")
    return value

def load_input(input_ref,reader_ref,mode):
    module=reader(reader_ref)
    if mode=="activation":
        need(callable(getattr(module,"load_activation_step",None))
             and callable(getattr(module,"verify_activation_edge",None))
             and callable(getattr(module,"verify_activation_runtime",None)),
             "native activation reader/edge/runtime hook not ready")
        value=module.load_activation_step(input_ref)
        need(value.get("schema")=="same-four-minimal-activation-step-v1","wrong activation-step schema")
    elif mode in ("lease-setup","canonical-setup"):
        name="load_lease_setup_controller" if mode=="lease-setup" else "load_canonical_setup_controller"
        hook=getattr(module,name,None);need(callable(hook),"authenticated initial setup validator is absent")
        value=hook(input_ref)
        need(value.get("schema")=="same-four-minimal-"+mode+"-controller-inputs-v1"
             and value.get("setupOnly") is True and value.get("readyForResidentMining") is False
             and value.get("workerRuntime") is None and isinstance(value.get("setupRuntime"),dict),
             "initial setup cannot impersonate a ready resident installation")
        checked(value["setupRuntime"])
        need(callable(getattr(module,"verify_controller_runtime",None)),"current native setup runtime verifier is absent")
    elif mode=="resident":
        if not callable(getattr(module,"load_resident_controller",None)):
            initial_reader=getattr(module,"load_runtime_context",None) or getattr(module,"load_context",None)
            need(callable(initial_reader),"authenticated adoption/reopen reader is absent")
            initial=initial_reader(input_ref)
            need(initial.get("schema")=="same-four-minimal-runtime-context-v1"
                 and initial.get("readyForResidentMining") is False
                 and initial.get("workerRuntime") is None,
                 "unrecognized context without a ready-worker validator")
            return module,None
        value=module.load_resident_controller(input_ref)
        need(value.get("schema")=="same-four-minimal-resident-controller-inputs-v1"
             and value.get("readyForResidentMining") is True and isinstance(value.get("workerRuntime"),dict),
             "post-adoption native worker installation is not ready")
        need(value["controllerInputs"].get("publisher",{}).get("installationReceipt")==value["workerRuntime"],
             "publisher belongs to another installation receipt")
        need(callable(getattr(module,"verify_controller_runtime",None)),"current native resident runtime verifier is absent")
    else:raise RuntimeError("unknown controller mode")
    return module,validate_inputs(value["controllerInputs"],mode)

def script_pins():
    return {str(HERE/name):sha(HERE/name) for name in
            ("controller_preparation_v1.py","resident_permit_v1.py","runtime_clock_ack_v1.py","pace_minimal_resident_v1.py")}

def load_prepared(prepared_ref):
    value=public_json(prepared_ref)
    need(value["schema"]=="same-four-minimal-controller-preparation-v1"
         and value["status"]=="PREPARED_NOT_EXECUTED"
         and value["runtimeOperations"]==0,"controller preparation is not executable")
    need(value["dependencies"]==DEPENDENCIES and value["scriptPins"]==script_pins(),
         "prepared controller/helper source changed")
    for path,digest in DEPENDENCIES.items():need(sha(path)==digest,"retained clock/RPC helper changed")
    module,inputs=load_input(value["input"],value["contextReader"],value["mode"])
    need(inputs is not None and inputs==value["controllerInputs"],"verified controller inputs changed")
    need(type(value["rate"]) in (int,float) and 0<value["rate"]<=100,"retained clock rate bound changed")
    return value,module,inputs

def main():
    need(__debug__ and sys.version_info>=(3,11),"unoptimized Python 3.11+ required; use /opt/homebrew/bin/python3.14")
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--requirements",action="store_true")
    p.add_argument("--mode",choices=("activation","lease-setup","canonical-setup","resident"))
    p.add_argument("--input",nargs=2,metavar=("PATH","SHA256"))
    p.add_argument("--context-reader",nargs=2,metavar=("PATH","SHA256"))
    p.add_argument("--rate",type=float)
    p.add_argument("--out",type=Path,required=True)
    args=p.parse_args()
    if args.requirements:value=REQUIREMENTS
    else:
        need(args.mode and args.input and args.context_reader and args.rate is not None,
             "mode, exact input/reader refs and explicit clock rate required")
        need(0<args.rate<=100,"clock rate exceeds retained algorithm bound")
        input_ref=dict(zip(("path","sha256"),args.input));reader_ref=dict(zip(("path","sha256"),args.context_reader))
        checked(input_ref)
        _,inputs=load_input(input_ref,reader_ref,args.mode)
        for path,digest in DEPENDENCIES.items():need(sha(path)==digest,"retained public helper changed")
        value={"schema":"same-four-minimal-controller-preparation-v1",
               "status":"PREPARED_NOT_EXECUTED" if inputs is not None else "BLOCKED_PENDING_AUTHENTICATED_WORKER_RUNTIME",
               "mode":args.mode,"input":input_ref,"contextReader":reader_ref,"controllerInputs":inputs,
               "rate":args.rate,"dependencies":DEPENDENCIES,"scriptPins":script_pins(),"runtimeOperations":0,
               "missingInputs":[] if inputs is not None else REQUIREMENTS["resident"]["needs"]}
    with args.out.open("x") as f:json.dump(value,f,indent=2,sort_keys=True);f.write("\n")
    print(json.dumps({"output":reference(args.out),"status":value.get("status","REQUIREMENTS_ONLY"),
                      "runtimeOperations":0}))

if __name__=="__main__":main()
