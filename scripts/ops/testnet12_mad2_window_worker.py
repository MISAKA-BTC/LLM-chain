"""Bounded, read-only T12 RPC phases. Only the local JSON port and peer are pinned."""
from contextlib import closing
from hashlib import sha256
import json
import sys
import zipfile

from palw_fleet_pin import identity, selected, read_checkpoint, confirm_checkpoint
import testnet12_mad2_tip as tip
from testnet12_public_fence_preflight import IDENTITY, digest64, require, unique_object

LIMIT = 65536


class Reader:
    def __init__(self, rpc, expected):
        self.rpc = rpc
        self.who = identity(rpc)
        self.opened = self.confirmed = None
        require(sha256(self.who["peer"].encode()).hexdigest() == expected
                and all(self.who[k] == v for k, v in IDENTITY.items()), "wrong ordinary reader")

    def read(self, action, block):
        if action == "scan":
            require(block is None, "unexpected scan input")
            cut = tip.boundary(self.rpc)
            at = selected(self.rpc, cut["sink"])
            require(cut["importState"]["importSessionEpoch"] == self.who["importEpoch"]
                    and cut["virtualDaa"] >= at["daa"], "different import or clock")
            return dict(block=at["block"], daa=at["daa"], virtual=cut["virtualDaa"], parents=cut["parents"])
        require(digest64(block), "wrong block")
        if action == "open":
            self.opened = self.confirmed = None
            node, cp = read_checkpoint(self.rpc, block, include_parent_daa=True)
            require(node == self.who, "different reader")
            self.opened = (node, cp)
            return node.copy(), cp
        if action == "confirm":
            require(self.opened is not None and self.opened[1]["block"] == block, "no matching checkpoint")
            node, cp = self.opened
            self.opened = None
            row = confirm_checkpoint(self.rpc, node, cp, include_selected_daa=True)
            require(row["sink"] == block, "new tip")
            self.confirmed = (row, cp)
            return row
        require(action == "view" and self.confirmed is not None and self.confirmed[1]["block"] == block,
                "missing confirmed observation")
        node, cp = self.confirmed
        self.confirmed = None
        return tip.sample(self.rpc, node, cp, False)


def main():
    with zipfile.ZipFile(sys.argv[0]) as source:
        config = json.loads(source.read("policy.json"), object_pairs_hook=unique_object)
    require(config["port"] in (26314, 26344, 26354, 35354), "wrong RPC port")
    with closing(tip.WsRpc(port=config["port"], timeout=30)) as rpc:
        reader = Reader(rpc, config["peer"])
        print(json.dumps(dict(ready=config["peer"])), flush=True)
        for sequence in range(2048):
            raw = sys.stdin.buffer.readline(LIMIT+1)
            if not raw:
                return
            require(len(raw) <= LIMIT and raw.endswith(b"\n"), "bad request")
            request = json.loads(raw, object_pairs_hook=unique_object)
            require(request["seq"] == sequence, "wrong sequence")
            result = reader.read(request["action"], request["block"])
            print(json.dumps(dict(seq=sequence, result=result), allow_nan=False, separators=(",", ":")), flush=True)
