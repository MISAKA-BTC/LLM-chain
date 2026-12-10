#!/usr/bin/env python3
"""Finite, resumable same-Claim orchestration using the ordinary native CLI.

All signing/submission is opt-in through run --execute. Preparation reads public
state and writes only a new evidence tree. This helper never advances the clock,
replaces a node, chooses a Ticket, changes a signed file, or creates identities.
The native CLI remains the signature/admission/settlement authority.
"""
from __future__ import annotations
import argparse, contextlib, hashlib, json, os, re, secrets, struct, subprocess, sys, time
from pathlib import Path

ROOT = Path("/Users/wata/Downloads/palw-testnet-work")
EV = ROOT/"rdc-same-claim-settlement-20261210"
REPO = ROOT/"rdc-integration-20261209"
FLEET = ROOT/"mac-devnet-short-court-rolling-three"
sys.path.insert(0, str(REPO/"scripts/drills"))
from misaka_wrpc_json import WsRpc
from palw_fleet_pin import observe
P = 1778248056000
QUOTAS = [48, 16, 16, 16, 3, 1, 1]
FEE_GROUPS = {"registrationAndProgram": 2, "original": 3, "supplierPublication": 1,
              "panelPayeeDirections": 3, "selectedReplayAndResponsibility": 3,
              "final": 3, "award": 3}
HEX64 = 128
KEY06_TAIL_HELPERS = {
    "prepare_key06_tail_funding_v1.py": "e19c3a7f04dd422f52601d29fb3d908368cec030a01f2da2e611bfa674c5e809",
    "prepare_key06_tail_funding_v2.py": "eabae2548d34078407ca1a9eb8cd9bf97f7cb5d60029907114435729d54a24c1",
}

def need(ok, why):
    if not ok:
        raise RuntimeError(why)

def read(path):
    p = Path(path)
    need(p.is_file() and not p.is_symlink(), "not a regular retained file: "+str(p))
    return json.loads(p.read_bytes())

def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()

def rawsha(raw):
    return hashlib.sha256(raw).hexdigest()

def encoded(value):
    return (json.dumps(value, indent=2, ensure_ascii=False, sort_keys=True)+"\n").encode()

def put(path, value):
    path = Path(path)
    need(path.is_absolute() and path.is_relative_to(EV), "new artifact must remain under evidence directory")
    raw = encoded(value)
    path.parent.mkdir(parents=True, mode=0o700, exist_ok=True)
    if path.exists():
        need(path.is_file() and not path.is_symlink() and path.read_bytes() == raw,
             "immutable artifact changed: "+str(path))
        return path
    with path.open("xb") as f:
        f.write(raw); f.flush(); os.fsync(f.fileno())
    os.chmod(path, 0o600)
    fd = os.open(path.parent, os.O_RDONLY)
    try: os.fsync(fd)
    finally: os.close(fd)
    return path

def ref(path):
    return {"path": str(Path(path).resolve()), "sha256": sha(path)}

def check_ref(row):
    p = Path(row["path"])
    need(p.is_absolute() and p.is_file() and not p.is_symlink() and sha(p) == row["sha256"],
         "pinned public artifact changed: "+str(p))
    return p

def h64(value):
    need(isinstance(value, str) and len(value) == 128 and value == value.lower()
         and all(c in "0123456789abcdef" for c in value) and int(value,16) != 0, "invalid Hash64")
    return value

def token(p):
    h64(p["transactionId"])
    need(type(p["index"]) is int and 0 <= p["index"] < 2**32, "invalid outpoint")
    return p["transactionId"]+":"+str(p["index"])

def same(values, why):
    need(len(values) == 4 and values == [values[0]]*4, why)
    return values[0]

def bind_context(ctx,kind,details):
    """Append immutable configuration transitions while preserving one target/run root."""
    config=ref(ctx.path);folder=ctx.root/"context-bindings";prior=[]
    legacy=ctx.root/("cohort-context-binding.json" if kind=="cohort" else "context-binding.json")
    if legacy.exists():prior.append(read(legacy))
    if folder.exists():
        prior.extend(read(p) for p in sorted(folder.glob(kind+"-*.json")))
    for record in prior:
        old=record["config"]
        need(old["path"]!=config["path"] or old==config,"an existing context file was edited in place")
    others=[r for r in prior if r["config"]!=config]
    previous=ctx.c.get("previousContext")
    if others and not any(r["config"]==config for r in prior):
        need(previous is not None and any(r["config"]==previous for r in others),
             "new same-run configuration needs an explicit prior immutable context reference")
        old=read(check_ref(previous))
        for field in ("run","genesis","maximumAttempts","p2ProfileId","modelClassId","originalEconomicGrant"):
            if field in old and field in ctx.c:
                need(old[field]==ctx.c[field],"context transition changed retained "+field)
        need(old["run"]==str(ctx.root),"context transition changed the persistent target/run root")
    elif previous is not None:
        old=read(check_ref(previous))
        need(old["run"]==str(ctx.root) and old["genesis"]==ctx.genesis,"initial typed transition belongs to another task")
    return put(folder/(kind+"-"+config["sha256"]+".json"),
               dict(config=config,previousContext=previous,contextKind=kind,**details))

def event(root, kind, details):
    folder = root/"events"
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    for n in range(100000):
        path = folder/f"{n:05d}-{kind}.json"
        if not path.exists():
            return put(path, dict(kind=kind, recordedAtUtc=time.strftime("%Y-%m-%dT%H:%M:%SZ",time.gmtime()), **details))
    raise RuntimeError("event limit reached")

def read_rows(peer, checkpoint):
    proof = peer.call("getPalwStateProof", {"blockHash": checkpoint["block"], "collection": "kernel-aux-v32"})
    need(proof["available"] and proof["blockHash"] == checkpoint["block"], "native state proof unavailable")
    preimage = bytes(proof["statePreimage"])
    root = hashlib.blake2b(preimage, key=b"misaka-palw/state-v2/state-root/v1").hexdigest()
    need(root == proof["header"]["palwStateRoot"] == checkpoint["parentStateRoot"], "native state proof root mismatch")
    aux = hashlib.blake2b(key=b"misaka-palw/kernel-route/aux-root/v1")
    aux.update(struct.pack("<Q", len(proof["rows"])))
    rows, previous = {}, None
    for row in proof["rows"]:
        key, value = bytes(row["key"]), bytes(row["value"])
        need(len(key) >= 5 and int.from_bytes(key[1:5],"little") == len(key)-5, "native key framing changed")
        order = key[0], key[5:]
        need(previous is None or previous < order, "native row ordering changed")
        previous = order; aux.update(key); aux.update(struct.pack("<I",len(value))); aux.update(value)
        if order[0] == 212: rows[order[1]] = value
    tag = b"kernel-route/v1"
    need(preimage.count(tag) == 1, "native root framing changed")
    at = preimage.index(tag)+len(tag)+64
    need(preimage[at:at+64] == aux.digest(), "native aux proof mismatch")
    return rows

def read_bonds(peer,checkpoint):
    """Authenticate the full Bond collection, including actual registered owner identity."""
    proof=peer.call("getPalwStateProof",dict(blockHash=checkpoint["block"],collection="bonds"))
    need(proof["available"] and proof["blockHash"]==checkpoint["block"] and proof["collection"]=="bonds",
         "native bond collection is unavailable")
    preimage=bytes(proof["statePreimage"])
    need(hashlib.blake2b(preimage,key=b"misaka-palw/state-v2/state-root/v1").hexdigest()
         ==proof["header"]["palwStateRoot"]==checkpoint["parentStateRoot"],"bond collection state root differs")
    digest=hashlib.blake2b(key=b"misaka-palw/state-v2/collection/v1")
    digest.update(struct.pack("<Q",5));digest.update(b"bonds");digest.update(struct.pack("<Q",len(proof["rows"])))
    result={};previous=None
    for row in proof["rows"]:
        key,value=bytes(row["key"]),bytes(row["value"])
        need(len(key)==68,"native bond key shape changed")
        order=(key[:64],int.from_bytes(key[64:],"little"))
        need(previous is None or previous<order,"native bond row order changed");previous=order
        for raw in (key,value):digest.update(struct.pack("<Q",len(raw)));digest.update(raw)
        size=int.from_bytes(value[:4],"little");need(size==2592 and len(value)>=4+size+64+16+1,"native Bond owner record shape changed")
        owner=value[4:4+size];index=4+size
        operator=value[index:index+64].hex();collateral,slashed=struct.unpack_from("<QQ",value,index+64)
        status=value[index+80]
        need(status in (0,1),"unknown Bond lifecycle status")
        result[key[:64].hex()+":"+str(order[1])]=dict(ownerPublicKeyHex=owner.hex(),
            ownerPublicKeySha256=hashlib.sha256(owner).hexdigest(),operatorId=operator,
            collateralSompi=collateral,slashedSompi=slashed,status="active" if status==0 else "retiring")
    need(digest.digest() in preimage,"Bond collection root is absent from the committed state")
    return result

