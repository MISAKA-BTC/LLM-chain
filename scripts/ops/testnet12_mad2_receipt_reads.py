"""Fresh RPC reads for the registered MAD2 branch. No keys, writes or caller-selected methods.

Only transfer identical replies once per connection. Each peer reads every item
anew. The controller replays the full observation, including the four signatures.
"""
from hashlib import sha256, sha3_512

from smol_admission_carriers import ENROLLMENT_INPUT, CONSENT_FEE_INPUT
import testnet12_mad2_follow as follow
from testnet12_mad2_payments import canonical, document, require

LIMIT = 12 << 20
MAX_ROWS = 40


class Capture:
    def __init__(self, rpc):
        self.rpc = rpc
        self.previous = set()

    def read(self, cp, virtual, models, stage):
        rows = []
        hashes = set()
        size = 0

        class Record:
            def call(_, method, params):
                nonlocal size
                response = self.rpc.call(method, params)
                raw = canonical([method, params, response])
                size += len(raw)
                require(size < LIMIT - 8192 and len(rows) < MAX_ROWS, "large registration read")
                digest = sha256(raw).hexdigest()
                rows.append([digest] if digest in self.previous else [digest, response])
                hashes.add(digest)
                return response

        def inspect(peer, cp, parent, rows):
            # This pass selects only the data to transport. The controller must
            # still run inspect_history with the pinned original submission.
            view = follow.history(rows, stage, parent["daa"])
            if stage is None:
                require(view["phase"] == "original", "wrong ordinary diagnostic")
                return {}
            require(view["phase"] == "registered", "first enrollment not committed")
            follow.crossing(peer, stage)
            receipt = follow.selected(peer, view["registrationBlock"])
            child, _ = follow.accepted_child(peer, receipt)
            follow.read_committed_court_rows(peer, dict(child, parentStateRoot=child["palwCommitment"]))
            peer.call("getBlock", dict(hash=receipt["block"], includeTransactions=True))
            peer.call("getPalwStateProof", dict(blockHash=receipt["block"], collection="bonds"))
            follow.selected(peer, receipt["parent"])
            peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=[ENROLLMENT_INPUT, CONSENT_FEE_INPUT]))
            return {}

        follow.read_peer(Record(), cp, virtual, models, inspect, stage)
        self.previous = hashes
        return rows


class Replay:
    def __init__(self):
        self.previous = {}

    def read(self, rows, cp, virtual, models, stage, submission):
        require(isinstance(rows, list) and 0 < len(rows) <= MAX_ROWS, "wrong receipt reply count")
        old, self.previous = self.previous, {}
        current = {}
        remaining = iter(rows)
        size = 0

        class Peer:
            def call(_, method, params):
                nonlocal size
                row = next(remaining, None)
                require(isinstance(row, list) and len(row) in (1, 2) and type(row[0]) is str,
                        "missing receipt observation")
                digest = row[0]
                if len(row) == 1:
                    require(digest in old, "unrecognized receipt reference")
                    reply = document(old[digest])
                else:
                    reply = row[1]
                raw = canonical([method, params, reply])
                size += len(raw)
                require(size < LIMIT - 8192 and sha256(raw).hexdigest() == digest,
                        "different receipt RPC, arguments or reply")
                current[digest] = canonical(reply)
                return reply

        stage_id = None
        if stage is not None:
            stage_id = sha3_512(follow.DOMAIN + follow.encoded(stage)).hexdigest()
            require(submission is not None and submission["enrollment"]["stageId"] == stage_id,
                    "missing or changed first submission boundary")
        else:
            require(submission is None, "ordinary diagnostic with submission")

        def inspect(peer, cp, parent, rows):
            return follow.inspect_history(peer, cp, parent, rows, stage, owner_stage_id=stage_id, submission=submission)

        result = follow.read_peer(Peer(), cp, virtual, models, inspect, stage)
        require(not any(True for _ in remaining), "extra receipt observations")
        if submission is not None:
            pair = result["history"]["pair"]
            require(pair["ownerSignaturesIndependentlyVerified"] is True
                    and pair["submission"]["virtualDaa"] == virtual, "different owner audit or fee clock")
        self.previous = current
        return result
