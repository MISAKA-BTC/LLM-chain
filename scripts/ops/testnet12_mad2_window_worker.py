"""Bounded, read-only T12 RPC phases. Only the local JSON port and peer are pinned."""
from contextlib import closing
from hashlib import sha256
import json
import sys
import zipfile

from misaka_wrpc_json import WsRpcError
from palw_fleet_pin import identity, selected, read_checkpoint, confirm_checkpoint
import testnet12_mad2_tip as tip
import testnet12_mad2_balances as balances
from testnet12_mad2_fee_probe import check_inputs, MATURITY_DAA
from testnet12_public_fence_preflight import IDENTITY, digest64, require, unique_object

LIMIT = 65536
# Fixed post-binding enrollment + consent inputs, as projected by cli_compat.compare.
# Scope ends at first enrollment. Neither this check nor the CLI reserves them.
FEE_INPUTS = "425fda2a056aad50b74494fa72c67fb00d80c1ce2de0752ec4babc4f0d0264fe"


# Do not return exception text, response data, identifiers or traceback frames over SSH.
TEMPLATE_ERRORS = {
    "unsynced_mad2_template": "template_unsynced",
    "bad_mad2_template_parents": "template_format",
    "invalid_mad2_candidate_parents": "template_parents",
    "changed_mad2_virtual_parents": "template_parents",
    "wrong_mad2_candidate_clock_or_root": "template_clock_or_root",
}
CLOCK_ERRORS = {
    "new tip": "sink_changed",
    "selected_tip_moved": "sink_changed",
    "virtual_daa_moved": "virtual_changed",
    "virtual_parents_moved": "parents_changed",
}
CLOCK_PHASES = frozenset(CLOCK_ERRORS.values()) | {"import_changed"}
FAILURES = CLOCK_PHASES | frozenset(TEMPLATE_ERRORS.values()) | frozenset(("template_rpc", "template_timeout", "observation", "clock", "balances", "fees", "candidate", "closing", "moved",
                      "post_root", "kernel", "post_recheck", "history"))
MOVED = frozenset(("expired before final reads", "changed during final reads",
                   "PALW lock observation differs from selected sink or virtual DAA",
                   "first fee point moved", "selected_tip_moved", "virtual_daa_moved",
                   "virtual_parents_moved", "new tip", "different_kernel_owner", "kernel_owner_changed"))


def reply(reader, sequence, request):
    reader.phase = "observation"
    try:
        result = reader.read(request["action"], request["block"])
    except Exception as exc:
        code = reader.phase
        if code == "candidate":
            if isinstance(exc, WsRpcError):
                code = "template_rpc"
            elif isinstance(exc, TimeoutError):
                code = "template_timeout"
            elif isinstance(exc, ValueError):
                code = TEMPLATE_ERRORS.get(str(exc), code)
        if isinstance(exc, ValueError) and str(exc) in MOVED and code not in CLOCK_PHASES:
            code = CLOCK_ERRORS.get(str(exc), "moved")
        return dict(seq=sequence, rejected=code if code in FAILURES else "observation")
    return dict(seq=sequence, result=result)


class Reader:
    consensus = IDENTITY

    def __init__(self, rpc, expected, *, tracked=None):
        require(tracked is None or balances.digest(tracked) == balances.QUERY, "unexpected reward query")
        self.tracked = tracked
        self.rpc = rpc
        self.who = identity(rpc)
        self.opened = self.confirmed = None
        require(sha256(self.who["peer"].encode()).hexdigest() == expected
                and all(self.who[k] == v for k, v in self.consensus.items()), "wrong reader profile")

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
        require(action in ("view", "final") and self.confirmed is not None and self.confirmed[1]["block"] == block,
                "missing confirmed observation")
        node, cp = self.confirmed
        self.confirmed = None
        if action == "view":
            def mark(name):
                self.phase = name
            return tip.sample(self.rpc, node, cp, False, phase=mark)
        require(self.tracked is not None, "missing final reward query")
        self.phase = "clock"
        clock = tip.boundary(self.rpc)
        virtual = node["virtualDaa"]
        require(clock["sink"] == block and clock["virtualDaa"] == virtual
                and clock["importState"]["importSessionEpoch"] == node["importEpoch"], "expired before final reads")
        self.phase = "balances"
        checked = balances.read(self.rpc, self.tracked, cp, virtual, node)
        self.phase = "fees"
        fees = balances.digest(check_inputs(self.rpc, cp, virtual, MATURITY_DAA))
        require(fees == FEE_INPUTS, "different fee inputs at cutover")
        self.phase = "candidate"
        view = tip.sample(self.rpc, node, cp, False)
        self.phase = "closing"
        require(tip.boundary(self.rpc) == clock and identity(self.rpc) == self.who,
                "changed during final reads")
        return dict(block=block, peerSha256=sha256(node["peer"].encode()).hexdigest(),
                    importEpoch=node["importEpoch"], tracked=checked, feeInputsSha256=fees,
                    viewSha256=balances.digest(view), signingAuthorized=False, activationAllowed=False)


def main():
    with zipfile.ZipFile(sys.argv[0]) as source:
        config = json.loads(source.read("policy.json"), object_pairs_hook=unique_object)
    require(config["port"] in (26314, 26344, 26354, 35354), "wrong RPC port")
    with closing(tip.WsRpc(port=config["port"], timeout=30)) as rpc:
        reader = Reader(rpc, config["peer"], tracked=config.get("tracked"))
        print(json.dumps(dict(ready=config["peer"])), flush=True)
        for sequence in range(2048):
            raw = sys.stdin.buffer.readline(LIMIT+1)
            if not raw:
                return
            require(len(raw) <= LIMIT and raw.endswith(b"\n"), "bad request")
            request = json.loads(raw, object_pairs_hook=unique_object)
            require(request["seq"] == sequence, "wrong sequence")
            response = reply(reader, sequence, request)
            print(json.dumps(response, allow_nan=False, separators=(",", ":")), flush=True)
            if "rejected" in response:
                return