def decode_calendar(rows):
    round_id = rows.get(b"TB1/common-handover-current/v1")
    need(round_id is not None and len(round_id) == 64, "no selected common handover")
    raw = rows[b"TB1/common-handover/v1/"+round_id]
    # Exact current Rust Handover/RecoveryPlan/ScheduleOpening Borsh layout.
    need(len(raw) == 1704, "native Handover layout changed; use reviewed decoder")
    epoch, block, parent, prior, assignment = struct.unpack_from("<Q64s64s64s64s", raw)
    start = 264+128
    rounds = []
    for ordinal in range(3):
        fields = struct.unpack_from("<8Q64s",raw,start+128*ordinal)
        blue, release, deadline, policy = list(fields[:6]), fields[6], fields[7], fields[8]
        need(blue == sorted(set(blue)) and release < deadline and any(policy), "invalid selected native schedule")
        duty = hashlib.sha3_512(b"MISAKA/TB1/testnet12/common-duty-round/v2"+assignment+ordinal.to_bytes(8,"little")).hexdigest()
        rounds.append(dict(round=duty, blue=blue, releaseFromDaa=release, deadlineExclusiveDaa=deadline))
    seats = []
    for seat in range(4):
        op, tx, ix = struct.unpack_from("<64s64sI",raw,start+384+132*seat)
        seats.append(dict(seat=seat, operator=op.hex(), bond=dict(transactionId=tx.hex(),index=ix)))
    authority = rows.get(b"TB1COA01"+assignment)
    need(authority is not None and len(authority) == 64 and rounds[2]["round"] == round_id.hex(), "selected authority differs")
    duty = rows[b"TB1/common-service/v1/"+assignment]
    need(len(duty) == 552, "native common service duty layout changed")
    service, evidence, exposure = struct.unpack_from("<3Q",duty,528)
    result = dict(epoch=epoch, block=block.hex(), parent=parent.hex(), sourceRound=prior.hex(),
                  assignment=assignment.hex(), authority=authority.hex(), rounds=rounds,
                  seats=seats, serviceUntilExclusive=service, evidenceUntilExclusive=evidence, exposureSompi=exposure)
    selected = rows.get(b"TB1CRA01"+round_id)
    if selected is not None:
        need(len(selected)==784, "native ROLE assignment layout changed")
        b,p,r,freeze = struct.unpack_from("<64s64s64s64s",selected)
        successors=[]
        for i in range(4):
            o,t,n=struct.unpack_from("<64s64sI",selected,256+i*132)
            successors.append(dict(seat=i,operator=o.hex(),bond=dict(transactionId=t.hex(),index=n)))
        result["selectedSuccessor"] = dict(block=b.hex(),parent=p.hex(),round=r.hex(),assignment=freeze.hex(),seats=successors)
    return result

class Context:
    def __init__(self, path):
        self.path = Path(path).resolve()
        self.c = read(self.path)
        self.root = Path(self.c["run"]).resolve()
        need(self.root.is_relative_to(EV), "run directory must remain under evidence directory")
        self.root.mkdir(parents=True,mode=0o700,exist_ok=True)
        self.genesis = h64(self.c["genesis"])
        self.cli = check_ref(self.c["cli"])
        self.profile = check_ref(self.c["p2Profile"])
        self.capacity = check_ref(self.c["capacity"])
        self.policy = check_ref(self.c["fundingPolicy"])
        self.funding_plan = check_ref(self.c["fundingPlan"])
        self.maximum_attempts=read(self.funding_plan)["finiteSeries"]["maximumAttempts"]
        need(type(self.maximum_attempts) is int and self.maximum_attempts>=4 and self.c["maximumAttempts"]==self.maximum_attempts,"finite attempt count must equal the pinned funding plan")
        need(self.funding_plan.name=="normal-owner-replacement-plan-420p.proposed.json",
             "the initial seven-Bond proposal remains rejected; use completed normal420P replacement")
        from same_claim_replacement_completion import validate_series_context
        self.replacement=validate_series_context(self)
        bind_context(self,"series",dict(cli=ref(self.cli),capacity=ref(self.capacity),
            fundingPolicy=ref(self.policy),fundingPlan=ref(self.funding_plan),maximumAttempts=self.maximum_attempts,
            targetPolicy="first selected natural Original; never replace after pin"))
    def argv(self, node, *parts):
        need(node in range(1,5), "unknown owner/holder node")
        a=[str(self.cli),"--network","devnet-1","--output","json","--rpc",f"127.0.0.1:{38129+node}",
           "--paid-devnet-profile",*self.c["paidProfileArgs"],
           "--gc2-isolated-profile",str(self.profile),self.c["p2Profile"]["sha256"],
           "--gc2-capacity",str(self.capacity),self.c["capacity"]["sha256"]]
        return a+[str(v) for v in parts]
    @contextlib.contextmanager
    def peers(self):
        with contextlib.ExitStack() as s:
            yield [s.enter_context(contextlib.closing(WsRpc(port=p,timeout=45))) for p in range(38120,38124)]
    def snapshot(self, peers, with_rows=False):
        tip=same([p.call("getBlockDagInfo")["sink"] for p in peers],"four sinks differ")
        report=observe(peers,tip)
        h=report["checkpoint"]
        need(h["genesis"]==self.genesis and all(n["sink"]==tip for n in report["nodes"]),"wrong isolated genesis or moving sink")
        if self.c.get("consensusParamsId"):
            need(h["params"]==self.c["consensusParamsId"] and h["schedule"]==self.c["consensusScheduleId"],"installed capacity/profile fingerprint differs")
        header=same([p.call("getBlock",dict(hash=tip,includeTransactions=False))["block"]["header"] for p in peers],"four headers differ")
        result=dict(fleet=report,header=header)
        if hasattr(self,"replacement"):
            from same_claim_replacement_completion import verify_live_replacements
            verify_live_replacements(self,peers,h)
        if with_rows:
            rows=same([read_rows(p,h) for p in peers],"four committed native tables differ")
            result["calendar"]=decode_calendar(rows)
            return result,rows
        return result
    def view(self, peers, name, key, required=True):
        row=same([p.call("getPalwFenceSchedule",dict(view=name,key=key)) for p in peers],"four "+name+" replies differ")
        if required: need(row["available"] and row["found"],"native "+name+" unavailable")
        return dict(response=row, value=json.loads(row["viewJson"]) if row.get("viewJson") else None)
    def query(self, node, *parts):
        argv=self.argv(node,*parts)
        result=subprocess.run(argv,capture_output=True,timeout=240,
                              env={k:v for k,v in os.environ.items() if not k.startswith("MISAKA_")})
        event(self.root,"native-query",dict(argv=argv,exit=result.returncode,
             stdout=result.stdout.decode(errors="replace"),stderr=result.stderr.decode(errors="replace"),
             privateKeyReads=0,signatures=0,submitted=False))
        need(result.returncode==0,"ordinary unsigned native query failed; retained event has details")
        try:return json.loads(result.stdout)
        except json.JSONDecodeError:pass
        lines=result.stdout.decode().splitlines()
        for line in reversed(lines):
            try:return json.loads(line)
            except json.JSONDecodeError:pass
        raise RuntimeError("native CLI did not return JSON")
    def command(self, name, node, parts, output=None, seed=None, parent=None, background=False):
        row=dict(name=name,node=node,argv=self.argv(node,*parts),parent=parent,background=background)
        if output: row["output"]=str(output)
        if seed: row["stdinSeedFile"]=str(seed)
        return row
    def commands(self, directory, name, rows, temporal=None):
        document=dict(context=ref(self.path),commands=rows)
        if temporal is not None:document["temporalAdmission"]=temporal
        return put(directory/(name+".commands.json"),document)
    def attempt(self, number):
        need(1<=number<=self.maximum_attempts,"pinned finite attempt bound reached")
        p=self.root/f"attempt-{number:02d}"
        p.mkdir(mode=0o700,parents=True,exist_ok=True)
        return p

def key06_allocation_outpoints(ctx,record,prior):
    """Authenticate a distinct retained KEY06 allocation before excluding its inputs."""
    need(set(prior)=={"schema","assignment","generation","outpoints","source","review","physical",
                      "privateBytesRecorded","nativeFundsCommitted"},"unknown KEY06 allocation fields")
    assignment=prior["assignment"];h64(assignment)
    need(record.name=="key06-"+assignment+".json" and not record.is_symlink(),"KEY06 allocation identity/path differs")
    need(prior["privateBytesRecorded"] is False and prior["nativeFundsCommitted"] is False,
         "KEY06 allocation is not a public local reservation")
    review=read(check_ref(prior["review"]));physical=read(check_ref(prior["physical"]))
    name=Path(review["helper"]["path"]).name
    need(name in KEY06_TAIL_HELPERS,"KEY06 allocation has an unknown exact quote producer")
    expected_helper={"path":str(EV/name),"sha256":KEY06_TAIL_HELPERS[name]}
    need(review["schema"]=="same-claim-native-key06-tail-fee-review-v1" and review["helper"]==expected_helper,
         "KEY06 allocation lacks its exact original native quote authority")
    check_ref(expected_helper)
    need(review["physical"]==prior["physical"] and review["source"]==prior["source"]
         and review["selectedSuccessor"]["assignment"]==assignment
         and review["calendar"]["epoch"]+1==prior["generation"],"KEY06 allocation review binding differs")
    need(physical["schema"]=="same-claim-physical-fee-coins-v1" and physical["kind"]=="cohort"
         and physical["number"]==prior["generation"] and physical["genesis"]==ctx.genesis
         and physical["allFourNativeSelectedAcceptance"] is True
         and review["physicalPlan"]==physical["plan"],"KEY06 allocation physical history differs")
    check_ref(physical["plan"])
    tails=physical["unassignedPoolChanges"]
    need(set(tails)=={"holder1","holder2","holder3","holder4"},"KEY06 allocation requires four actual tails")
    points=sorted(token(tails["holder"+str(n)]["outpoint"]) for n in range(1,5))
    need(len(set(points))==4 and prior["outpoints"]==points,"KEY06 allocated outpoints differ from actual tails")
    need([q["seat"] for q in review["quotes"]]==[0,1,2,3]
         and review["allocationOnlyNoNativeFundsCommitted"] is True
         and review["protected61LeavesUnchanged"] is True,"KEY06 allocation review scope differs")
    for q in review["quotes"]:
        n=q["seat"]+1;coin=tails["holder"+str(n)];answers=q["fourPeers"]
        need(q["holderNode"]==n and len(answers)==4 and all(a==answers[0] for a in answers),
             "KEY06 allocation four-node quote differs")
        a=answers[0];fee=a["bindingFunding"]
        need(a["assignment"]==assignment and a["pinnedBlock"]==prior["source"]["block"]
             and fee["fundingOutpoint"]==coin["outpoint"] and fee["feeCapSompi"]==5000000
             and 0<fee["feeSompi"]<=5000000 and fee["signatures"]==0 and fee["fundsCommitted"] is False,
             "KEY06 native fee quote does not authorize the exact allocated input")
    return set(points)

