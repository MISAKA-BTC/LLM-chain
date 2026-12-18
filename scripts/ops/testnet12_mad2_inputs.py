"""One fresh enrollment fee and template read. No signing, writes or arbitrary RPC forwarding."""
from hashlib import sha256

from palw_fleet_pin import identity
from smol_admission_carriers import FeeIndexPeer
from testnet12_mad2_fee_probe import check_inputs, MATURITY_DAA
from testnet12_mad2_handoff import same
from testnet12_mad2_index import project
from testnet12_mad2_payments import canonical, document, gate, require
from testnet12_mad2_tip import boundary, post_root, read_candidate
from testnet12_mad2_window_worker import FEE_INPUTS

LIMIT = 512 << 10


def template(rpc, point, virtual, epoch):
    """Check actual template DAA, including flat edges, against the selected post-state."""
    before = boundary(rpc)
    require(before["sink"] == point["block"] and before["virtualDaa"] == virtual
            and before["importState"]["importSessionEpoch"] == epoch, "moved enrollment template")
    root = post_root(rpc, point, epoch)
    candidate = read_candidate(rpc, point, root, before)
    require(same(before, boundary(rpc)), "changed parents or import during template read")
    return candidate


def inspect(peer, cp, virtual, who):
    require(same(identity(peer), who) and all(who[k] == cp[k] for k in gate.IDENTITY),
            "different enrollment node")
    coins = check_inputs(peer, cp, virtual, MATURITY_DAA)
    require(sha256(canonical(coins)).hexdigest() == FEE_INPUTS, "different first enrollment inputs")
    candidate = template(peer, cp, virtual, who["importEpoch"])
    require(same(identity(peer), who), "changed enrollment reader")
    return candidate


def capture(rpc, cp, virtual, who):
    """Only the fixed checks below may choose RPC methods. The full address index stays local."""
    rows = []

    class Record:
        def call(self, method, params=None):
            result = rpc.call(method) if params is None else rpc.call(method, params)
            if method == "getBlockTemplate":
                # No transactions or payout data are required by read_candidate.
                result = dict(isSynced=result["isSynced"], block=dict(header=result["block"]["header"]))
            rows.append([method, params, result])
            return result

    def fetch(raw):
        reply = project(rpc, raw)
        rows.append(["project", document(raw), document(reply)])
        return reply

    inspect(FeeIndexPeer(Record(), fetch), cp, virtual, who)
    result = dict(checkpoint=cp, virtual=virtual, rows=rows)
    require(len(canonical(result)) < LIMIT - 128, "oversized fee response")
    return result


def replay(result, cp, virtual, who):
    """Re-run all checks, including the independent virtual UTXO and import reads, in order."""
    require(set(result) == {"checkpoint", "virtual", "rows"} and same(cp, result["checkpoint"])
            and same(virtual, result["virtual"]) and isinstance(result["rows"], list)
            and len(canonical(result)) < LIMIT - 128, "wrong fee snapshot")
    rows = iter(result["rows"])

    class Replay:
        def call(self, method, params=None):
            row = next(rows, None)
            require(isinstance(row, list) and len(row) == 3 and same(row[:2], [method, params]),
                    "incomplete or reordered fee observations")
            return row[2]

    rpc = Replay()
    peer = FeeIndexPeer(rpc, lambda raw: canonical(rpc.call("project", document(raw))))
    candidate = inspect(peer, cp, virtual, who)
    require(not any(True for _ in rows), "extra fee observations")
    return candidate


def confirm(channel, peer, cp, virtual, service):
    """Use the IBM channel just confirmed by running.collect. Keep a separate direct node check."""
    who = dict(peer=service["peer"], importEpoch=service["importEpoch"], **{k: cp[k] for k in gate.IDENTITY})
    result = channel.read("inputs", cp["block"])
    candidate = replay(result, cp, virtual, who)
    require(same(identity(peer), who), "different direct issuer")
    current = boundary(peer)
    require(current["sink"] == cp["block"] and current["virtualDaa"] == virtual
            and current["parents"] == candidate["parents"]
            and current["importState"]["importSessionEpoch"] == who["importEpoch"],
            "changed issuer after fee inspection")
    return candidate
