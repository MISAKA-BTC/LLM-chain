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

    def make_records(self, network, genesis, profile=None):
        profile = profile or json.loads(audit.CANDIDATE.read_bytes())
        descriptor = bytes.fromhex(profile["descriptor"])
        attempt = bytes(range(32))
        ids, answer, slot, reg = [11, 12], [5], 7, h(2)
        if "frame" in profile:
            prefix, digits, middle, suffix = profile["frame"]
            ids = prefix + [digits[int(x, 16)] for x in attempt.hex()] + middle + ids + suffix
        readout = bytes(range(32))
        positions = [dict(position=i, tiles=4, root=h(3+i)) for i in range(len(ids))]
        positions[-1].update(tiles=5, readout_first_tile=1)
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
        self.p = [dict(common,slot=slot)]
        for token, row in zip(ids, positions, strict=True):
            first = row.get("readout_first_tile")
            self.p.append(dict(position=row["position"], tiles=row["tiles"], root=row["root"], token=token,
                               readoutFirstTile=first, readoutHex=None if first is None else readout.hex()))
        self.p.append(dict(answer=answer,body=body,claim=claim))
        self.g = deepcopy(self.p)
        self.g[0] = dict(common,actor=h(6),claim=claim,original=h(7),duty=h(8),deadline=100)
        self.r = dict(genesis=genesis,claim=claim,duty=h(8),actor=h(6),deadline=100,originalBlock=h(7),
                      close=h(5),slot=slot,reservation=h(9),attempt=attempt.hex(),approvalBlock=h(10),
                      g14Approval=dict(duty=h(8),actor=h(6),block=h(10),producerActor=h(11),executorActor=h(12)),
                      winner=dict(deepcopy(body),ticket=ticket.hex(),descriptor=descriptor.hex(),
                                  model=profile["classId"],tokenizerId=profile["tokenizerId"],
                                  inventoryRoot=profile["inventoryRoot"],registration=reg))
        if "accepted" in profile:
            self.r["winner"]["accepted"] = profile["accepted"]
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

    def fleet(self, directory, initial=None):
        from paid_model_admission_fleet import BASE
        from t12_paid_profiles import fleet_pin

        def data(name, raw):
            path = directory / name
            path.write_bytes(raw)
            return str(path)

        def pin(name, value):
            raw = json.dumps(value).encode()
            return dict(path=data(name, raw), sha256=sha256(raw).hexdigest())

        rows = [dict(classId=BASE, artifactRoot=h(600))]
        workers = []
        admission = dict(point=dict(block=h(500), daa=100), models={})
        for i in range(6 if initial is None else len(initial)):
            if initial is None:
                model, root, accepted = h(100+i), h(200+i), h(300+i)
            else:
                chosen = initial[i]
                model, root, accepted = chosen["model"], chosen["artifact"], chosen["acceptedModel"]
            rows.append(dict(classId=model, artifactRoot=root))
            tokenizer = bytes([i,1,2,3])
            tid = blake2b(struct.pack("<Q", len(tokenizer))+tokenizer, key=b"MISAKA/PALW/BASE0/TOKENIZER/V1\0\0").digest()
            base = (bytes.fromhex(h(400+i)+root)+struct.pack("<I",2)+tid+
                    struct.pack("<IBIBHHII",1,1,2,1,2,3,4,8))
            frame = blake2b(base, key=b"MISAKA/PALW/TIR/local-decoder-final-carry/v1").digest()
            for part in ([i], list(range(16)), [21], [23]):
                frame += struct.pack(f"<{1+len(part)}I", len(part), *part)
            descriptor = blake2b(frame, key=b"MISAKA/PALW/TIR/hex64-decoder-frame/v1").hexdigest()
            opening = dict(base=data(f"base-{i}",base),frame=data(f"frame-{i}",frame))
            request = dict(hex64=opening, tokenizer=data(f"tokenizer-{i}",tokenizer), accepted=accepted, slot=7, decode_limit=1)
            grant = pin(f"request-{i}",request)
            series = pin(f"series-{i}",dict(genesis=h(44), assignments=[dict(request=grant["path"])]))
            workers.append(dict(command="mine-paid-series",manifest=series, modelIds=[model]))
            reg = dict(artifactRoot=root,status="observed",classStatus="Active",isBaseClass=False)
            vote = dict(authorized=True,miningAuthorized=True,stopped=False,model=model,registeredTirInventoryRoot=root,
                        effectiveAdmissionYes=True,effectiveAdmissionBlock=accepted,
                        effectiveAdmissionOpening=dict(artifactRoot=root,descriptor=descriptor,registrationRef=h(700+i)),
                        containerBinding=dict(containerRoot=h(800+i),boundDaa=80))
            admission["models"][model] = (reg, dict(status="observed",model=vote))
        plan = dict(genesis=h(44), workers=workers, fleetRegistry=pin("registry",dict(classes=rows)),
                    consensusParamsId="12"*32,consensusScheduleId="34"*32)
        if initial is not None:
            plan.update(genesisModels=initial, directService={})
            plan["workers"].pop(0)
            for i, row in enumerate(initial):
                reg, view = admission["models"][row["model"]]
                reg["registeredDaa"] = 0
                vote = view["model"]
                opening = vote["effectiveAdmissionOpening"]
                if i == 0:
                    opening["descriptor"] = json.loads(audit.CANDIDATE.read_bytes())["descriptor"]
                row["descriptor"] = opening["descriptor"]
                vote.update(genesisMarket=True, marketExists=True, genesisReference=row["acceptedModel"],
                            genesisOpening=opening, effectiveAdmissionOpening=None,
                            effectiveAdmissionYes=None, effectiveAdmissionBlock=None)
                vote["containerBinding"]["containerRoot"] = row["container"]
                opening["registrationRef"] = row["registrationRef"]
        self.assertEqual(set(fleet_pin(plan)["modelDecisions"]), set(admission["models"]))
        return plan, admission

    def test_w15_resident_plus_four_requires_distinct_genesis_decoders(self):
        from w15_fixture import catalog
        from t12_paid_profiles import fleet_pin
        with TemporaryDirectory() as directory:
            rows = catalog()
            plan, admission = self.fleet(Path(directory), rows)
            fleet = audit.isolated_fleet(plan, admission)
            self.assertEqual(len(fleet), 5)
            self.assertEqual(fleet[rows[0]["model"]]["slots"], [])
            self.assertEqual(fleet_pin(plan)["genesisModels"], rows)
            for field in ("descriptor", "acceptedModel", "artifact", "sourceModel"):
                other = deepcopy(plan)
                other["genesisModels"][2][field] = rows[1][field]
                with self.subTest(field=field), self.assertRaises(ValueError):
                    fleet_pin(other)
            with self.assertRaises(ValueError):
                fleet_pin(dict(plan, workers=plan["workers"][:-1]))

    def test_six_ordinary_models_reopen_decoders_and_recompute_every_ticket(self):
        with TemporaryDirectory() as d:
            root = Path(d)
            fleet = audit.isolated_fleet(*self.fleet(root))
            self.assertEqual(len(fleet), 6)
            for model, profile in fleet.items():
                self.make_records(b"devnet-1", h(44), profile)
                evidence = dict(self.args)
                for key, records in (("producer",self.p),("replay",self.g)):
                    path = root/key
                    path.write_bytes(b"".join(json.dumps(row).encode()+b"\n" for row in records))
                    evidence[key] = audit.journal_pin(path)
                checked = audit.check_isolated(self.r, evidence, h(44), fleet=fleet)
                self.assertEqual(checked["admission"]["classId"], model)
                self.assertEqual(checked["matchingRoots"], 4)
                self.assertEqual(checked["matchingPositions"], len(self.p)-2)
                for field in ("model","descriptor","inventoryRoot","accepted","tokenizerId","ticket"):
                    old = self.r["winner"][field]
                    self.r["winner"][field] = h(23)
                    with self.subTest(model=model,field=field), self.assertRaises(ValueError):
                        audit.check_isolated(self.r, evidence, h(44), fleet=fleet)
                    self.r["winner"][field] = old
                with self.assertRaises(ValueError):
                    audit.check_isolated(self.r, evidence, h(44))
                with self.assertRaises(ValueError):
                    audit.check_records(self.r,self.p,self.g,network=b"testnet-12",fleet=fleet,**self.args)
                for field, value in (("eos",3),("gc2",{})):
                    old = self.p[0][field]
                    self.p[0][field] = self.g[0][field] = value
                    with self.assertRaisesRegex(ValueError,"admitted decoder"):
                        audit.check_records(self.r,self.p,self.g,network=b"devnet-1",fleet=fleet,**self.args)
                    self.p[0][field] = self.g[0][field] = old

    def test_genesis_profile_requires_selected_initial_class_and_no_mixed_vote(self):
        with TemporaryDirectory() as d:
            plan, admission = self.fleet(Path(d))
            model = h(105)
            reg, view = admission["models"][model]
            row = view["model"]
            reg["registeredDaa"] = 0
            row.update(genesisMarket=True, marketExists=True, genesisReference=row["effectiveAdmissionBlock"],
                       genesisOpening=row["effectiveAdmissionOpening"], effectiveAdmissionOpening=None,
                       effectiveAdmissionBlock=None, effectiveAdmissionYes=None)
            self.assertEqual(audit.isolated_fleet(plan, admission)[model]["accepted"], row["genesisReference"])
            for changes in (dict(effectiveAdmissionYes=True), dict(genesisReference=h(40)), dict(marketExists=False),
                            dict(genesisOpening=None), dict(effectiveAdmissionOpening=row["genesisOpening"])):
                other = deepcopy(admission)
                other["models"][model][1]["model"].update(changes)
                with self.assertRaises(ValueError):
                    audit.isolated_fleet(plan, other)
            reg["registeredDaa"] = 1
            with self.assertRaises(ValueError):
                audit.isolated_fleet(plan, admission)

    def test_fleet_rejects_partial_admission_wrong_registration_or_changed_preimages(self):
        from paid_model_admission_fleet import BASE
        with TemporaryDirectory() as d:
            root = Path(d)
            plan, admission = self.fleet(root)
            with self.assertRaisesRegex(ValueError, "changed paid decoder"):
                audit.isolated_fleet(plan,admission,expected_digest="f"*64)
            for key, wrong in (("effectiveAdmissionBlock", h(40)), ("miningAuthorized", False),
                               ("effectiveAdmissionYes", False), ("stopped", True)):
                other = deepcopy(admission)
                other["models"][h(105)][1]["model"][key] = wrong
                with self.subTest(key=key), self.assertRaises(ValueError):
                    audit.isolated_fleet(plan, other)
            altered = deepcopy(plan)
            altered["workers"][0]["modelIds"][0] = BASE
            with self.assertRaises(ValueError):
                audit.isolated_fleet(altered,admission)
            with self.assertRaises(ValueError):
                audit.isolated_fleet(dict(plan,workers=plan["workers"][:-1]),admission)
            for name in ("tokenizer-2","base-2","frame-2","registry","series-2"):
                path = root/name
                saved = path.read_bytes()
                path.write_bytes(saved+b"x")
                with self.subTest(name=name), self.assertRaises(ValueError):
                    audit.isolated_fleet(plan,admission)
                path.write_bytes(saved)