def fresh_funding(ctx, peers, funding):
    """Receipts contain public UTXO rows and payer paths; no private bytes."""
    groups=funding["fees"]
    need(funding["gc2"]["ordinaryC1"]["feeCap"] == 700000, "ordinary C1 keeps its original700000sompi cap")
    need(len(funding["panelEnrollment"]) == 3 and len(funding["supplier"]["responseCoins"]) == 2, "three Panel fees and two supplier response inputs required")
    need(set(groups)==set(FEE_GROUPS),"missing or unknown Original fee group")
    rows=[]
    for name,count in FEE_GROUPS.items():
        need(len(groups[name])==count,"wrong "+name+" fee count")
        rows.extend(groups[name])
    rows += funding["supplier"]["responseCoins"]
    rows += [funding["gc2"][n] for n in ("serviceBudget","planFee","dealFee","ordinaryC1")]
    rows += funding["panelEnrollment"]
    all_points=set()
    for row in rows:
        p=token(row["coin"]["outpoint"])
        need(p not in all_points,"per-attempt funding input overlap")
        all_points.add(p)
    # Cross-attempt ledger is append-only records, not a mutable authority file.
    for record in (ctx.root/"funding-ledger").glob("*.json") if (ctx.root/"funding-ledger").exists() else []:
        prior=read(record)
        if prior.get("schema")=="same-claim-key06-local-allocation-v1":
            points=key06_allocation_outpoints(ctx,record,prior)
            need(not all_points.intersection(points),"attempt funding overlaps retained KEY06 allocation")
        else:
            need(set(prior)=={"receiptSha256","outpoints","assignment"},"unknown retained funding ledger schema")
            need(isinstance(prior["receiptSha256"],str) and re.fullmatch(r"[0-9a-f]{64}",prior["receiptSha256"]),
                 "invalid retained attempt receipt digest")
            h64(prior["assignment"])
            need(isinstance(prior["outpoints"],list) and all(isinstance(v,str) for v in prior["outpoints"])
                 and len(set(prior["outpoints"]))==len(prior["outpoints"]),"invalid retained attempt input list")
            if prior["receiptSha256"] != funding["_sha256"]:
                need(not all_points.intersection(prior["outpoints"]),"funding input reused across finite attempts")
    cache={}
    for row in rows:
        coin=row["coin"];addr=coin["address"]
        if addr not in cache:
            cache[addr]=same([sorted(p.call("getUtxosByAddresses",dict(addresses=[addr]))["entries"],key=lambda x:token(x["outpoint"])) for p in peers],"four funding UTXO sets differ")
        need(coin in cache[addr] and not coin["utxoEntry"]["isCoinbase"],"fresh ordinary funding receipt not spendable")
        need(0 < row["feeCap"] <= 5000000, "fee cap exceeds the reviewed per-packet budget")
    return sorted(all_points)

def grant(row):
    coin=row["coin"];u=coin["utxoEntry"]
    return dict(point=coin["outpoint"],output=dict(value=u["amount"],scriptPublicKey=u["scriptPublicKey"]),
                accepting_daa=u["blockDaaScore"],payer_seed=row["payerSeed"],fee_cap=row["feeCap"])

def temporal_admission(ctx, path, head, cal, before_owner, deadline=None, fixed_timing=None, expected_slot=None):
    """Reproduce reviewed operational planning; native signature/funding admission remains independent."""
    import importlib.util
    receipt_path=Path(path).resolve()
    need(receipt_path.is_relative_to(EV), "temporal receipt must be retained in evidence")
    receipt=read(receipt_path);schema=receipt["schema"]
    normal=schema=="p2-no-complaint-observation-forecast-v1"
    need(normal or schema=="p2-per-attempt-temporal-guard-v1", "unreviewed temporal forecast schema")
    mode="reviewed-normal-no-complaint" if normal else "conservative-all-paid"
    need(mode in ctx.c["temporalAdmission"]["allowedOperationalModes"], "this operational planning mode was not selected in the pinned context")
    need(receipt["genesis"]==ctx.genesis and receipt["assignment"]==cal["assignment"],
         "temporal forecast belongs to another genesis/cohort")
    need(receipt["sourceBlock"]==head["block"] and receipt["sourceDaa"]==head["daa"]
         and receipt["sourceBlue"]==head["blue"] and receipt["sourcePalwState"]==head["parentStateRoot"],
         "temporal forecast is stale or belongs to a different selected source")
    need(receipt["beforeOwnerOpening"] is before_owner and receipt["futureGuarantee"] is False
         and receipt["nativeAdmissionOrResourceProof"] is False, "temporal forecast purpose changed")
    evaluator=check_ref(ctx.c["normalTemporalEvaluator" if normal else "temporalEvaluator"])
    need(Path(receipt["evaluator"]).resolve()==evaluator.resolve() and receipt["evaluatorSha256"]==sha(evaluator),
         "temporal evaluator differs from the reviewed version")
    source=check_ref(dict(path=receipt["input"],sha256=receipt["inputSha256"]))
    inputs=read(source)
    need(inputs["serviceUntilDaaExclusive"]==cal["serviceUntilExclusive"], "forecast changed the actual common service limit")
    spec=importlib.util.spec_from_file_location("_same_claim_temporal_guard",evaluator)
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
    condition_ref=None
    if normal:
        need(receipt["permissionToSignOrCommit"] is False, "operational forecast must not claim native permission")
        structural=check_ref(ctx.c["temporalEvaluator"])
        need(receipt["structuralValidatorSha256"]==sha(structural)==module.BASE_SHA, "normal forecast structural validator changed")
        condition_file=check_ref(dict(path=receipt["conditionFile"],sha256=receipt["conditionSha256"]))
        condition=read(condition_file);condition_ref=ref(condition_file)
        need(condition==receipt["condition"], "normal exchange condition differs from its pinned source")
        if expected_slot is not None and condition["status"]=="observed-same-job-complete-matching-exchange":
            need(condition["slot"]==expected_slot, "no-complaint evidence belongs to another signed job")
        reproduced=module.evaluate(inputs,condition)
        fits=receipt["allCandidatePhasesFitUnderNoComplaintCondition"] is True
        reason="reviewed normal condition did not demonstrate a full schedule for every native candidate phase"
    else:
        reproduced=module.evaluate(inputs)
        fits=receipt["sufficientUnderObservedClock"] is True
        reason="conservative envelope is unproven: "+receipt["verdict"]
    need(all(receipt.get(k)==v for k,v in reproduced.items()), "temporal forecast receipt is not reproducible")
    need(fits, "No demonstrated fit for this exact source: "+reason+
         ". Preserve signed terms and obtain fresh native review before new liability; forecast failure alone is not protocol impossibility.")
    grant_window=inputs["grant"]
    if before_owner:
        setup=ctx.c["minimumSetupBlueEdges"]
        need(type(setup) is int and setup>=14 and grant_window["exchangeFromBlue"]>=head["blue"]+setup,
             "pre-owner forecast omits the reviewed ordinary opening, Panel, PLAN and DEAL setup edges")
    if deadline is not None:
        need(grant_window["deadlineExclusiveDaa"]==deadline and grant_window["releaseFromDaa"]==deadline-1,
             "forecast deadline does not match the new ordinary owner's actual service bound")
    timing=dict(exchangeFromBlue=grant_window["exchangeFromBlue"],exchangeUntilBlue=grant_window["exchangeUntilBlue"],
                closeBlueScore=grant_window["closeBlue"],releaseFromDaa=grant_window["releaseFromDaa"],
                deadlineExclusiveDaa=grant_window["deadlineExclusiveDaa"],
                stages=[dict(earliestDaa=s["earliestDaa"],deadlineDaa=s["deadlineDaa"]) for s in inputs["stages"]])
    if fixed_timing is not None:need(timing==fixed_timing, "forecast would alter an already signed PLAN6 grant")
    return dict(receipt=ref(receipt_path),timing=timing,mode=mode,condition=condition_ref,
                requiresSameJobObservedExchangeAfterCompletion=normal,qualification=receipt["qualification"])

