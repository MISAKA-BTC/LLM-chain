"""Local synthetic records only. No RPC or signer."""
from copy import deepcopy
from hashlib import blake2b, sha256, sha3_512
import json
from pathlib import Path
import struct
import sys
from tempfile import TemporaryDirectory
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import t12_paid_final as final
import t12_paid_replay as audit
from check_decoder_work import tree, trace_records, work_ticket


def h(n):
    return f"{n:0128x}"


class Records(unittest.TestCase):
    def setUp(self):
        self.make_records(b"testnet-12", final.GENESIS)

    def make_records(self, network, genesis):
        profile = json.loads(audit.CANDIDATE.read_bytes())
        descriptor = bytes.fromhex(profile["descriptor"])
        attempt = bytes(range(32))
        ids, answer, slot, reg = [11, 12], [5], 7, h(2)
        readout = bytes(range(32))
        positions = [dict(position=0, tiles=4, root=h(3)),
                     dict(position=1, tiles=5, root=h(4), readout_first_tile=1)]
        roots = [tree(k, [struct.pack("<I", n) for n in vs], descriptor, attempt)
                 for k, vs in [(1, ids), (2, answer)]]
        roots.append(tree(3, [bytes(8)+readout], descriptor, attempt))
        roots.append(tree(4, trace_records(positions, ids, answer, 1, 8, False, roots), descriptor, attempt))
        ticket = work_ticket(descriptor, attempt, roots)
        chain = blake2b(struct.pack("<Q", len(network))+network+bytes.fromhex(genesis),
                        key=b"misaka-palw/attempt-v2/network-domain/v1").digest()
        claim = sha3_512(b"MISAKA/private/QF1/local-original/v1"+chain+bytes.fromhex(reg)+struct.pack(">Q",slot)
                         +attempt+b"".join(struct.pack("<Q",n)+r for n,r in roots)+ticket).hexdigest()
        common = dict(version=1, chain=chain.hex(), attempt=attempt.hex(), close=h(5),
                      inventory=profile["inventoryRoot"], descriptor=descriptor.hex(),
                      inputTokens=ids, decodeLimit=1, eos=2, gc2=None)
        body = dict(counts=[n for n,_ in roots], roots=[r.hex() for _,r in roots], ticket=list(ticket))
        self.p = [dict(common,slot=slot),
                  dict(position=0,tiles=4,root=h(3),token=11,readoutFirstTile=None,readoutHex=None),
                  dict(position=1,tiles=5,root=h(4),token=12,readoutFirstTile=1,readoutHex=readout.hex()),
                  dict(answer=answer,body=body,claim=claim)]
        self.g = deepcopy(self.p)
        self.g[0] = dict(common,actor=h(6),claim=claim,original=h(7),duty=h(8),deadline=100)
        self.r = dict(genesis=genesis,claim=claim,duty=h(8),actor=h(6),deadline=100,originalBlock=h(7),
                      close=h(5),slot=slot,reservation=h(9),attempt=attempt.hex(),approvalBlock=h(10),
                      g14Approval=dict(duty=h(8),actor=h(6),block=h(10),producerActor=h(11),executorActor=h(12)),
                      winner=dict(deepcopy(body),ticket=ticket.hex(),descriptor=descriptor.hex(),
                                  model=profile["classId"],tokenizerId=profile["tokenizerId"],
                                  inventoryRoot=profile["inventoryRoot"],registration=reg))
        self.args = dict(slot=slot,registration=reg,reservation=h(9))

    def run_check(self):
        return audit.check_records(self.r,self.p,self.g,network=b"testnet-12",**self.args)

    def test_read_pinned_worker_files(self):
        with TemporaryDirectory() as d:
            ev = dict(self.args)
            for key,data in (("producer",self.p),("replay",self.g)):
                path = Path(d)/key
                raw = b"".join(json.dumps(row).encode()+b"\n" for row in data)
                path.write_bytes(raw)
                ev[key] = (path,sha256(raw).hexdigest())
            self.assertEqual(audit.check_public(self.r,ev)["matchingPositions"],2)
            path.write_bytes(raw+b"\n")
            with self.assertRaisesRegex(ValueError,"digest"):
                audit.check_public(self.r,ev)
            for bad in (raw[:-1], b'{"n":1,"n":2}\n'+raw, b'{"n":NaN}\n'+raw):
                path.write_bytes(bad)
                with self.assertRaises(ValueError):
                    audit.read_journal(path,sha256(bad).hexdigest())

    def test_private_replay_cannot_qualify_on_public_network(self):
        self.make_records(b"devnet-1", h(44))
        with TemporaryDirectory() as d:
            evidence = dict(self.args)
            for k, rows in (("producer", self.p), ("replay", self.g)):
                path = Path(d)/k
                path.write_bytes(b"".join(json.dumps(r).encode()+b"\n" for r in rows))
                evidence[k] = audit.journal_pin(path)
            result = audit.check_isolated(self.r, evidence, h(44))
            self.assertEqual((result["matchingPositions"], result["matchingRoots"]), (2, 4))
            with self.assertRaises(ValueError):
                audit.check_public(self.r, evidence)
            with self.assertRaises(ValueError):
                audit.check_isolated(self.r, evidence, h(43))
            self.r["genesis"] = final.GENESIS
            with self.assertRaisesRegex(ValueError, "assignment"):
                audit.check_public(self.r, evidence)

    def test_foreign_scope_or_role(self):
        for key,value in (("actor",h(11)),("deadline",101),("original",h(8)),("duty",h(9)),("chain",h(42))):
            old = self.g[0][key]
            self.g[0][key] = value
            with self.subTest(key=key),self.assertRaises(ValueError):
                self.run_check()
            self.g[0][key] = old
        self.r["g14Approval"]["producerActor"] = h(6)
        with self.assertRaises(ValueError):
            self.run_check()

    def test_matching_but_corrupt_worker_records(self):
        for key,value in (("position",True),("token",9),("tiles",6),("root",h(45)),("readoutHex","ff"*32)):
            old = self.p[2][key]
            self.g[2][key] = self.p[2][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.run_check()
            self.g[2][key] = self.p[2][key] = old
        self.g.pop(1)
        with self.assertRaises(ValueError):
            self.run_check()

    def test_foreign_job_or_model(self):
        for key,value in (("slot",8),("reservation",h(40)),("registration",h(41))):
            old = self.args[key]
            self.args[key] = value
            with self.assertRaises(ValueError):
                self.run_check()
            self.args[key] = old
        self.r["winner"]["model"] = h(40)
        with self.assertRaises(ValueError):
            self.run_check()

    def test_claim_still_binds_registration_if_both_references_changed(self):
        self.args["registration"] = self.r["winner"]["registration"] = h(43)
        with self.assertRaisesRegex(ValueError, "signing ID"):
            self.run_check()
