"""Read enrollment and registered views over local RPC. Never handle secrets or write to disk."""
from contextlib import closing
from hashlib import sha256
import sys
import zipfile

import testnet12_mad2_follow as follow
import testnet12_mad2_window_worker as window
from testnet12_mad2_payments import canonical, document, require
from testnet12_ordinary_service import PORTS
from testnet12_ordinary_launcher import IBM
import testnet12_mad2_inputs as inputs
import testnet12_mad2_receipt_reads as receipts
from testnet12_mad2_index import project
from testnet12_mad2_reservation import BINDING


def config(peer, port, identity, stage, models, *, registered=False, model_points=None):
    require(type(registered) is bool, "invalid reader mode")
    gate = follow.gate
    gate.validate_model_ids(models)
    require(len(models) == 7 and port in PORTS.values() and set(identity) == set(gate.IDENTITY)
            and identity["genesis"] == gate.IDENTITY["genesis"], "wrong recheck policy")
    if stage is None:
        require(identity == gate.IDENTITY, "diagnostics require ordinary profile")
    else:
        require(stage["genesis"] == identity["genesis"]
                and all(identity[k] != gate.IDENTITY[k] for k in ("params", "schedule")), "missing successor")
    policy = dict(peer=peer, port=port, identity=identity, stage=stage, models=sorted(models), registered=registered)
    if model_points is not None:
        require(registered and port == PORTS[IBM] and isinstance(model_points, list)
                and 1 <= len(model_points) <= 2 and all(isinstance(k, str) and k.endswith(":0")
                and gate.digest64(k[:-2]) for k in model_points)
                and model_points == sorted(set(model_points)), "wrong model fee points")
        binding = BINDING + ":0"
        if stage is None:
            require(model_points == [binding], "only the binding is available before registration")
        else:
            require((binding in model_points) == (len(model_points) == 2), "wrong model change sources")
        policy["model_points"] = list(model_points)
    return policy


class Reader(window.Reader):
    def __init__(self, rpc, policy):
        self.issuer = policy["port"] == PORTS[IBM]
        self.capture = receipts.Capture(rpc) if policy["registered"] else None
        self.points = policy.get("model_points")
        self.remaining = 0
        self.consensus = policy["identity"]
        self.models, self.stage = policy["models"], policy["stage"]
        super().__init__(rpc, policy["peer"])

    def read(self, action, block):
        if action in ("scan", "open", "confirm"):
            self.remaining = 0
            result = super().read(action, block)
            if action == "confirm" and self.points:
                # Payment review and a fresh recheck following issuance.
                self.remaining = 2
            return result
        if action == "model-index":
            self.phase = "fees"
            require(self.issuer and self.capture and self.points and self.remaining and self.confirmed,
                    "no confirmed model fee reader")
            self.remaining -= 1
            node, cp = self.confirmed
            require(block == cp["block"] == node["sink"], "changed model fee tip")
            request = dict(node=self.who, sink=block, virtual=node["virtualDaa"], outpoints=self.points)
            return document(project(self.rpc, canonical(request)))
        self.remaining = 0
        allowed = ("receipts",) if self.capture else (("follow", "inputs") if self.issuer else ("follow",))
        require(action in allowed and self.confirmed is not None, "unconfirmed recheck")
        node, cp = self.confirmed
        self.confirmed = None
        require(block == cp["block"], "different block")

        if action == "receipts":
            rows = self.capture.read(cp, node["virtualDaa"], self.models, self.stage)
            return dict(block=block, virtual=node["virtualDaa"], epoch=node["importEpoch"],
                        peer=sha256(node["peer"].encode()).hexdigest(), rows=rows)
        if action == "inputs":
            self.phase = "fees"
            return inputs.capture(self.rpc, cp, node["virtualDaa"], self.who)

        def inspect(peer, cp, parent, rows):
            require(not follow.gate.history_counts(rows)["registration"], "first registration already observed")
            return follow.inspect_history(peer, cp, parent, rows, self.stage)

        result = follow.read_peer(self.rpc, cp, node["virtualDaa"], self.models, inspect, self.stage)
        require(result["currentAuthority"] is None and all(not row["miningAuthorized"]
                for row in result["models"].values()), "no longer pre-enrollment")
        expected = "original" if self.stage is None else "boundary_only"
        require(result["history"]["phase"] == expected, "not ready for first enrollment")
        return dict(view=result, block=block, virtual=node["virtualDaa"], epoch=node["importEpoch"],
                    peer=sha256(node["peer"].encode()).hexdigest())


def main():
    with zipfile.ZipFile(sys.argv[0]) as z:
        policy = config(**document(z.read("policy.json")))
    with closing(follow.WsRpc(port=policy["port"], timeout=30)) as rpc:
        reader = Reader(rpc, policy)
        print(canonical(dict(ready=sha256(canonical(policy)).hexdigest())).decode(), flush=True)
        for seq in range(512):
            raw = sys.stdin.buffer.readline(window.LIMIT+1)
            if not raw:
                return
            require(len(raw) <= window.LIMIT and raw.endswith(b"\n"), "oversized recheck")
            request = document(raw)
            require(type(request["seq"]) is int and request["seq"] == seq, "reordered recheck")
            response = window.reply(reader, seq, request)
            print(canonical(response).decode(), flush=True)
            if "rejected" in response:
                return