def verify_exchange(ctx,number,temporal_path):
    """Record actual matching private-exchange observation before relying on empty-opportunity planning."""
    d=ctx.attempt(number);job=read(d/"job.json");bounds=public_opening_bounds(read(d/"p2-signed-opening.json"))
    receipt=read(temporal_path)
    need(receipt["schema"]=="p2-no-complaint-observation-forecast-v1"
         and receipt["condition"]["status"]=="observed-same-job-complete-matching-exchange",
         "actual same-job four-holder exchange observations are required")
    with ctx.peers() as peers:
        snap,_=ctx.snapshot(peers,True);head=snap["fleet"]["checkpoint"]
        need(snap["calendar"]["assignment"]==job["assignment"],"exchange observation belongs to a different cohort")
        review=temporal_admission(ctx,temporal_path,head,snap["calendar"],False,
            fixed_timing=read(d/"plan-timing.json"),expected_slot=bounds["slot"])
        need(head["blue"]>=review["timing"]["exchangeUntilBlue"],"native exchange interval has not completed")
        need(all(p.call("getBlockDagInfo")["sink"]==head["block"] for p in peers),"exchange observation source moved")
    path=put(d/"normal-exchange-observations"/(head["block"]+".json"),dict(schema="same-claim-normal-exchange-review-v1",
        source=head,assignment=job["assignment"],slot=bounds["slot"],temporal=review,
        futureGuarantee=False,nativeAdmissionOrResourceProof=False,
        deviationPolicy="Any mismatch, actual complaint/correction, missing Ready/payment, changed clock or occupancy requires normal replan; signed quotas and terms remain unchanged."))
    return dict(state="same-job-normal-exchange-observed",review=ref(path))

def prepare_job(ctx, number, funding_path, temporal_path):
    dest=ctx.attempt(number)
    if (dest/"job.json").exists():
        saved=read(dest/"job.json");need(saved["fundingReceipt"]==ref(funding_path),"attempt funding receipt changed")
        return dict(state="retained-job-authority",job=saved,commands=str(dest/"opening.commands.json"),nextAction="resume immutable command sequence")
    funds=read(funding_path);funds["_sha256"]=sha(funding_path)
    need(funds["attempt"]==number and funds["genesis"]==ctx.genesis,"funding receipt belongs to another attempt")
    with ctx.peers() as peers:
        snap,rows=ctx.snapshot(peers,True);head=snap["fleet"]["checkpoint"];cal=snap["calendar"]
        ready=ctx.view(peers,"tb1-successor-joint-ready",head["block"])["value"]["jointReady"]
        need(ready["plan"]==cal["assignment"],"actual PREPARED is not the current selected cohort")
        for purpose in ("exec","panel"):
            need(sum(bin(int(mask)).count("1")>=3 for mask in ready[purpose]["holderMasks"])>=3,"actual PREPARED lacks quorum")
        prep=observe(peers,ready["block"])["checkpoint"]
        need(prep["parent"]==ready["parent"],"PREPARED parent differs")
        need(head["blue"]<cal["rounds"][0]["blue"][-1]-2 and head["daa"]<cal["rounds"][0]["releaseFromDaa"],"current cohort cannot accept a fresh original")
        used=[read(p)["assignment"] for p in ctx.root.glob("attempt-*/job.json") if p.parent!=dest]
        need(cal["assignment"] not in used,"one assignment has already been used by this finite series")
        model=ctx.view(peers,"mad2-admission",ctx.c["modelClassId"])["value"]
        need(model["selectedBlock"]==head["block"] and model["model"]["miningAuthorized"]
             and model["model"]["selectedEpochAllocation"] is not None,"model is not natively admitted")
        inventory=fresh_funding(ctx,peers,funds)
        geo=read(check_ref(ctx.c["geometry"]))
        capacity=ctx.query(1,"palw","gc2-capacity","inspect","--input",ctx.capacity)
        need(capacity["canonicalHex"]==Path(ctx.capacity).read_bytes().hex(),"capacity decoder changed bytes")
        policy=capacity["court"];post=ctx.c["postFinalPolicy"]
        allowance=policy["notice"]-post["notice_width_daa"]
        need(allowance>0 and policy["from_daa"]<=head["daa"],"capacity opening policy is not active")
        expiry=head["daa"]+allowance+policy["hard"]+1
        quote_end=head["daa"]+allowance+max(policy["material"],policy["liability"])
        need(expiry<=head["daa"]+policy["material"] and expiry-1<=head["daa"]+policy["liability"]
             and head["daa"]+allowance>=cal["rounds"][1]["releaseFromDaa"],"derived new owner window does not cover its native cohort")
        temporal=temporal_admission(ctx,temporal_path,head,cal,True,
            deadline=min(expiry,quote_end,cal["serviceUntilExclusive"]))
        supplier=funds["supplier"];pt=supplier["bond"]
        seq=rows.get(b"F"+bytes.fromhex(pt["transactionId"])+pt["index"].to_bytes(4,"big"))
        need(seq is None or len(seq)==148,"supplier sequence framing changed")
        lot=1 if seq is None else int.from_bytes(seq[140:148],"little")+1
        for row in supplier["responseCoins"]:
            q=row["coin"]["outpoint"]
            need(b"G14SOWN2"+bytes.fromhex(q["transactionId"])+q["index"].to_bytes(4,"big") not in rows,"supplier input already reserved")
        need(all(p.call("getBlockDagInfo")["sink"]==head["block"] for p in peers),"source moved during job preparation")
    owner=ctx.c["producer"];bond=owner["bond"]
    owner_pk=bytes.fromhex(owner["ownerPublicKeyHex"])
    need(len(owner_pk)==2592,"retained producer owner public key has wrong size")
    nonce_path=dest/"nonce.json"
    nonce=bytes(read(nonce_path)["bytes"]) if nonce_path.exists() else secrets.token_bytes(32)
    put(nonce_path,dict(bytes=list(nonce),purpose="one fresh public registration nonce; never redraw same assignment"))
    bond_hash=hashlib.blake2b(bytes.fromhex(bond["transactionId"])+bond["index"].to_bytes(4,"little"),
                              key=b"misaka-palw/kernel-route/bond-id/v1").digest()
    pay=hashlib.blake2b(owner_pk,key=b"kaspa-pq-v2/address/mldsa87").digest()
    slot=funds["slot"]
    need(type(slot) is int and 0<=slot<2**64,"invalid explicit numeric EXEC slot")
    base=dict(artifact=ctx.c["artifact"],tokenizer=geo["tokenizer"],job=geo["job"],slot=slot)
    fees={k:[grant(row) for row in v] for k,v in funds["fees"].items()}
    economic_source=check_ref(ctx.c["originalEconomicGrant"])
    original_quote=read(economic_source)["request"]["quote"]
    limits=original_quote["limits"]
    price_limits=original_quote["price_limits"]
    need(limits["max_reward"]==post["max_reward_sompi"], "retained approved reward cap differs from the adopted post-Final policy")
    request=dict(base,hex64=dict(base=str(FLEET/"smol-base.borsh"),frame=str(FLEET/"smol-frame.borsh"),panel_directions=[]),
        quote=dict(funding_bond=bond,quote_anchor=None,valid_from=prep["daa"],deadline=quote_end,limits=limits,
                   price_limits=price_limits),
        owner_seed=owner["ownerKeyPath"],accepted=model["model"]["effectiveAdmissionBlock"],parent=None,
        beneficiary=hashlib.sha3_512(b"MISAKA/private/FOW1/bonded-beneficiary/v1"+bond_hash+pay).hexdigest(),
        accounting=hashlib.sha3_512(b"MISAKA/paid-devnet/accounting/v1"+bytes.fromhex(ctx.genesis)+bytes.fromhex(ready["block"])+slot.to_bytes(8,"little")+nonce).hexdigest(),
        nonce=list(nonce),decode_limit=geo["decodeLimit"],max_leaves=geo["maxLeaves"],deadline_exclusive=expiry,
        close_funding=fees["registrationAndProgram"][0],program_funding=fees["registrationAndProgram"][1])
    opening=dest/"p2-signed-opening.json"
    put(dest/"owner-grant.json",dict(openingHeader=head["block"],profile=ctx.c["p2ProfileId"],request=request))
    put(dest/"registration-authority.json",dict(request,funder_seed=owner["ownerKeyPath"],p2_opening=str(opening)))
    put(dest/"miner-authority.json",dict(base,operation=dict(stage="mine",owner_seed=owner["ownerKeyPath"],producer_seed=owner["ownerKeyPath"],
        producer_bond=bond,fees=fees["original"],supplier=dict(signer_seed=supplier["ownerKeyPath"],bond=pt,lot=lot,
        principal=20165333013,maximum_total_fee=1675050000,max_until_exclusive=quote_end+1,
        response_inputs=[r["coin"]["outpoint"] for r in supplier["responseCoins"]],response_fees=[650000,325000],
        reuse_response_change=True,publication_fee=fees["supplierPublication"][0]))))
    put(dest/"final-authority.json",dict(base,operation=dict(stage="final",fees=fees["final"])))
    source=dest/"source-authorities";source.mkdir(mode=0o700,exist_ok=True)
    put(dest/"award-authority.json",dict(base,operation=dict(stage="award",fees=fees["award"],source_authority=dict(directory=str(source),max_requests=32))))
    directions=[]
    for i,panel in enumerate(ctx.c["panels"]):
        pd=dest/f"panel-{i+1}";replay=pd/"replay";replay.mkdir(mode=0o700,parents=True,exist_ok=True)
        payees=fees["selectedReplayAndResponsibility"]
        put(pd/"g14-authority.json",dict(base,operation=dict(stage="replay",panel_seed=panel["workerKeyPath"],replay_directory=str(replay),
            fees=payees[:2],responsibility=dict(bond=panel["bond"],owner_seed=panel["ownerKeyPath"],fee=payees[2]))))
        put(pd/"payee-fee.json",fees["panelPayeeDirections"][i])
        put(pd/"payee-authority.json",dict(genesis=ctx.genesis,assignment=cal["assignment"],actor_seed=panel["workerKeyPath"],bond_seed=panel["ownerKeyPath"],bond=panel["bond"]))
        actor=hashlib.sha3_512(b"MISAKA/private/TB1/PANEL/actor/v1"+bytes.fromhex(panel["workerPublicKeyHex"])).hexdigest()
        directions.append(dict(program=str(ctx.cli),args=ctx.argv(panel["workerNode"],"mining","sign-paid-panel-direction","--authority",pd/"payee-authority.json")[1:],
                               actor=actor,bond=panel["bond"],funding=str(pd/"payee-fee.json")))
        put(pd/"enrollment-fee.json",grant(funds["panelEnrollment"][i]))
    put(dest/"panel-signers.json",directions)
    for name in ("serviceBudget","planFee","dealFee","ordinaryC1"):
        put(dest/(name+"-funding.json"),grant(funds["gc2"][name]))
    job=dict(version=1,attempt=number,genesis=ctx.genesis,assignment=cal["assignment"],calendar=cal,
        opening=head,preparation=prep,jointReady=ready,slot=slot,expiry=expiry,quoteEnd=quote_end,
        capacity=ref(ctx.capacity),fundingReceipt=ref(funding_path),inputOutpoints=inventory,sourceAuthorityDirectory=str(source),temporalAdmission=temporal["receipt"])
    put(dest/"job.json",job);put(dest/"discovery.json",snap)
    put(ctx.root/"funding-ledger"/f"attempt-{number:02d}.json",dict(receiptSha256=funds["_sha256"],outpoints=inventory,assignment=cal["assignment"]))
    ctx.commands(dest,"opening",[ctx.command("prepare-original",owner["node"],["palw","gc2-panel","prepare-original",
        "--grant",dest/"owner-grant.json","--preparation",prep["block"],"--journal",dest/"owner-opening-journal","--out",opening],opening,parent=head["block"])],temporal=temporal["receipt"])
    return dict(state="opening-prepared",attempt=number,assignment=cal["assignment"],commands=str(dest/"opening.commands.json"))

