"""Two native management carriers on a single activated, private test branch."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, ExitStack
import hashlib
import json
from pathlib import Path
import stat
import subprocess
import sys

from mac_paid_devnet_genesis import check_genesis_openssl
from paid_archive_file import read_public
from paid_devnet_checkpoint_four import save
from paid_falcon_wallet import account_commands, keyed
from paid_native_pq_crossing import Crossing, fence, progress
from paid_predecessor_preflight import original_plan
from palw_devnet_spent import pinned_carriage
from palw_fleet_pin import observe
from protected_claim_observation import require, unsigned
from testnet12_exec_carriers import network_domain

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ops"))
try:
    from testnet12_tb1_trial_local import dev_address
finally:
    sys.path.pop(0)

FEES = {"register": 691875, "rotate": 1155312}
FLOAT = 10_000_000_000


def agree(values):
    values = list(values)
    require(len(values) == 4 and values.count(values[0]) == 4, "four independent observations required")
    return values[0]


def wallet_state(replies, manifest, point, owner, policy):
    row = agree(replies)
    post = row["selectedPostState"]
    network = network_domain("devnet-1", manifest["genesis"])
    address = keyed("MISAKA/evm/account-index/v1", network + bytes.fromhex(owner))[:20].hex()
    require(row["genesis"] == manifest["genesis"] and row["paramsId"] == manifest["consensusParamsId"]
            and row["scheduleId"] == manifest["consensusScheduleId"] and row["evmPq"] is False
            and row["activationDaa"] == manifest["nativePqTrial"]["activationDaa"] <= unsigned(row["parentDaa"])
            and row["selectedParent"] == point["parent"] and row["committedBy"] == point["sink"]
            and row["root"] == point["parentRoot"] and post["selected"] == point["sink"]
            and unsigned(post["daa"]) == point["daa"] and post["network"] == network.hex()
            and post["owner"] == owner and post["address"] == address and post["normalActive"] is True
            and post["evmExists"] is False and post["nonce"] == 0 and post["balance"] == "00"*32
            and post["depositLocked"] is False and post["positionOrSettlement"] is False
            and row["enrollmentVacant"] is (policy is None), "different active owner, profile or branch")
    expected = None if policy is None else dict(generation=policy["generation"], keyCommitment=policy["key_commitment"],
                                                dualRequired=policy["require_both_for_spend"], falcon=None)
    require(progress.canonical(post["account"]) == progress.canonical(expected), "wrong generation or key policy")
    return row


def check_stage(stage, quote, manifest, point, funding, wire, operation):
    require(stage["genesis"] == manifest["genesis"] and stage["pinned_block"] == point["sink"]
            and stage["source_parent"] == point["parent"] and len(stage["transactions"]) == 1,
            "wrong signed packet pin")
    tx = stage["transactions"][0]
    require(len(tx["inputs"]) == len(tx["outputs"]) == 1 and tx["inputs"][0]["previousOutpoint"] == funding["point"]
            and tx["inputs"][0]["signatureScript"] and tx["subnetworkId"] == progress.LIFECYCLE
            and tx["payload"] == wire.hex(), "signed transaction differs from command")
    output = tx["outputs"][0]
    fee = unsigned(quote["feeSompi"])
    require(output["scriptPublicKey"] == funding["output"]["scriptPublicKey"]
            and 0 < unsigned(output["value"]) == funding["output"]["value"] - fee
            and 0 < fee <= funding["fee_cap"] == FEES[operation], "incorrect fee or change destination")
    txid = progress.carrier.transaction_hash(tx, identifier=True)
    require(quote["transactionId"] == txid and quote["selected"] == point["sink"]
            and quote["parent"] == point["parent"] and quote["owner"] == wire[9:73].hex()
            and quote["submitted"] is False and quote["resumed"] is False, "wrong CLI transaction preview")
    return dict(transactionId=txid, signedHash=progress.carrier.transaction_hash(tx), change=output["value"], fee=fee)


def one_coin(entries, txid, index, value, script):
    require(len(entries) == 1, "expected exactly one fee output")
    coin = entries[0]["utxoEntry"]
    require(entries[0]["outpoint"] == dict(transactionId=txid, index=index)
            and unsigned(coin["amount"]) == value and coin["scriptPublicKey"] == script
            and coin["isCoinbase"] is False, "different fee outpoint, amount or owner")
    unsigned(coin["blockDaaScore"])
    return coin


class AccountRun(Crossing):
    def __init__(self, root, manifest, timeout, space, custody, cli, env, profile, address):
        clock = json.loads(read_public(root, "clock", 1024))
        source = json.loads(read_public(root, "source-readback.json", 1 << 20))
        trial = source["isolatedNativeCrossing"]
        super().__init__(root, manifest, timeout, space,
                         prior=dict(originMs=trial["originMs"], timestampMs=clock["timestampMs"]))
        require(clock["genesis"] == manifest["genesis"] and source["checkpoint"]["genesis"] == manifest["genesis"]
                and trial["publicMeasurement"] is False, "wrong isolated source")
        self.source, self.cli, self.env, self.profile = source, cli, env, profile
        self.treasury = address
        self.account = root/"account"
        self.account.mkdir(mode=0o700)
        self.openssl = check_genesis_openssl()
        self.custody = custody.resolve(strict=True)
        require(self.custody.parent == root.parent and self.custody != root, "expected original isolated custody")
        genesis = read_public(self.custody, "paid-genesis-short-court.borsh", 99814)
        original_plan(genesis, json.loads(read_public(self.custody, "predecessor-plan.json", 32768)), manifest)
        require(genesis == read_public(root, "paid-genesis-short-court.borsh", 99814), "foreign custody")
        payer = genesis[10644+2592:10644+2*2592]
        self.payer = dev_address(payer)
        self.script = "000076c440" + keyed("kaspa-pq-v2/address/mldsa87", payer).hex() + "88a6"
        self.seed = self.custody/"node-1/keys/bond-0-owner.seed"
        meta = self.seed.lstat()
        require(self.seed.resolve(strict=True) == self.seed and stat.S_ISREG(meta.st_mode)
                and not meta.st_mode & 0o077 and meta.st_nlink == 1 and meta.st_size == 32, "invalid isolated fee custody")

    def wallet(self, i, *args, reject=False):
        port = self.cfg["ports"][i][2]
        cmd = [self.cli, "--network", "devnet-1", "--output", "json", "--rpc", f"127.0.0.1:{port}",
               "--paid-devnet-profile", *self.profile[1:], "wallet", "native-pq", *args]
        run = subprocess.run(cmd, cwd=self.root, env=self.env, stdin=subprocess.DEVNULL,
                             capture_output=True, timeout=180)
        if reject:
            require(run.returncode > 0 and b"not a saved account carrier" in run.stderr, "wrong stale refusal")
            return
        require(run.returncode == 0, "native wallet: "+run.stderr.decode(errors="replace")[-360:])
        return json.loads(run.stdout)

    def status(self, point, owner, policy, phase):
        with ThreadPoolExecutor(4) as pool:
            rows = list(pool.map(lambda i: self.wallet(i, "status", "--owner", owner), range(4)))
        save(self.account/(phase+"-wallets.json"), rows)
        return wallet_state(rows, self.after, point, owner, policy)

    def funding(self, peers, txid, index, amount):
        entries = agree(peer.call("getUtxosByAddresses", dict(addresses=[self.payer]))["entries"] for peer in peers)
        coin = one_coin(entries, txid, index, amount, self.script)
        return dict(point=entries[0]["outpoint"], payer_seed=str(self.seed), accepting_daa=coin["blockDaaScore"],
                    output=dict(value=amount, scriptPublicKey=self.script, verboseData=None))

    def empty(self, point):
        after = self.beat(point, 240)
        require(self.fleet(synced=True) == after, "unsynced confirmation")
        self.observe_fences(after)
        return after

    def carry(self, point, signed):
        txid = signed["transactionId"]
        request = progress.pending(self.peers, point["sink"], txid)
        require(request["signedHash"] == signed["signedHash"] and self.fleet(synced=True) == point,
                "different pending signed packet")
        # Startup relay remains coinbase-only. A transaction never uses its repair path.
        child = progress.Progress.beat(self, point, 240, request)
        for peer in self.peers:
            progress.inclusion(peer, point, child, request)
        require(self.fleet(synced=True) == child, "missing selected account carrier")
        self.observe_fences(child)
        accepting = self.empty(child)
        receipt = agree(progress.carrier.receipt(peer, point["sink"], accepting["sink"], txid,
                                               signed["signedHash"]) for peer in self.peers)
        require(receipt and receipt["sources"] == [child["sink"]] and receipt["acceptingBlock"] == accepting["sink"]
                and receipt["parent"] == child["sink"], "account packet was not accepted on the expected child")
        self.record(receipt=receipt)
        return self.empty(accepting), receipt

    def balance(self, peers, point, signed, receipt):
        block = point["sink"]
        report = observe(peers, block, include_selected_daa=True, include_parent_daa=True)
        at = report["checkpoint"]
        require(at["block"] == block and at["parent"] == point["parent"]
                and at["parentStateRoot"] == point["parentRoot"] and at["daa"] == point["daa"]
                and at["genesis"] == self.after["genesis"] and at["params"] == self.after["consensusParamsId"]
                and at["schedule"] == self.after["consensusScheduleId"]
                and at["utxoCommitment"] != self.after["utxoCommitment"], "unexpected post-payment state")
        image = agree(pinned_carriage(peer, block) for peer in peers)
        require(image["root"] == point["parentRoot"] and image["parent"] == point["parent"], "wrong committed state")
        entries = agree(sorted(peer.call("getUtxosByAddresses", dict(addresses=[self.treasury]))["entries"],
                               key=lambda r: (r["outpoint"]["transactionId"], r["outpoint"]["index"])) for peer in peers)
        original = [r for r in entries if r["outpoint"]["transactionId"] == self.after["premineTxid"]]
        require(hashlib.sha256(progress.canonical(original)).hexdigest() == self.source["money"]["entriesSha256"],
                "original treasury or bond changed")
        fees = self.funding(peers, signed["transactionId"], 0, signed["change"])
        require(fees["accepting_daa"] == unsigned(receipt["acceptingDaa"]) == at["parentDaa"]
                and receipt["acceptingBlock"] == at["parent"], "fee change age differs from acceptance")
        for peer, node in zip(peers, report["nodes"], strict=True):
            require(node["sink"] == block and unsigned(node["virtualDaa"]) == point["virtual"]
                    and unsigned(node["importEpoch"]) == 0, "changed virtual score or import epoch")
            require(fence(peer, point["virtual"], self.activation)["armed"] is True, "inactive post-payment fence")
            require(peer.call("getBlockDagInfo")["sink"] == block, "selection changed after payment")
        return dict(checkpoint=at, carriage=image, feeOutput=fees["point"], remaining=fees["output"]["value"],
                    feeDaa=fees["accepting_daa"], treasury=entries, protected=self.source["money"],
                    virtualDaa=point["virtual"], importEpoch=0, nativeActivation=self.activation)

    def exercise(self, connected, active, connect, ports, prefix):
        with self.session(connected, active, connect, ports, prefix):
            point = self.fleet(synced=True)
            require(point["sink"] == self.source["checkpoint"]["block"] and self.epochs == [0]*4, "wrong account parent")
            self.observe_fences(point)
            fee = self.funding(self.peers, self.after["premineTxid"], 41, FLOAT)
            require(fee["accepting_daa"] == 0, "unexpected float age")
            net = network_domain("devnet-1", self.after["genesis"])
            previous = None
            actions = []
            def reserve(op, owner, message):
                self.check()
                self.status(point, owner, previous, op+"-before")
                require(self.fleet(synced=True) == point and not any(
                        p.call("getMempoolEntries", dict(includeOrphanPool=True, filterTransactionPool=False))["mempoolEntries"]
                        for p in self.peers), "busy parent before staging")
                # All cold copies share a single original fee custodian.
                intent = self.custody/"node-1/keys"/("native-fee-"+fee["point"]["transactionId"]+"-"+str(fee["point"]["index"]))
                self.check()
                progress.issue_once(intent, dict(genesis=self.after["genesis"], parent=point["sink"], operation=op,
                                                owner=owner, limit=FEES[op], message=message,
                                                packet=str(self.account/(op+".packet"))))

            for op, owner, policy, wire in account_commands(self.cli, self.openssl, self.account, net, offline=False,
                                                           reserve=reserve, guard=self.check):
                funding = self.account/(op+".funding")
                packet = self.account/(op+".packet")
                body = self.account/(op+".hex")
                with body.open("x") as f:
                    f.write(wire.hex())
                fee["fee_cap"] = FEES[op]
                save(funding, fee)
                args = ["account", "--owner", owner, "--operation", op, "--payload", body, "--funding", funding, "--out"]
                require(self.fleet(synced=True) == point, "different parent before fee signature")
                quote = self.wallet(0, *args, packet)
                save(self.account/(op+"-quote.json"), quote)
                stage = progress.document(packet)
                signed = check_stage(stage, quote, self.after, point, fee, wire, op)
                stale = self.account/(op+".stale")
                save(stale, dict(stage, source_parent=point["sink"]))
                self.wallet(0, *args, stale, "--resume", reject=True)
                require(self.fleet(synced=True) == point and progress.document(packet) == stage, "changed signed stage")
                progress.issue_once(self.account/(op+".submit"), dict(**signed, parent=point["sink"]))
                self.check()
                sent = self.wallet(0, *args, packet, "--resume", "--submit")
                require(sent == dict(quote, resumed=True, submitted=True) and progress.document(packet) == stage,
                        "submitted a different transaction")
                point, receipt = self.carry(point, signed)
                state = self.status(point, owner, policy, op+"-after")
                observed = self.balance(self.peers, point, signed, receipt)
                require(state["committedRoot"] == observed["checkpoint"]["palwCommitment"]
                        and state["parentDaa"] == observed["checkpoint"]["parentDaa"], "wrong policy commitment")
                row = dict(operation=op, signed=signed, receipt=receipt, state=state, balance=observed,
                           staleResumeRejected=True, feeInput=fee["point"])
                save(self.account/(op+"-accepted.json"), row)
                actions.append(row)
                previous = policy
                fee = self.funding(self.peers, signed["transactionId"], 0, signed["change"])
            require([r["operation"] for r in actions] == ["register", "rotate"]
                    and sum(r["signed"]["fee"] for r in actions) + signed["change"] == FLOAT, "fee imbalance")
            self.result = dict(point=point, owner=owner, policy=policy, actions=actions)
            self.record(stoppedAt=point, privateClock=True, publicMeasurement=False)

    def confirm(self, connect, phase):
        result = self.result
        last = result["actions"][-1]
        with ExitStack() as stack:
            peers = [stack.enter_context(closing(connect(i))) for i in range(4)]
            current = self.balance(peers, result["point"], last["signed"], last["receipt"])
            require(current == last["balance"], "account or UTXO state changed after restart")
            for row in result["actions"]:
                receipt = row["receipt"]
                proof = agree(progress.carrier.receipt(p, self.source["checkpoint"]["block"], result["point"]["sink"],
                                                       receipt["transactionId"], receipt["signedHash"]) for p in peers)
                require(proof == receipt, "missing accepted packet after restart")
        status = self.status(result["point"], result["owner"], result["policy"], phase)
        require(status == last["state"], "rotated authority changed after restart")
        save(self.account/(phase+"-balance.json"), current)
