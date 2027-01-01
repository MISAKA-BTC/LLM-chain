"""First owner-funded W10 allocations on the bare, normal-speed predecessor.

Each of four independent owners starts at premine 41+i. Only its selected
change can fund the next purpose. The supervisor owns exclusive authority,
session deadlines, uncommitted reservations, processes and private stdin.
No command line, implicit approval, retry of a signed request or new key.
"""
from hashlib import blake2b, sha256
import os
from types import SimpleNamespace

from protected_claim_observation import hash64, require, unsigned
from tb1_paid_limits import CEILINGS
from testnet12_mad2_payments import canonical, private_directory, retained, sync_directory
from testnet12_selected_carrier import receipt
from testnet12_tb1_edge_float import sponsor_public
import testnet12_tb1_edge_payments as pay
from . import direct_launch as launch
from .direct_fleet import common_tip, same, Pending

f = pay.f
OWNER_FLOAT = 100 * 10**8


def _budget(budget, reserved, fixed, rows):
    require(set(budget) == set(reserved) == set(CEILINGS)
            and all(unsigned(reserved[k]) <= unsigned(budget[k]) <= cap for k,cap in CEILINGS.items())
            and reserved["splitFees"] <= reserved["allocationsIncludingSplit"],
            "invalid or increased session ceilings")
    split = len(rows)*f.CAP
    held = dict.fromkeys(budget, 0)
    held.update(splitFees=split, allocationsIncludingSplit=split+sum(r["allocationTargetSompi"] for r in rows),
                roles=fixed["cumulativeCapSompi"]+sum(r["capSompi"] for r in rows if r["stage"] == "ready"),
                committee=4*fixed["exposureSompi"])
    remaining = {k:budget[k]-reserved[k]-held[k] for k in budget}
    require(min(remaining.values()) >= 0, "insufficient uncommitted session budget")
    return dict(budgetSompi=budget, otherReservationsSompi=reserved, heldSompi=held, remainingSompi=remaining)


def _addresses(root, wire, seat, i):
    keys = root/f"node-{i+1}"/"keys"
    owner = sponsor_public(keys/f"bond-{i}-owner.seed")
    begin = 10644 + 2592 + i*5184
    require(seat["bond"]["index"] == i and owner == wire[begin:begin+2592], "wrong original owner")
    direct = launch.local.dev_address(sponsor_public(keys/"direct-payer.seed"))
    ready = launch.local.dev_address(sponsor_public(keys/"ready-fee.seed"))
    require(f.script(direct) == "000076c440"+seat["payer"]+"88a6", "wrong W10 payment custody")
    return launch.local.dev_address(owner), direct, ready