def public_opening_bounds(opened):
    raw=bytes.fromhex(opened["review"]["context"])
    wrap=b"MISAKA/PALW/GC2/exec-registration/v1";inner=b"MISAKA/PALW/FOW1/registered-hex64/paid/v5"
    need(raw.startswith(wrap),"expected GC2/v5 owner contract")
    size=int.from_bytes(raw[len(wrap):len(wrap)+4],"little");start=len(wrap)+4
    need(len(raw)==start+size+642,"native owner context framing changed")
    base=raw[start:start+size]
    need(base.startswith(inner),"expected existing v5 signed terms")
    body=base[len(inner):];at=15*64+2592+32+33+16
    _,opened_daa,deadline=struct.unpack_from(">QQQ",body,at)
    quote=b"MISAKA/private/FOW1/MOE2/pre-draw-quote/v1"
    need(base.count(quote)==1,"ambiguous signed quote")
    tail=base.split(quote,1)[1];valid,until=struct.unpack_from("<QQ",tail,68+4*64)
    reg=hashlib.sha3_512(b"MISAKA/private/FOW1/reg-key/v1"+raw).digest()
    slot=hashlib.sha3_512(b"MISAKA/private/FOW1/MOE2/quote-consent/v1"+reg+opened["review"]["source"]["slot"].to_bytes(8,"big")).hexdigest()
    target=body[15*64+2592+32:15*64+2592+32+33].hex()
    need(target=="008"+"0"*63,"natural Ticket target differs from the adopted half-probability threshold")
    return dict(registration=reg.hex(),slot=slot,openedDaa=opened_daa,deadline=deadline,quoteUntil=until,target=target)

def prepare_panels(ctx, number, temporal_path):
    d=ctx.attempt(number)
    if (d/"panels.commands.json").exists():return dict(state="retained-panel-commands",commands=str(d/"panels.commands.json"))
    job=read(d/"job.json");opened=read(d/"p2-signed-opening.json");bounds=public_opening_bounds(opened)
    need(opened["review"]["source"]["header"]==job["opening"]["block"] and bounds["deadline"]==job["expiry"]
         and bounds["quoteUntil"]==job["quoteEnd"],"signed owner opening changed")
    with ctx.peers() as peers:
        snap,_=ctx.snapshot(peers,True);head=snap["fleet"]["checkpoint"];cal=snap["calendar"];commands=[];reviews=[]
        need(cal["assignment"]==job["assignment"], "current cohort changed before Panel commitment")
        temporal=temporal_admission(ctx,temporal_path,head,cal,False,
            deadline=min(bounds["deadline"],bounds["quoteUntil"],cal["serviceUntilExclusive"]),expected_slot=bounds["slot"])
        for i,panel in enumerate(ctx.c["panels"]):
            pd=d/f"panel-{i+1}"
            spec=dict(profile=ctx.c["p2ProfileId"],pinnedBlock=head["block"],preparedOriginal=str(d/"p2-signed-opening.json"),
                      execSlot=job["slot"],bond=panel["bond"],workerPublicKey=panel["workerPublicKeyHex"],
                      roleGeneration=1,gateCCapital=2*P,gateCPositions=2)
            path=put(pd/"spec.json",spec)
            rev=same([ctx.query(n,"palw","gc2-panel","inspect","--spec",path) for n in range(1,5)],"four native Panel inspections differ")
            need(rev["g14Sompi"]==P and rev["retentionUntilDaa"]==bounds["quoteUntil"],"native Panel liability/retention changed")
            put(pd/"native-review.json",rev);reviews.append(rev)
            for party,seed,node in [("owner",panel["ownerKeyPath"],panel["ownerNode"]),("worker",panel["workerKeyPath"],panel["workerNode"])]:
                out=pd/(party+"-approval.json")
                commands.append(ctx.command("panel-"+str(i+1)+"-"+party,node,["palw","gc2-panel","sign","--spec",path,"--party",party,"--key-stdin",
                    "--journal",pd/(party+"-consent-journal"),"--out",out],out,seed,parent=head["block"]))
            out=pd/"enrollment-paid.json"
            commands.append(ctx.command("panel-"+str(i+1)+"-fund",panel["ownerNode"],["palw","gc2-panel","fund","--spec",path,
                "--owner-approval",pd/"owner-approval.json","--worker-approval",pd/"worker-approval.json","--funding",pd/"enrollment-fee.json",
                "--journal",pd/"funding-journal","--out",out,"--submit"],out,parent=head["block"]))
        need(all(p.call("getBlockDagInfo")["sink"]==head["block"] for p in peers),"parent moved during Panel review")
    put(d/"opening-bounds.json",bounds);put(d/"panel-native-reviews.json",dict(source=head,reviews=reviews))
    path=ctx.commands(d,"panels",commands,temporal=temporal["receipt"])
    return dict(state="panels-reviewed",commands=str(path),signatureCount=0)

def roles_from_current(ctx, rows, cal):
    need(len(ctx.c["holders"])==4 and len(ctx.c["dealers"])==4,"four legitimate holders and dealer owners required")
    roles=[]
    for seat in range(4):
        body=rows[b"TB1/common-role/keys/v1/"+bytes.fromhex(cal["assignment"])+bytes([seat])]
        need(len(body)==3045 and body[64:128].hex()==cal["assignment"] and body[260]==seat,"native KEY06 row shape/assignment differs")
        matches=[h for h in ctx.c["holders"] if h["publicKeyHex"]==body[261:2853].hex()]
        need(len(matches)==1,"selected holder is not in the retained legitimate public identity map")
        h=matches[0];dealer=ctx.c["dealers"][seat]
        roles.append(dict(seat=seat,holderNode=h["node"],publicKey=h["publicKeyHex"],channelKey=h["gateCChannelPublicKeyHex"],
            workerSeed=h["workerKeyPath"],journal=h["journal"],ownerNode=dealer["ownerNode"],
            ownerSeed=dealer["ownerKeyPath"],ownerPublicKey=dealer["ownerPublicKeyHex"],bond=dealer["bond"]))
    need(len({r["publicKey"] for r in roles})==4 and len({r["channelKey"] for r in roles})==4,"holder identities are not independent")
    return roles

def prepare_plan(ctx,number,temporal_path):
    d=ctx.attempt(number)
    if (d/"plan.commands.json").exists():return dict(state="retained-plan-commands",commands=str(d/"plan.commands.json"))
    job=read(d/"job.json");bounds=read(d/"opening-bounds.json")
    with ctx.peers() as peers:
        snap,rows=ctx.snapshot(peers,True);head=snap["fleet"]["checkpoint"];cal=snap["calendar"]
        need(cal["assignment"]==job["assignment"],"current cohort changed before new PLAN6")
        roles=roles_from_current(ctx,rows,cal)
        deadline=min(bounds["deadline"],bounds["quoteUntil"],cal["serviceUntilExclusive"])
        need(head["daa"]+1 < deadline-1 and head["blue"] < cal["rounds"][1]["blue"][-1],"no current PLAN6 window")
        raw=ctx.policy.read_bytes()
        need(len(raw)==784,"native FundingPolicy layout changed")
        principal,retention,stock,admission,fee=struct.unpack_from("<5Q",raw)
        stage_rules=[struct.unpack_from("<HQ",raw,210+82*i+48) for i in range(7)]
        need(principal==P and [x[0] for x in stage_rules]==QUOTAS,"adopted dealer principal or quotas changed")
        cap=ctx.query(1,"palw","gc2-capacity","inspect","--input",ctx.capacity)
        need(cap["capacityPolicy"]==hashlib.sha3_512(b"MISAKA/PALW/GC2/TB1/dealer-capacity-policy/v1"+raw).hexdigest(),"capacity funding policy mismatch")
        temporal=temporal_admission(ctx,temporal_path,head,cal,False,deadline=deadline,expected_slot=bounds["slot"])
        timing=temporal["timing"]
        service=read(d/"serviceBudget-funding.json")
        spec=dict(conditionalDaa=True,parent=head["block"],sourceHeader=snap["header"],capacity=cap["canonicalHex"],
                  slot=bounds["slot"],authorityAnchor=cal["block"],holderKeys=[r["publicKey"] for r in roles],
                  channelKeys=[r["channelKey"] for r in roles],sponsor=ctx.c["sponsor"]["publicKeyHex"],
                  bonds=[r["bond"] for r in roles],feeInputs=[service["point"]],**timing)
        put(d/"plan-spec.json",spec);put(d/"plan-timing.json",timing)
        dags=[p.call("getBlockDagInfo") for p in peers]
        candidate=same([x["virtualDaaScore"] for x in dags],"four proposed PLAN6 acceptance clocks differ")
        draft=d/"plan6-draft.json"
        review=ctx.query(2,"palw","gc2-plan",*(["inspect","--draft",draft] if draft.exists() else
            ["draft","--spec",d/"plan-spec.json","--profile",ctx.profile,"--profile-sha256",ctx.c["p2Profile"]["sha256"],
             "--policy",ctx.policy,"--calendar-version","6","--selected-at-daa",candidate,"--out",draft]))
        quotes=same([ctx.query(n,"palw","gc2-deal","--draft",draft,"--parent",head["block"],"quote","--proposed-acceptance-daa",candidate)
                     for n in range(1,5)],"four native PLAN6 quotes differ")
        need(quotes["matchesDraft"] and quotes["quote"]["version"]==6 and quotes["quote"]["signableAtCandidate"] and quotes["quote"]["adopted"],
             "native PLAN6 quote refuses exact proposal")
        need(review["untilDaa"]==deadline+retention and review["totalServiceFeeReserveSompi"]==sum(QUOTAS)*fee,
             "native quote changed retained obligations or service funding")
        need(all(p.call("getBlockDagInfo")["sink"]==head["block"] for p in peers),"parent moved during PLAN6 review")
    put(d/"plan-review.json",dict(source=head,roles=roles,native=review,quote=quotes,draft=ref(draft),sourceScope="current selected source; immutable owner bounds"))
    commands=[];approvals=[]
    for role in roles:
        out=d/f"plan-dealer-{role['seat']}.json";approvals.append(out)
        commands.append(ctx.command("plan-dealer-"+str(role["seat"]),role["holderNode"],["palw","gc2-plan","sign","--draft",draft,"--party",f"dealer-{role['seat']}",
            "--key-stdin","--journal",d/f"plan-dealer-{role['seat']}-journal","--out",out],out,role["workerSeed"],head["block"]))
    out=d/"plan-sponsor.json";approvals.append(out);sponsor=ctx.c["sponsor"]
    commands.append(ctx.command("plan-sponsor",sponsor["node"],["palw","gc2-plan","sign","--draft",draft,"--party","sponsor","--key-stdin",
        "--journal",d/"plan-sponsor-journal","--out",out],out,sponsor["keyPath"],head["block"]))
    parts=["palw","gc2-deal","--draft",draft,"--parent",head["block"],"fund-plan"]
    for path in approvals:parts+=["--approval",path]
    out=d/"plan-paid.json";parts+=["--funding",d/"planFee-funding.json","--journal",d/"plan-payment-journal","--out",out,"--submit"]
    commands.append(ctx.command("plan-fund",sponsor["node"],parts,out,parent=head["block"]))
    p=ctx.commands(d,"plan",commands,temporal=temporal["receipt"])
    return dict(state="plan-reviewed",commands=str(p),signatures=0,submitted=False)

def prepare_deal(ctx,number,temporal_path):
    d=ctx.attempt(number);plan=read(d/"plan-review.json");draft=check_ref(plan["draft"])
    with ctx.peers() as peers:
        snap,rows=ctx.snapshot(peers,True);head=snap["fleet"]["checkpoint"];cal=snap["calendar"]
        need(cal["assignment"]==read(d/"job.json")["assignment"],"cohort changed before DEAL2")
        temporal=temporal_admission(ctx,temporal_path,head,cal,False,fixed_timing=read(d/"plan-timing.json"),expected_slot=read(d/"opening-bounds.json")["slot"])
        roles=roles_from_current(ctx,rows,cal)
        detail=same([ctx.query(n,"palw","gc2-deal","--draft",draft,"--parent",head["block"],"inspect") for n in range(1,5)],"four native DEAL2 requests differ")
        need(detail["reservation"]==plan["native"]["reservation"] and len(detail["requests"])==8,"DEAL2 differs from the reviewed PLAN6")
        need(detail["acceptedPlan"],"PLAN6 has no selected acceptance")
        commands=[]
        for role in roles:
            seat=role["seat"]
            for party,key,node,public in [("dealer",role["workerSeed"],role["holderNode"],role["publicKey"]),
                                          ("owner",role["ownerSeed"],role["ownerNode"],role["ownerPublicKey"])]:
                requests=[r for r in detail["requests"] if r["seat"]==seat and r["party"].lower()==party]
                need(len(requests)==1 and requests[0]["key"]==public and requests[0]["bond"]==role["bond"],"native DEAL2 signer/bond differs")
                out=d/f"deal-{party}-{seat}-{head['block']}.json"
                commands.append(ctx.command(f"deal-{party}-{seat}",node,["palw","gc2-deal","--draft",draft,"--parent",head["block"],
                    "sign","--seat",seat,"--party",party,"--key-stdin","--journal",d/f"deal-{party}-{seat}-journal","--out",out],out,key,head["block"]))
        parts=["palw","gc2-deal","--draft",draft,"--parent",head["block"],"fund"]
        for command in commands:parts+=["--approval",command["output"]]
        out=d/"deal-paid.json";parts+=["--funding",d/"dealFee-funding.json","--journal",d/"deal-payment-journal","--out",out,"--submit"]
        commands.append(ctx.command("deal-fund",ctx.c["sponsor"]["node"],parts,out,parent=head["block"]))
        need(all(p.call("getBlockDagInfo")["sink"]==head["block"] for p in peers),"parent moved during DEAL2 review")
    put(d/("deal-review-"+head["block"]+".json"),detail)
    path=ctx.commands(d,"deal-"+head["block"],commands,temporal=temporal["receipt"])
    return dict(state="deal-reviewed",commands=str(path),ownerNodes=[r["ownerNode"] for r in roles],
                holderNodes=[r["holderNode"] for r in roles],signatures=0,submitted=False)

def prepare_manifest(ctx,number):
    d=ctx.attempt(number);job=read(d/"job.json")
    outbox=d/"outbox";outbox.mkdir(mode=0o700,exist_ok=True)
    j=dict(assignment=job["assignment"],request=str(d/"registration-authority.json"),mine_request=str(d/"miner-authority.json"),
           panel_signers=str(d/"panel-signers.json"),shared_exec=False,panel_archive_provider=ctx.c["panelArchiveProvider"])
    series=dict(genesis=ctx.genesis,assignments=[j])
    target_path=ctx.root/"target.json"
    if target_path.exists():
        t=read(target_path);check_ref(t["original"])
        series["follow_on"]=dict(original=t["original"]["path"],claim=t["claim"],until_daa=ctx.c["untilDaa"],require_exec_credit=False)
        j["role_inputs"]=dict(owner_grant=str(d/"owner-grant.json"),panel_specs=[str(d/f"panel-{i}/spec.json") for i in (1,2,3)],
            plan_draft=str(d/"plan6-draft.json"),policy=str(ctx.policy),service_funding=[str(d/"serviceBudget-funding.json")],
            plan_funding=str(d/"planFee-funding.json"),deal_funding=str(d/"dealFee-funding.json"),plan_packet=str(d/"plan-paid.json"),
            deal_packet=str(d/"deal-paid.json"),ordinary_c1_funding=str(d/"ordinaryC1-funding.json"),dealer_bonds=[x["bond"] for x in ctx.c["dealers"]])
    path=put(d/"paid-series.json",series)
    with ctx.peers() as peers:
        snap=ctx.snapshot(peers);head=snap["fleet"]["checkpoint"]
        checkpoint=f"{head['daa']}:{head['block']}"
        quote=same([ctx.query(n,"mining","mine-paid-series","--manifest",path,"--outbox",outbox,"--quote","--checkpoint",checkpoint)
                    for n in range(1,5)],"four native whole-manifest quotes differ")
        need(quote["privateKeyReads"]==0 and quote["signatures"]==0 and quote["submitted"] is False,"quote unexpectedly signed")
        if "capacity" in quote and quote["capacity"] is not None:
            need(quote["capacity"]["refusal"] is None and quote["capacity"]["status"] != "prospective-set-refused",
                 "native future-work capacity refusal")
        need(all(p.call("getBlockDagInfo")["sink"]==head["block"] for p in peers),"quote parent moved")
    put(d/("series-quote-"+head["block"]+".json"),quote)
    commands=[ctx.command("mine-series",ctx.c["producer"]["node"],["mining","mine-paid-series","--manifest",path,"--outbox",outbox,
               "--checkpoint",checkpoint],background=True)]
    for i,p in enumerate(ctx.c["panels"],1):
        commands.append(ctx.command(f"g14-worker-{i}",p["workerNode"],["mining","follow-paid-claim","--assignment",job["assignment"],
            "--request",d/f"panel-{i}/g14-authority.json","--output-packet",d/f"panel-{i}/g14-paid.json",
            "--watch-until-daa",job["expiry"]],background=True))
    for stage,node in [("final",2),("award",3)]:
        commands.append(ctx.command(stage+"-worker",node,["mining","follow-paid-claim","--assignment",job["assignment"],
            "--request",d/(stage+"-authority.json"),"--output-packet",d/(stage+"-paid.json"),
            "--watch-until-daa",job["quoteEnd"]+1],background=True))
    p=ctx.commands(d,"ordinary-services",commands)
    return dict(state="native-series-quoted",commands=str(p),manifest=str(path),note="Each one-job follow-on observer remains running until its fixed target settles; advance attempts only from selected receipts or retained native miss.")