def _transfer(source, payer, row):
    # Project the ordinary two-output ID before signing. The ID excludes the
    # witness. The signed hash and native receipt are independently required.
    amount = row["allocationTargetSompi"]
    total = source["utxoEntry"]["amount"]
    require(0 < row["capSompi"] < amount < total-f.CAP, "invalid allocation, authority or change")
    tx = dict(version=0, inputs=[dict(previousOutpoint=source["outpoint"], signatureScript="00"*7226,
                                      sigOpCount=1, sequence=f.MAX)], outputs=[
        dict(value=amount, scriptPublicKey=f.script(row["address"])),
        dict(value=0, scriptPublicKey=f.script(payer))], lockTime=0, subnetworkId="00"*20, gas=0, payload="", mass=0)
    compute, transient, _ = f.mass(tx)
    fee = max(250000, compute*10 + compute*10//4)
    change = total-amount-fee
    storage = max(0, 4*10**12//amount + 4*10**12//change - 2*(10**12//(total//2)))
    require(0 < fee <= f.CAP and max(compute, transient, storage) <= 480000, "wallet mass or split fee outside limits")
    tx["outputs"][1]["value"] = change
    tid = f.transaction_hash(tx, identifier=True)
    return dict(transactionId=tid, feeSompi=fee, changeSompi=change)


def _lane(i, native, seat, spec, addresses, until):
    owner, direct, ready = addresses
    require(set(spec) == {"join", "registration", "ready"} and type(spec["ready"]) is list
            and 1 <= len(spec["ready"]) <= CEILINGS["splitFees"]//f.CAP, "missing or unbounded Ready funding")
    origin = f.coin(native["premineTxid"], 41+i, OWNER_FLOAT, owner, 0)
    source, rows, points = origin, [], []
    previous = 0
    for j, (kind, item) in enumerate([("join", spec["join"]), ("registration", spec["registration"]),
                                      *(("ready", r) for r in spec["ready"])]):
        require(set(item) == {"availableSompi", "capSompi", "matureDaa"}
                and previous <= unsigned(item["matureDaa"]) < until, "late or reordered direct funds")
        previous = item["matureDaa"]
        row = dict(label=f"owner{i}.{kind}.{j}", stage=kind, address=ready if kind == "ready" else direct,
                   allocationTargetSompi=unsigned(item["availableSompi"]), capSompi=unsigned(item["capSompi"]),
                   matureDaa=previous, source=source["outpoint"])
        row.update(_transfer(source, owner, row))
        rows.append(row)
        points.append(dict(item, transactionId=row["transactionId"], index=0))
        source = f.coin(row["transactionId"], 1, row["changeSompi"], owner, 0)
    require(rows[0]["capSompi"] + rows[1]["capSompi"] <= seat["feeCapSompi"], "registration fee authority exceeded")
    return dict(seat=i, payer=owner, root=origin, rows=rows, readyAddress=ready, ready=points[2:],
                registration=dict(seat, join=points[0], registration=points[1]))


def plan(root, native, *, seats, budget_sompi, reserved_sompi, protected):
    """Pin the exact funding graph before the first quote. No funds are spent here."""
    prepared = pay._read(root/"direct-predecessor-launch.json")
    cfg = prepared["launch"]
    profile, wire = launch.profile(root)
    require(prepared["kind"] == "w10-predecessor-v1" and cfg["network"] == native["network"] == "devnet-1"
            and cfg["clock"] == {"mode":"wall"} and cfg["session"] and cfg["verification"]["planSha256"]
            and all(cfg[k] == native[k] for k in launch.IDENTITY)
            and cfg["sourceCommit"] == native["build"]["sourceCommit"]
            and native["build"]["privateIntegrationConfig"] is True
            and not set(native).intersection(("isolatedGc2","minimalGc2Activation","tb1Generation"))
            and launch._json(root, cfg["topology"], 1<<20) == prepared["topology"]
            and prepared["topology"]["profile"] == profile and len(seats) == 4, "unsealed W10 predecessor")
    fixed = launch.readback(native, wire)
    require(native["premineTxid"] == blake2b(sha256(wire).digest(), key=b"misaka/paid-devnet-1/premine").hexdigest(),
            "different Genesis payment root")
    launch.check_custody(root)
    from . import direct_fees
    direct_fees.check(native, fixed, seats)
    bindings = fixed["registrations"]
    addresses = [_addresses(root, wire, s, i) for i,s in enumerate(bindings)]
    protected_owners = {launch.local.dev_address(wire[10644:13236])}
    protected_owners.update(launch.local.dev_address(wire[start:start+2592])
                            for start in (13236+5184*i for i in range(4,8)))
    require(len(set(sum(addresses, ()))) == 12 and protected_owners.isdisjoint(sum(addresses, ())),
            "shared owner, direct or Ready authority")
    lanes = [_lane(i, native, s, seats[i], addresses[i], fixed["startUntilDaa"]) for i,s in enumerate(bindings)]
    rows = [r for lane in lanes for r in lane["rows"]]
    blocked = {f.point(p) for p in protected}
    original = {f.point(lane["root"]["outpoint"]) for lane in lanes}
    new = {(r["transactionId"],j) for r in rows for j in (0,1)}
    require(len(blocked) == len(protected) and len(new | original) == 2*len(rows)+4
            and blocked.isdisjoint(new | original), "shared or reserved owner payment")
    return dict(version=1, launchSha256=f.pin(prepared), identity={**{k:cfg[k] for k in launch.IDENTITY},
                "network":cfg["network"],"sourceCommit":cfg["sourceCommit"]}, session=cfg["session"],
                protected=protected, lanes=lanes, **_budget(budget_sompi, reserved_sompi, fixed, rows))


class _QuoteMoved(Pending):
    """Only a verified clock or import transition may retire an unsigned quote."""
    def __init__(self, before, after):
        super().__init__("initial allocation snapshot changed")
        self.before, self.after = before, after


def _alive(peers, profile):
    cuts = [pay.gate._cut(profile, i, pay.audit.endpoint(p)) for i,p in enumerate(peers)]
    for cut in cuts[1:]:
        if cut[:2] != cuts[0][:2]:
            raise _QuoteMoved(cuts[0][:2], cut[:2])
    return cuts


def _free(peers, cuts, coins):
    tokens = [pay.gate._token(c["outpoint"]) for c in coins]
    for peer, (sink, virtual, _) in zip(peers, cuts, strict=True):
        data = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=tokens))
        stakes = {t:peer.call("getStakeBond", dict(bondOutpoint=t)) for t in tokens}
        point = hash64(data["sink"]), unsigned(data["virtualDaa"])
        pay.gate._reads(dict(reads=data, stakes=stakes), dict(sink=point[0], virtual=point[1]), coins)
        facts = peer.call("getPalwProducerFacts", dict(classId="", bondTransactionId="", bondIndex=0, withBond=False))
        pool = peer.call("getMempoolEntries", dict(includeOrphanPool=True, filterTransactionPool=False))["mempoolEntries"]
        require(facts["available"] is True and isinstance(facts["lockedBondOutpoints"], list) and isinstance(pool, list)
                and set(tokens).isdisjoint(facts["lockedBondOutpoints"])
                and set(tokens).isdisjoint(pay.gate._token(u["previousOutpoint"])
                    for item in pool for u in item["transaction"]["inputs"]), "occupied owner input")
        for observed in (point, (hash64(facts["chainPoint"]), unsigned(facts["daaScore"]))):
            if observed != (sink, virtual):
                raise _QuoteMoved((sink, virtual), observed)


def _checked_quote(folder, profile, row, source):
    q = pay._quote(folder, pay._read(folder/"quote-reply.json"))
    f.check_quote(profile, row, source, q)
    require(q["feeSompi"] == row["feeSompi"] and q["changeSompi"] == row["changeSompi"]
            and q["virtualDaaScore"] < row["matureDaa"], "fee or original funding deadline changed")
    return q


def _unsigned_files(folder, request, q, profile, row, source):
    names = {"quote.json", "review.json", "quote-reply.json"}
    require(pay._names(folder) == names and pay._same(request, pay._read(folder/"review.json"))
            and pay._same(q, _checked_quote(folder, profile, row, source)), "changed initial wallet quote")
    return {name: sha256(pay._bytes(folder/name)).hexdigest() for name in names}


def _quote_attempt(cwd, folder, request, profile, row, source):
    # Keep the active wallet journal in its original layout. A numbered
    # attempt is reusable only as evidence of a complete, unsigned retirement.
    history = cwd.parent/f"direct-quotes-{row['label']}"
    if not os.path.lexists(history):
        pay._mkdir(history)
    names = pay._names(history)
    require(names == {str(i) for i in range(len(names))}, "missing allocation quote history")
    for i in range(len(names)):
        attempt = history/str(i)
        old = attempt/folder.parent.name/folder.name
        require(pay._names(attempt) == {folder.parent.name, "moved.json"}
                and pay._names(old.parent) == {folder.name}, "incomplete allocation quote history")
        record = pay._read(attempt/"moved.json")
        q = _checked_quote(old, profile, row, source)
        files = _unsigned_files(old, request, q, profile, row, source)
        before, after = record["before"], record["after"]
        expected = dict(before=before, after=after, files=files, rowSha256=f.pin(row), attempt=i)
        require(before != after and max(unsigned(before[1]), unsigned(after[1])) < row["matureDaa"]
                and pay._same(record, dict(expected, sha256=f.pin(expected))),
                "changed allocation quote history")
    attempt = history/str(len(names))
    pay._mkdir(attempt)
    return attempt


def _issue(cwd, command, owner, terms, profile, row, source, pin, cuts, guard, check, invoke):
    folder = cwd/terms["journalId"]
    marker = cwd.parent/f"direct-dispatch-{row['label']}.json"
    guard()
    require(not os.path.lexists(folder) and not os.path.lexists(marker)
            and cuts[0][1] < row["matureDaa"], "expired or previously issued allocation")
    request = dict(planSha256=pin, label=row["label"], source=source, argv=command+terms["quoteArgs"])
    attempt = _quote_attempt(cwd, folder, request, profile, row, source)
    pay._mkdir(folder)
    pay._save(folder/"review.json", request)
    guard()
    reply = invoke(command+terms["quoteArgs"], cwd=cwd, key_path=None)
    pay._save(folder/"quote-reply.json", reply)
    q = _checked_quote(folder, profile, row, source)
    files = _unsigned_files(folder, request, q, profile, row, source)
    send = command+pay._send(terms["walletFields"])
    dispatch = dict(planSha256=pin, reviewSha256=f.pin(request), quoteSha256=f.pin(q), argv=send)
    try:
        point = q["checkpoint"], q["virtualDaaScore"]
        if point != cuts[0][:2]:
            raise _QuoteMoved(cuts[0][:2], point)
        check()
    except _QuoteMoved as moved:
        guard()
        require(not os.path.lexists(marker) and max(moved.before[1], moved.after[1]) < row["matureDaa"]
                and files == _unsigned_files(folder, request, q, profile, row, source),
                "expired, dispatched or changed allocation quote")
        # Preserve every original byte. A crash before the final record
        # leaves a non-retryable attempt. No signing call is in this scope.
        archive = attempt/folder.parent.name
        pay._mkdir(archive)
        folder.rename(archive/folder.name)
        sync_directory(archive)
        sync_directory(folder.parent)
        record = dict(before=moved.before, after=moved.after, files=files,
                      rowSha256=f.pin(row), attempt=int(attempt.name))
        pay._save(attempt/"moved.json", dict(record, sha256=f.pin(record)))
        raise
    require(not os.path.lexists(marker) and files == _unsigned_files(folder, request, q, profile, row, source),
            "changed initial wallet quote")
    # Exclusive write before transferring control to the parent. The CLI
    # persists the native signing intent, signed bytes and dispatch separately.
    pay._save(folder/"dispatch.json", dispatch)
    pay._save(marker, dispatch)
    guard()
    reply = invoke(send, cwd=cwd, key_path=owner)
    pay._save(folder/"reply.json", reply)
    guard()


def _original(folder, command, terms, profile, row, source, pin, header):
    q = _checked_quote(folder, profile, row, source)
    request = dict(planSha256=pin, label=row["label"], source=source, argv=command+terms["quoteArgs"])
    expected = dict(planSha256=pin, reviewSha256=f.pin(request), quoteSha256=f.pin(q),
                    argv=command+pay._send(terms["walletFields"]))
    required = {"review.json","quote.json","quote-reply.json","dispatch.json","native"}
    require(required <= pay._names(folder) <= required | {"receipt.json","reply.json"}
            and pay._same(request, pay._read(folder/"review.json"))
            and pay._same(expected, pay._read(folder.parents[2]/f"direct-dispatch-{row['label']}.json"))
            and pay._same(expected, pay._read(folder/"dispatch.json")), "unknown or incomplete direct dispatch")
    native = folder/"native"
    names = pay._names(native)
    # A transport error may leave a dispatch with no ack. The signed bytes
    # and the authentic selected receipt still have to match independently.
    require(names in (pay.DELIVERED.keys(), pay.DELIVERED.keys()-{"ack.json"}), "missing native dispatch, preserve original")
    journal = {k:pay._read(native/k, pay.DELIVERED[k]) for k in names}
    core = {k:journal[k] for k in pay.NATIVE}
    tid, body = f.wallet_packet(q, core)
    endpoint = "ws://"+command[command.index("--rpc")+1]
    block = header(q["checkpoint"])
    if "ack.json" in journal:
        f.check_delivery(q, journal, body, endpoint=endpoint, header=block)
    else:
        target = dict(version=1, purpose="ordinary-wallet-send-v1", subject=journal["scope.json"]["binding"],
                      genesis=q["genesis"], parameters=q["consensusParamsId"], schedule=q["consensusScheduleId"],
                      endpoint=f.jd(["service-wrpc-v1",endpoint]), parent=q["checkpoint"],
                      headerCommitment=hash64(block["palwStateRoot"]), nativePostState=None, importEpoch=0)
        dispatch = dict(destination=target, binding=f.quote_binding(q), signedPacket=f.jd(["ordinary-wallet-send-v1",list(body)]),
                        attempt=1, remaining=0)
        require(block["hash"] == q["checkpoint"] and pay._same(target, journal["destination.json"])
                and pay._same(dispatch, journal["dispatch.json"]) and "reply.json" not in pay._names(folder),
                "unresolved or altered wallet handoff")
    if "reply.json" in pay._names(folder):
        f.check_reply(q, journal, tid, pay._read(folder/"reply.json"))
    require(tid == row["transactionId"], "native split differs from approved output")
    return q["checkpoint"], f.transaction_hash(pay._packet(q, core)), f.pin(journal)


def _directory(path):
    if not os.path.lexists(path):
        pay._mkdir(path)
    private_directory(path)
    return path


def wallet_command(cli, topology, i):
    port = unsigned(topology["node"][i]["ports"]["borsh"], 16)
    require(port and f"--rpclisten-borsh=127.0.0.1:{port}" in topology["node"][i]["argv"], "wrong wallet endpoint")
    return [str(cli), "--network","devnet-1","--rpc",f"127.0.0.1:{port}",
               "--paid-devnet-profile",*topology["profile"][1:],"--output","json"]


def advance(root, native, *, approved_sha256, rpc, guard, invoke, observe=None, **inputs):
    """One pass. Parent guard raises on loss of budget, original time, lock or approvals.

    invoke(argv, cwd=..., key_path=...) runs the fixed CLI, piping only the
    specified owner's seed to stdin for a dispatch. Never log private input.
    """
    guard()
    allocation = plan(root, native, **inputs)
    prepared = pay._read(root/"direct-predecessor-launch.json")
    require(f.pin(allocation) == approved_sha256 and f.pin(prepared) == allocation["launchSha256"],
            "different W10 allocation approval")
    retained(root/"direct-allocation.json", canonical(allocation))
    cfg, topology = prepared["launch"], prepared["topology"]
    nodes = topology["node"]
    peer_ids, sink = common_tip(nodes, native, rpc)
    peers = [SimpleNamespace(call=lambda method, args=None, n=n:rpc(n,method,args or {})) for n in nodes]
    profile = dict(identity=allocation["identity"], peers=peer_ids)
    cuts = _alive(peers, profile)
    if cuts[0][0] != sink:
        raise Pending("changed funding sink")
    cli = launch.executable(cfg["workerBinary"], cfg["sourceCommit"])
    receipts, coins, pending, changes = [], [], [], []

    def stable():
        guard()
        for before, after in zip(cuts, _alive(peers, profile), strict=True):
            if before != after:
                raise _QuoteMoved(before, after)

    for lane in allocation["lanes"]:
        guard()
        i = lane["seat"]
        home = root/f"node-{i+1}"
        cwd = _directory(home/"journal")
        genesis = _directory(cwd/native["genesis"])
        retained(cwd/"allocation.json", canonical(dict(planSha256=approved_sha256, seat=i, root=lane["root"])))
        command = wallet_command(cli,topology,i)
        account = dict(profile, payer=lane["payer"])
        source = lane["root"]
        labels = [f.terms(account,r,dict(outpoint=r["source"]))["journalId"].split("/")[1] for r in lane["rows"]]
        require(pay._names(cwd) == {native["genesis"],"allocation.json"}
                and pay._names(genesis) == set(labels[:len(pay._names(genesis))]), "extra or missing wallet original")
        for row in lane["rows"]:
            require(source["outpoint"] == row["source"], "detached owner change")
            terms = f.terms(account,row,source)
            folder = cwd/terms["journalId"]
            if not os.path.lexists(folder):
                require(cuts[0][1] < row["matureDaa"]
                        and not os.path.lexists(home/f"direct-dispatch-{row['label']}.json"),
                        "original funding deadline passed or native signing record missing")
                owner = home/"keys"/f"bond-{i}-owner.seed"

                def check():
                    _free(peers, cuts, [*coins,source])
                    require(launch.local.dev_address(sponsor_public(owner)) == lane["payer"]
                            and launch.executable(cfg["workerBinary"], cfg["sourceCommit"]) == cli
                            and f.pin(pay._read(root/"direct-allocation.json")) == approved_sha256, "changed signer or plan")
                    stable()

                check()
                _issue(cwd, command, owner, terms, account, row, source, approved_sha256, cuts, guard, check, invoke)
            def header(block):
                return peers[i].call("getBlock", dict(hash=block, includeTransactions=False))["block"]["header"]
            start, signed, journal = _original(folder, command, terms, account, row, source, approved_sha256, header)
            found = same([receipt(p, start, sink, row["transactionId"], signed) for p in peers])
            if found is None:
                require(not os.path.lexists(folder/"receipt.json"), "reorg of a sealed owner payment")
                pending.append(row["label"])
                break
            daa = unsigned(found["acceptingDaa"])
            require(daa <= row["matureDaa"], "selected allocation missed its original deadline")
            entry = dict(label=row["label"], journalSha256=journal, receipt=found)
            retained(folder/"receipt.json", canonical(entry))
            receipts.append(entry)
            coins.append(f.coin(row["transactionId"], 0, row["allocationTargetSompi"], row["address"], daa))
            source = f.coin(row["transactionId"], 1, row["changeSompi"], lane["payer"], daa)
        else:
            changes.append(source)
    stable()
    if pending:
        return dict(kind="await-selection", planSha256=approved_sha256, pending=pending, receipts=receipts)
    _free(peers, cuts, coins+changes)
    stable()
    if observe is not None:
        observe(peers, sink, receipts)
        stable()
    result = dict(kind="confirmed", planSha256=approved_sha256, receipts=receipts, outputs=coins, ownerChanges=changes,
                  registrations=[s["registration"] for s in allocation["lanes"]],
                  ready=[s["ready"] for s in allocation["lanes"]], remainingSompi=allocation["remainingSompi"],
                  splitFeesSompi=sum(r["feeSompi"] for s in allocation["lanes"] for r in s["rows"]))
    retained(root/"direct-allocation-confirmed.json", canonical(result))
    return result