def run_command(ctx,path,index,execute,resume=False):
    p=Path(path).resolve();need(p.is_relative_to(ctx.root),"command file outside this series")
    doc=read(p);need(doc["context"]==ref(ctx.path),"command context changed")
    commands=doc["commands"];need(0<=index<len(commands),"command index out of range")
    c=commands[index];need(c["argv"][0]==str(ctx.cli),"executable changed")
    result_path=ctx.root/"command-results"/(sha(p)+f"-{index:02d}.json")
    if result_path.exists():
        old=read(result_path)
        if not resume:
            return dict(state="previous-command-recorded",result=old,requireNativeResume=True)
        need(c["background"], "resume flag only restarts normal service observers; use exact-packet native resubmission for paid carriers")
        for sequence in range(1,1000):
            candidate=ctx.root/"command-results"/(sha(p)+f"-{index:02d}-resume-{sequence:03d}.json")
            if not candidate.exists(): result_path=candidate;break
        else: raise RuntimeError("too many retained resume attempts")
    if not execute:return dict(state="prepared-only",command=c,executeFlagRequired=True)
    if c.get("output") and Path(c["output"]).exists():
        return dict(state="retained-output",output=ref(c["output"]),nextAction="native inspection or submit-paid-hex64 of exact retained bytes")
    if c.get("parent"):
        with ctx.peers() as peers:
            snapshot,_=ctx.snapshot(peers,True);head=snapshot["fleet"]["checkpoint"]
            need(head["block"]==c["parent"],"selected parent changed; obtain a fresh review, preserve any signed contracts")
            financial_stage=c["name"]=="prepare-original" or c["name"].startswith(("panel-","plan-","deal-"))
            if financial_stage:
                need("temporalAdmission" in doc, "financial stage lacks a reviewed temporal forecast")
                temporal_admission(ctx,check_ref(doc["temporalAdmission"]),head,snapshot["calendar"],c["name"]=="prepare-original")
    intent=event(ctx.root,"mutation-intent",dict(command=ref(p),index=index,argv=c["argv"],node=c["node"],expectedParent=c.get("parent"),
                 output=c.get("output"),stdinSeedPath=c.get("stdinSeedFile"),privateBytesRecorded=False))
    private=None
    if c.get("stdinSeedFile"):
        seed=Path(c["stdinSeedFile"])
        need(seed.is_file() and not seed.is_symlink() and seed.stat().st_mode&0o077==0,"retained signing seed permissions invalid")
        raw=seed.read_bytes()
        if len(raw)==64:
            try: raw=bytes.fromhex(raw.decode())
            except Exception:pass
        need(len(raw)==32,"expected retained 32-byte signing seed")
        private=raw.hex().encode()+b"\n"
    env={k:v for k,v in os.environ.items() if not k.startswith("MISAKA_")}
    if c["background"]:
        need(private is None,"background stdin signing is unsupported")
        need(c["name"] in ("mine-series","g14-worker-1","g14-worker-2","g14-worker-3","final-worker","award-worker"),
             "unknown native observer role")
        runtime=ctx.c.get("runtimeContext");check_ref(runtime)
        with ctx.peers() as peers:
            observer_snapshot=ctx.snapshot(peers);observer_source=observer_snapshot["fleet"]["checkpoint"]
        public_sources=[];paths={}
        for flag in ("--manifest","--request"):
            if flag in c["argv"]:
                need(c["argv"].count(flag)==1,"duplicate observer public input flag")
                value=Path(c["argv"][c["argv"].index(flag)+1]).resolve()
                need(value.is_relative_to(ctx.root),"observer public source outside the series")
                public_sources.append(ref(value));paths[flag]=str(value)
        for flag in ("--outbox","--output-packet"):
            if flag in c["argv"]:
                value=Path(c["argv"][c["argv"].index(flag)+1]).resolve()
                need(value.is_relative_to(ctx.root),"observer output outside the series")
                paths[flag]=str(value)
        need(public_sources,"native observer lacks a pinned public authority or manifest")
        scope=put(ctx.root/"owned-observers"/(result_path.stem+".scope.json"),
            dict(schema="same-claim-native-observer-scope-v1",context=ref(ctx.path),runtimeContext=runtime,
                cli=ref(ctx.cli),role=c["name"],node=c["node"],argv=c["argv"],source=observer_source,
                command=ref(p),commandIndex=index,intent=ref(intent),publicSources=public_sources,
                paths=paths,operatorScanExceptionGranted=False,pacerScopeReviewStillRequired=True))
        log=ctx.root/"process-logs"/(result_path.stem+".log");log.parent.mkdir(mode=0o700,parents=True,exist_ok=True)
        with log.open("xb") as f: proc=subprocess.Popen(c["argv"],stdout=f,stderr=subprocess.STDOUT,start_new_session=True,env=env)
        result=dict(schema="same-claim-native-observer-process-v1",state="started",pid=proc.pid,
            cli=ref(ctx.cli),argv=c["argv"],role=c["name"],node=c["node"],source=observer_source,
            context=ref(ctx.path),runtimeContext=runtime,scope=ref(scope),log=str(log),intent=ref(intent),
            selectedAcceptanceVerified=False,operatorScanExceptionGranted=False)
    else:
        completed=subprocess.run(c["argv"],input=private,capture_output=True,timeout=300,env=env)
        stdout,stderr=completed.stdout.decode(errors="replace"),completed.stderr.decode(errors="replace")
        redactions=0
        if private is not None:
            import re
            exact=private.decode().strip()
            stdout,n=re.subn(re.escape(exact),"[REDACTED PRIVATE SIGNING INPUT]",stdout,flags=re.IGNORECASE);redactions+=n
            stderr,n=re.subn(re.escape(exact),"[REDACTED PRIVATE SIGNING INPUT]",stderr,flags=re.IGNORECASE);redactions+=n
        result=dict(state="completed",exit=completed.returncode,stdout=stdout,stderr=stderr,
                    privateInputRedactionEnabled=private is not None,privateInputRedactions=redactions,
                    privateBytesRecorded=False,intent=ref(intent),selectedAcceptanceVerified=False)
        if c.get("output") and Path(c["output"]).exists():result["output"]=ref(c["output"])
    put(result_path,result)
    need(result.get("exit",0)==0,"native command failed; original result/journal retained, do not change signed authority")
    return result

def inspect_normal_progress(ctx,number):
    """Authenticate actual public PLAN6 progress; do not infer private completion from file absence."""
    d=ctx.attempt(number);job=read(d/"job.json");plan=read(d/"plan-review.json");bounds=read(d/"opening-bounds.json")
    reservation=h64(plan["native"]["reservation"]);timing=read(d/"plan-timing.json")
    with ctx.peers() as peers:
        snap=ctx.snapshot(peers);head=snap["fleet"]["checkpoint"]
        candidate=same([p.call("getBlockDagInfo")["virtualDaaScore"] for p in peers],"four candidate DAA scores differ")
        status=ctx.view(peers,"gc2-conditional-status-v6",f"{head['block']}/{reservation}/{head['blue']+1}/{candidate}")["value"]
        need(status["point"]==head["block"] and status["reservation"]==reservation and status["statusViewVersion"]==6,
             "native conditional progress source or reservation differs")
        if status["status"]=="unactivatedTerminal":
            result=dict(state="native-unactivated-terminal",source=head,native=status,
                noComplaintConditionObserved=False,privateExchangeCompletionNotInferred=True,requiresOrdinaryReview=True)
        else:
            need(status["profile"]==ctx.c["p2ProfileId"] and status["slot"]==bounds["slot"]
                 and status["authorityAnchor"]==job["calendar"]["block"]
                 and status["deadlineExclusiveDaa"]==timing["deadlineExclusiveDaa"],
                 "native selected progress belongs to another signed job or authority")
            stages=status["stages"];sources=status["sourceUnits"];paid=status["paidUnits"];empty=status["emptyOpportunities"]
            need([s["unitQuota"] for s in stages]==QUOTAS and len(sources)==len(paid)==7 and len(empty)==4,
                 "native stage quotas or progress shape changed")
            need([s["minimumPredecessorEdges"] for s in stages]==[0,8,8,8,8,8,8],"native stage delays changed")
            deviation=any(sources[:3]) or any(paid[:3]) or status["failedAt"] is not None
            empty_done=empty[:3]==[48,16,16] and all(s["closedAt"] is not None for s in stages[:3])
            ready_done=sources[3]==paid[3]==16 and stages[3]["closedAt"] is not None
            observed=not deviation and empty_done and ready_done
            result=dict(schema="same-claim-public-normal-progress-v1",state="observed-native-normal-progress" if observed else
                "normal-assumption-deviated-replan" if deviation else "normal-condition-still-prospective",
                source=head,assignment=job["assignment"],slot=bounds["slot"],reservation=reservation,native=status,
                noComplaintStagesActuallyClosed=empty_done,all16ReadyActuallyPaidAndClosed=ready_done,
                noComplaintConditionObserved=observed,requiresOrdinaryReplan=deviation,
                privateExchangeCompletionNotInferred=True,futureGuarantee=False,nativeAdmissionOrResourceProof=False,
                qualification="Selected native zero-source/zero-paid stages and actual empty closures plus all16 paid Ready establish this public progress. They do not retroactively invent a private exchange status report or change signed obligations.")
        need(all(p.call("getBlockDagInfo")["sink"]==head["block"] for p in peers),"native progress source moved")
    path=put(d/"normal-progress"/(head["block"]+".json"),result)
    return dict(result,receipt=ref(path))

def inspect_attempt(ctx,number):
    target_path=ctx.root/"target.json"
    if target_path.exists():
        target_number=read(target_path)["attempt"]
        if target_number!=number:
            target_result=inspect_attempt(ctx,target_number)
            if target_result.get("state")=="same-claim-settled":return target_result
    d=ctx.attempt(number);job=read(d/"job.json");manifest=d/"paid-series.json";outbox=d/"outbox"
    manifest_value=read(manifest)
    need(len(manifest_value["assignments"])==1 and manifest_value["assignments"][0]["assignment"]==job["assignment"],
         "single-attempt reward manifest names another assignment")
    with ctx.peers() as peers:
        snap=ctx.snapshot(peers);h=snap["fleet"]["checkpoint"]
        quotes=same([ctx.query(n,"mining","mine-paid-series","--manifest",manifest,"--outbox",outbox,
            "--inspect-rewards","--checkpoint",f"{h['daa']}:{h['block']}") for n in range(1,5)],"four same-Claim reward observations differ")
        need(quotes["sink"]==h["block"] and quotes["genesis"]==ctx.genesis and quotes["profileChecked"],"reward observation does not bind current source")
        need(all(p.call("getBlockDagInfo")["sink"]==h["block"] for p in peers),"reward observation moved")
    record=put(d/"observations"/(h["block"]+".json"),quotes)
    original=outbox/job["assignment"]/"original.json";miss=Path(str(original)+".miss.json")
    need(not(original.exists() and miss.exists()),"both natural winner and miss exist")
    if original.exists():
        need(len(quotes["claims"])<=1,"single-attempt reward observation returned multiple Claims")
        selected=[row for row in quotes["claims"] if row.get("originalBlock")]
        need(len(selected)<=1,"one attempt yielded multiple selected Originals")
        if selected:
            claim=selected[0];target_path=ctx.root/"target.json"
            if not target_path.exists():
                prior=[p for p in ctx.root.glob("attempt-*/outbox/*/original.json") if int(p.parents[2].name.split("-")[1])<number]
                need(not prior,"earlier signed Original exists; inspect it before choosing the first natural target")
                pin=dict(genesis=ctx.genesis,claim=h64(claim["claim"]),original=ref(original),originalBlock=claim["originalBlock"],
                         attempt=number,assignment=job["assignment"],selectedReceipt=ref(record),
                         workKey=claim["gc2Execution"]["workKey"],executionContext=claim["gc2Execution"]["executionContext"],
                         canonicalAttempt=claim["gc2Execution"]["canonicalAttempt"],policy="first actual selected natural winner, immutable")
                put(target_path,pin)
            target=read(target_path);check_ref(target["original"])
            is_target=target["claim"]==claim["claim"]
            if is_target:
                need(target["attempt"]==number and target["assignment"]==job["assignment"]
                    and target["original"]==ref(original) and target["originalBlock"]==claim["originalBlock"]
                    and all(target[k]==claim["gc2Execution"][k] for k in ("workKey","executionContext","canonicalAttempt")),
                    "fixed target Claim or complete Original identity changed")
            else:need(target["attempt"]!=number,"fixed target attempt now observes a different Claim")
            result=dict(state="selected-natural-original",attempt=number,claim=claim["claim"],targetClaim=target["claim"],
                        isTarget=is_target,receipt=ref(record),status=claim["status"])
            if is_target and claim.get("gc2Reward",{}).get("status")=="marketFilled":
                settlement=claim.get("gc2Settlement") or {};position=settlement.get("position") or {}
                need(claim["status"]=="awarded" and int(claim["awardSompi"])>0 and settlement.get("ticketConsumed") is True
                    and settlement.get("maturityBlock") and settlement.get("marketTerminalBlock"),"incomplete native same-Claim settlement")
                need(int(settlement["grossAtoms"])==int(settlement["lpAtoms"])+int(settlement["minerAtoms"])
                    and int(settlement["minerAtoms"])==int(claim["positionAtoms"])>0
                    and int(position["issuedAtoms"])==int(position["inventoryAtoms"])+int(position["holderAtoms"])+int(position["retiredAtoms"]),
                    "native POSITION allocation does not conserve")
                need(int(position["ownerAtoms"])>=int(settlement["minerAtoms"])
                    and settlement.get("serviceDebitSompi") is not None and settlement.get("marketReserveDebitSompi") is not None,
                    "native POSITION ownership or debits absent")
                final_marker=h64(claim["gc2Execution"].get("finalMarker"))
                certificate=h64(claim["gc2Reward"].get("certificateId"))
                complete=dict(target=target,receipt=ref(record),claim=claim,verifiedFourNodes=True,final=final_marker,
                              certificate=certificate,state="same-claim-settled")
                put(ctx.root/"settlement.json",complete);return complete
            return result
        return dict(state="retained-original-awaiting-selected-receipt",attempt=number,receipt=ref(record))
    if miss.exists():
        row=read(miss);need(row["genesis"]==ctx.genesis and row["slot"]==job["slot"],"retained Ticket miss belongs to another job")
        return dict(state="native-ticket-miss",attempt=number,record=ref(miss),nextAttempt=number+1 if number<ctx.maximum_attempts else None,
                    originalObligationsRemain=True)
    expired=outbox/job["assignment"]/"expired.json"
    if expired.exists():return dict(state="native-window-expired",record=ref(expired),countsAgainstFiniteAttemptBudget=True)
    return dict(state="waiting-native-ticket",attempt=number,receipt=ref(record))

def status(ctx):
    target=read(ctx.root/"target.json") if (ctx.root/"target.json").exists() else None
    attempts=[]
    for n in range(1,ctx.maximum_attempts+1):
        d=ctx.root/f"attempt-{n:02d}"
        if not (d/"job.json").exists():continue
        job=read(d/"job.json");out=d/"outbox"/job["assignment"]/"original.json"
        attempts.append(dict(attempt=n,assignment=job["assignment"],hasRetainedOriginal=out.exists(),
            hasRetainedMiss=Path(str(out)+".miss.json").exists(),hasSeriesManifest=(d/"paid-series.json").exists()))
    from math import comb
    probability=1-sum(comb(ctx.maximum_attempts,k) for k in range(4))/(2**ctx.maximum_attempts)
    return dict(target=target,attempts=attempts,maximumAttempts=ctx.maximum_attempts,naturalTicketProbability="1/2",
        conditionalProbabilityAtLeastFourWins=probability,probabilityAssumption="uniform independent draws only; no guarantee",
        settlement=read(ctx.root/"settlement.json") if (ctx.root/"settlement.json").exists() else None)

def main():
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument("--config",type=Path,required=True)
    sp=ap.add_subparsers(dest="action",required=True)
    sp.add_parser("status");sp.add_parser("discover")
    p=sp.add_parser("prepare-job");p.add_argument("--attempt",type=int,required=True);p.add_argument("--funding",type=Path,required=True);p.add_argument("--temporal",type=Path,required=True)
    for name in ("prepare-panels","prepare-plan","prepare-deal","prepare-manifest","inspect","verify-exchange","inspect-normal-progress"):
        p=sp.add_parser(name);p.add_argument("--attempt",type=int,required=True)
        if name in ("prepare-panels","prepare-plan","prepare-deal","verify-exchange"):p.add_argument("--temporal",type=Path,required=True)
    p=sp.add_parser("run");p.add_argument("--commands",type=Path,required=True);p.add_argument("--index",type=int,required=True);p.add_argument("--execute",action="store_true");p.add_argument("--resume",action="store_true")
    args=ap.parse_args();os.umask(0o077);ctx=Context(args.config)
    if args.action=="discover":
        with ctx.peers() as peers:
            out,_=ctx.snapshot(peers,True)
        put(ctx.root/"discoveries"/(out["fleet"]["checkpoint"]["block"]+".json"),out)
    elif args.action=="status":out=status(ctx)
    elif args.action=="prepare-job":out=prepare_job(ctx,args.attempt,args.funding,args.temporal)
    elif args.action=="prepare-panels":out=prepare_panels(ctx,args.attempt,args.temporal)
    elif args.action=="prepare-plan":out=prepare_plan(ctx,args.attempt,args.temporal)
    elif args.action=="prepare-deal":out=prepare_deal(ctx,args.attempt,args.temporal)
    elif args.action=="prepare-manifest":out=prepare_manifest(ctx,args.attempt)
    elif args.action=="inspect":out=inspect_attempt(ctx,args.attempt)
    elif args.action=="verify-exchange":out=verify_exchange(ctx,args.attempt,args.temporal)
    elif args.action=="inspect-normal-progress":out=inspect_normal_progress(ctx,args.attempt)
    elif args.action=="run":out=run_command(ctx,args.commands,args.index,args.execute,args.resume)
    print(json.dumps(out,ensure_ascii=False,indent=2))

if __name__=="__main__":
    main()
