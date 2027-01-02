"""Offline W10 encoding and custody regressions. No transactions or network."""
import hashlib
import json
from pathlib import Path
import struct
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import mac_paid_devnet_genesis as base
import paid_direct_genesis as direct


def public(_, seed):
    return hashlib.shake_256(b"fixture only"+seed).digest(2592)


def plan():
    # Structural fixture, not a live calendar or permission to sign.
    def row(blue, daa, freeze):
        return dict(vssAndFreezeBlue=blue, releaseFromDaa=daa,
                    deadlineExclusiveDaa=daa+2, freezePolicy=freeze)
    return dict(fullDaa=15, openDaa=16, startUntilExclusive=21,
                serviceUntilExclusive=58, evidenceUntilExclusive=95,
                successorUntilExclusive=98, successorEvidenceUntilExclusive=135,
                exposureSompi=100, cumulativeCap=2000, feeCaps=[200, 300, 400, 500],
                maxCandidates=8, faultBound=1, commonManagement=True, suite="10"*64,
                rounds=dict(EXEC=row([31, 32, 33, 34, 35, 38], 30, "11"*64),
                            PANEL=row([31, 32, 33, 34, 35, 39], 32, direct.G14.hex()),
                            ROLE=row([32, 33, 34, 35, 36, 40], 34, "12"*64)))


class DirectGenesis(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name) / "fresh"
        self.root.mkdir(mode=0o700)
        self.input = self.root.parent / "plan.json"
        self.input.write_text(json.dumps(plan()))
        for fn, options in (("check_genesis_openssl", dict(return_value="fixture")),
                            ("_derive_public_key", dict(side_effect=public))):
            mock = patch.object(base, fn, **options)
            mock.start()
            self.addCleanup(mock.stop)

    def generate(self):
        return base.prepare_direct(self.root, self.input)

    def keys(self, i):
        return self.root/f"node-{i+1}"/"keys"

    def test_wire_and_four_public_identities_match_eight_private_nodes(self):
        self.input.write_text(json.dumps(dict(plan(),registrationVersion=1)))
        pin = self.generate()
        data = (self.root/direct.MANIFEST).read_bytes()
        summary = json.loads((self.root/direct.SUMMARY).read_bytes())
        self.assertEqual(hashlib.sha256(data).hexdigest(), pin)
        self.assertEqual(summary["manifestSha256"], pin)
        self.assertEqual(struct.unpack_from("<8sIQQ", data), (b"MSKPDW10", 1, 15, 16))
        self.assertEqual(len(data), 85812+14002+2432)
        self.assertFalse(any(data[188:188+4*2592+11*8]))
        self.assertFalse(any(self.root.rglob("*predecessor*")))
        self.assertEqual(data[85812:99814], base.smollm2_opening())
        config = data[99814:]
        self.assertEqual(struct.unpack_from("<HQ", config), (1, 1))
        self.assertEqual(struct.unpack_from("<QQ", config, len(config)-16), (98, 135))
        self.assertEqual(config[-80:-16], bytes.fromhex("12"*64))
        rules = hashlib.sha3_512(b"MISAKA/TB1/direct/rules/v1" + b"TB1G1C01TB1G1R01TB1G1S01\x01\x00").digest()
        self.assertEqual(summary["tb1DirectService"], dict(openDaa=16, rulesId=rules.hex(),
            configuration=hashlib.sha3_512(b"MISAKA/TB1/direct/genesis/v1" + rules + config).hexdigest()))
        self.assertEqual(config[1850:1914], direct.STAGE)
        for i in range(8):
            home = self.keys(i)
            def pub(path):
                return public(None, path.read_bytes())
            owner, operator = (pub(home/f"bond-{i}-{role}.seed") for role in ("owner", "operator"))
            offset = 188 + 4*2592 + 11*8 + 2592 + i*2*2592
            self.assertEqual(data[offset:offset+2*2592], owner+operator)
            self.assertEqual(len(list(home.glob("bond-*.seed"))), 2)
            if i >= 4:
                self.assertFalse((home/"common-87-keys").exists())
                continue
            seat = config[10+i*460:10+(i+1)*460]
            self.assertEqual(struct.unpack_from("<I", seat)[0], i)
            self.assertEqual(struct.unpack_from("<Q", seat, 452)[0], plan()["feeCaps"][i])
            for j, key in enumerate((owner, operator)):
                identity = hashlib.blake2b((2592).to_bytes(8, "little")+key,
                                           key=b"misaka-palw/state-v2/operator-id/v1").digest()
                self.assertEqual(seat[4+j*64:68+j*64], identity)
            for j, name in enumerate(direct.DUTY_FILES):
                identity = hashlib.sha3_512(b"MISAKA/TB1/common-role/channel-key/v2"
                                            + pub(home/"common-87-keys"/name)).digest()
                self.assertEqual(seat[132+j*64:196+j*64], identity)
            payer = hashlib.blake2b(pub(home/"direct-payer.seed"), key=b"kaspa-pq-v2/address/mldsa87").digest()
            self.assertEqual(seat[388:452], payer)
        private = [*self.root.rglob("*.seed"), *self.root.rglob("storage.key")]
        self.assertEqual(len(private), 59)
        self.assertEqual(len({p.read_bytes() for p in private}), len(private))
        for signer in direct.JOB_SIGNERS:
            self.assertEqual(list(self.root.rglob(signer)), [self.keys(0)/signer])
            if signer == direct.JOB_SIGNERS[1]:
                self.assertEqual(pub(self.keys(0)/signer), data[13236:15828])
            else:
                self.assertNotIn(pub(self.keys(0)/signer), data)
        for path in private:
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            material = path.read_bytes()
            self.assertEqual(len(material), 32)
            self.assertFalse(material in data or material.hex() in json.dumps(summary))

    def test_fresh_default_binds_v2_depth_and_distinct_duty_funds(self):
        self.assertNotIn("registrationVersion",plan())
        self.generate()
        data = (self.root/direct.MANIFEST).read_bytes()
        config = data[99814:]
        self.assertEqual(struct.unpack_from("<HQ",config), (2,1))
        summary = json.loads((self.root/direct.SUMMARY).read_bytes())['tb1DirectService']
        self.assertEqual(summary['rulesId'],direct.AUTH_RULES.hex())
        self.assertNotEqual(summary['rulesId'],direct.RULES.hex())
        self.assertEqual(summary['configuration'],hashlib.sha3_512(
            b'MISAKA/TB1/direct/genesis/v1'+direct.AUTH_RULES+config).hexdigest())
        fees = [self.keys(i)/name for i in range(4) for name in ("direct-payer.seed","ready-fee.seed")]
        self.assertEqual(len({p.read_bytes() for p in fees}),8)

    def carriage(self):
        return dict(version=1, originMs=10000, intervalMs=1000, slotLimit=48000,
                    order=[2,0,1,3], faults=1, quorum=3, skewMs=10,
                    signatureMs=35, propagationMs=50, verificationMs=20)

    def test_explicit_carriage_rebinds_only_new_genesis(self):
        rules = self.carriage()
        self.input.write_text(json.dumps(dict(plan(),carriage=rules)))
        pin = self.generate()
        raw = (self.root/direct.MANIFEST).read_bytes()
        summary = json.loads((self.root/direct.SUMMARY).read_bytes())
        self.assertEqual(raw[:8],b'MSKPDW11')
        self.assertTrue(direct.direct_wire(raw))
        self.assertFalse(direct.direct_wire(raw[:-64]))
        self.assertFalse(direct.direct_wire(b'MSKPDW10'+raw[8:]))
        self.assertEqual(raw[102246:],direct.carriage_wire(rules))
        self.assertNotEqual(raw[102246:],direct.carriage_wire(dict(rules,intervalMs=2000)))
        self.assertEqual(summary['tb1CarriageRulesId'],'1d13c704b34fc451267d193b5e484e4f43a4cd1ba8db8d9bf667b3bde1f39f0d2eca59ccdf3e5020f9e83b7070155f7b0a4c7f90fa96675babbd088ed23f15f9')
        self.assertEqual(hashlib.sha256(raw).hexdigest(),pin)

    def test_per_edge_wire_cannot_reuse_static_schedule(self):
        r = dict(self.carriage(),version=3,intervalMs=2000)
        self.input.write_text(json.dumps(dict(plan(),carriage=r)))
        self.generate()
        raw = (self.root/direct.MANIFEST).read_bytes()
        self.assertEqual(raw[:8],b'MSKPDW12')
        self.assertTrue(direct.direct_wire(raw))
        self.assertFalse(direct.direct_wire(b'MSKPDW11'+raw[8:]))
        self.assertFalse(direct.direct_wire(raw[:direct.WIRE_SIZE]+direct.carriage_wire(self.carriage())))
        self.assertEqual(direct.carriage_id(raw[direct.WIRE_SIZE:]),
            '97e511a05701454355a9d895bc2a1cb421d3f7665042b760fb3765e3ca90312b9128ed4253265859226e9c742af16e2013ee1b97496268ac2301bd9cfc08b312')

    def test_paid_transport_requires_both_new_genesis_and_exact_version(self):
        for version,step,expected in (
                (4,1000,"144fecd33a1a22db5a1d08ec36fbf90c9c6cbc7a50448197eb136ff000380f31c23bc27617b8e8dd3990590ab28eada7cc95175e0cf4fc085a91cb2d7bde976e"),
                (4,2000,"2cb58a8da27eca5f811475266067adfa0707e526eecb2f7c02058aebd551c19e0a8d82063eb9c0411d28a283d25efd8b650796b9ad2afae58b2088dc1dab7256"),
                (5,1000,"0f329c81414989444286f900435f259a928e288a825d1e084f11ea206aa776c59fb10b6c2f64742c9836059d330d96e31e9ea029dd1704c2969858255a476b39"),
                (5,2000,"386b4fa3f3fff28e938483befe6b5f0d6a7f9e6f02a45abcba57bcba4afe1fca5aab3701163043ad4ceeee79df4ce6610c1159bc35ee78d0509610798e3615bb"),
                (6,1000,"3bde6f8ed240ea82113a83b8f3ca7ad42fd92ee0e133598ee502383ee15b6013ff49c799319736002057f55bb605674791c1df02a70b4d039214492e3f756c3b"),
                (6,2000,"965536709e0c6b078cbb2042273d3e59a04cfad757b0d13733e21a2122b2dcd5b1476a54aca0c63c2dbcd9a79901b1850d37c1703dfbc57f0956ef67f4f2759c"),
        ):
            with self.subTest(version=version,step=step):
                self.root = self.input.parent/f"paid-{version}-{step}"
                self.root.mkdir(mode=0o700)
                rules = dict(self.carriage(),version=version,intervalMs=step)
                self.input.write_text(json.dumps(dict(plan(),carriage=rules)))
                pin = self.generate()
                raw = (self.root/direct.MANIFEST).read_bytes()
                self.assertEqual(hashlib.sha256(raw).hexdigest(),pin)
                self.assertEqual(raw[:8],b'MSKPDW13')
                self.assertTrue(direct.direct_wire(raw))
                self.assertEqual(direct.carriage_id(raw[direct.WIRE_SIZE:]),expected)
                for magic in (b'MSKPDW10',b'MSKPDW11',b'MSKPDW12',b'MSKPDV13'):
                    self.assertFalse(direct.direct_wire(magic+raw[8:]))
                for old in (1,2,3):
                    self.assertFalse(direct.direct_wire(raw[:direct.WIRE_SIZE]+direct.carriage_wire(dict(rules,version=old))))

    def test_w14_requires_explicit_split_and_reserved_control(self):
        terms = dict(plan(),fullDaa=9,openDaa=10,splitGenesis=True,carriage=dict(self.carriage(),version=6))
        for change in [dict(splitGenesis=False),dict(splitGenesis=1),dict(fullDaa=15,openDaa=16),
                       dict(carriage=self.carriage()),dict(openDaa=11)]:
            self.input.write_text(json.dumps(dict(terms,**change)))
            with self.assertRaises(ValueError):
                self.generate()
            self.assertFalse(list(self.root.iterdir()))
        self.input.write_text(json.dumps(terms))
        self.generate()
        raw = (self.root/direct.MANIFEST).read_bytes()
        self.assertEqual(raw[:8],b'MSKPDW14')
        self.assertTrue(direct.direct_wire(raw))
        self.assertFalse(direct.direct_wire(raw[:12]+struct.pack('<Q',15)+raw[20:]))
        self.assertFalse(direct.direct_wire(raw[:direct.WIRE_SIZE]+direct.carriage_wire(self.carriage())))

    def test_genesis_catalog_replaces_2k_with_one_verified_8k(self):
        rows = [m for m in direct.initial._sources().values() if m["convert"]]
        self.assertEqual(sorted(m["context"] for m in rows), [8192, 2097152])
        eight, = [m for m in rows if m["context"] == 8192]
        self.assertTrue(eight["model"].startswith("ebf44d0aa09ff7d1"))
        self.assertTrue(eight["digest"].startswith("f4af38d91cb4d012"))
        self.assertTrue(eight["tokenizer"].startswith("fa9a43521e324f84"))

    def test_legacy_conversion_requires_the_original_version_and_context(self):
        m=direct.initial
        for src in m._sources().values():
            if not src["convert"]:
                continue
            model,root,tokenizer = ("11"*64,"22"*64,src["tokenizer"])
            registration=dict(class_id=src["model"],artifact_root=src["artifact"],tir_file_checked=True,
                              tokenizer_file_checked=True,tokenizer_commitment=tokenizer,artifact_digest=src.get("digest","44"*64))
            receipt=dict(a16_registration=registration,tirSha256="ab"*32,network="testnet-12",row=f'Qwen/Qwen2.5-1.5B/graph-v7@{src["context"]}',
                         class_id=src["model"],artifact_root=src["artifact"],verdict="EQUAL",positions=1,first_mismatches=[],
                         node_rows=4,node_rows_equal=4,logit_rows=1,logit_rows_equal=1,
                         genesisOpening=dict(model=model,artifact=root,tokenizer=tokenizer,maxContext=src["context"]))
            # A conversion cannot supply its own reference digest.
            with self.assertRaisesRegex(ValueError, "original A16"):
                m._migration({k:v for k,v in src.items() if k != "digest"},receipt,model,root,tokenizer)
            if "digest" not in src:
                continue
            self.assertEqual(m._migration(src,receipt,model,root,tokenizer),registration["artifact_digest"])
            for edit in [dict(row="Qwen/Qwen2.5-1.5B/graph-v7@1"),dict(class_id=model),dict(artifact_root=root),
                         dict(node_rows_equal=3),dict(tirSha256="0"*64),dict(genesisOpening=dict(receipt["genesisOpening"],maxContext=1)),
                         dict(a16_registration=dict(registration,tokenizer_file_checked=False)),
                         dict(a16_registration=dict(registration,tir_file_checked=False))]:
                with self.assertRaises(ValueError):
                    m._migration(src,dict(receipt,**edit),model,root,tokenizer)

    def test_w15_one_ready_worker_does_not_require_the_other_four_grants(self):
        from w15_fixture import catalog
        rows = [dict(row, funding=[]) for row in catalog()]
        self.assertEqual(direct.initial.job_catalog(rows, fleet=False), {rows[0]["model"]: rows[0]["acceptedModel"]})
        self.assertEqual(len(direct.initial.job_catalog(rows, fleet=True)), 5)
        for changed in (rows[:1], rows[:-1], rows[:-1]+[rows[0]]):
            with self.assertRaises(ValueError):
                direct.initial.job_catalog(changed, fleet=False)

    def test_w15_requires_exact_initial_opening_no_ballot(self):
        terms = dict(plan(),fullDaa=9,openDaa=10,splitGenesis=True,carriage=dict(self.carriage(),version=6))
        for extras in ([{}], [None]*4, [None]*5, "auto"):
            self.input.write_text(json.dumps(dict(terms, genesisModels=extras)))
            with self.assertRaises(ValueError):
                self.generate()
            self.assertFalse(list(self.root.iterdir()))
        self.input.write_text(json.dumps(dict(terms,genesisModels=[])))
        self.generate()
        raw = (self.root/direct.MANIFEST).read_bytes()
        self.assertEqual(raw[:8], b"MSKPDW16")
        self.assertTrue(direct.direct_wire(b"MSKPDW15" + raw[8:]))
        self.assertFalse(direct.direct_wire(b"MSKPDW17" + raw[8:]))
        self.assertTrue(direct.direct_wire(raw))
        tail = raw[direct.CONTROL_END:]
        first = raw[85812:99814]
        a, = direct.initial.decode(tail, first, '01'*64)
        b, = direct.initial.decode(tail, first, '02'*64)
        self.assertNotEqual(a['acceptedModel'], b['acceptedModel'])
        self.assertEqual(a['registrationRef'], b['registrationRef'])
        for invalid in (raw[:-1],raw+b"x",b"MSKPDW14"+raw[8:],raw[:direct.CONTROL_END],
                        raw[:direct.CONTROL_END]+bytes([6])+tail[1:],
                        raw[:-1]+bytes([raw[-1]^1])):
            self.assertFalse(direct.direct_wire(invalid))

    def test_invalid_carriage_rejected_before_creating_keys(self):
        for change in (dict(version=True),dict(version=7),dict(faults=0),dict(quorum=2),dict(intervalMs=1500),
                       dict(slotLimit=2**64-1),dict(order=[2,2,0,1]),dict(skewMs=400),dict(unbounded=True)):
            self.input.write_text(json.dumps(dict(plan(),carriage=dict(self.carriage(),**change))))
            with self.assertRaises(ValueError):
                self.generate()
            self.assertFalse(any(self.root.iterdir()))
        self.input.write_text(json.dumps(dict(plan(),carriage=self.carriage(),registrationVersion=1)))
        with self.assertRaises(ValueError):
            self.generate()
        self.assertFalse(any(self.root.iterdir()))

    def test_unsupported_registration_profile_never_opens_custody(self):
        for version in (0,True,3,"2"):
            self.input.write_text(json.dumps(dict(plan(),registrationVersion=version)))
            with self.assertRaises(ValueError):
                self.generate()
            self.assertFalse(any(self.root.iterdir()))

    def test_no_reuse_or_legacy_conversion(self):
        self.generate()
        with self.assertRaises(ValueError):
            self.generate()
        with self.assertRaises(ValueError):
            base.prepare(self.root)
        self.assertFalse(any(self.root.rglob("*predecessor*")))

    def test_occupied_or_aliased_node_rejected_before_generating_keys(self):
        direct.fresh(self.root)
        occupied = self.keys(7)/"journal"
        occupied.write_bytes(b"retained")
        with self.assertRaises(ValueError):
            self.generate()
        self.assertEqual(occupied.read_bytes(), b"retained")
        self.keys(6).rmdir()
        self.keys(6).symlink_to(self.keys(5))
        with self.assertRaises(ValueError):
            self.generate()
        self.assertFalse(any(self.root.rglob("*.seed")))

    def test_invalid_terms_leave_no_partial_genesis_or_keys(self):
        for change in (dict(startUntilExclusive=16), dict(serviceUntilExclusive=95),
                       dict(evidenceUntilExclusive=direct.MAX), dict(successorUntilExclusive=58),
                       dict(successorEvidenceUntilExclusive=98), dict(faultBound=2),
                       dict(committee=[]), dict(suite="00"*64), dict(feeCaps=[1, 2, 3, 4]),
                       dict(cumulativeCap=1399), dict(maxCandidates=7), dict(commonManagement=1),
                       dict(exposureSompi=direct.COLLATERAL+1)):
            self.input.write_text(json.dumps(dict(plan(), **change)))
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.generate()
        for kind, change in (("EXEC", dict(releaseFromDaa=16)), ("PANEL", dict(freezePolicy="ab"*64)),
                             ("ROLE", dict(freezePolicy="00"*64)), ("ROLE", dict(deadlineExclusiveDaa=59)),
                             ("PANEL", dict(vssAndFreezeBlue=[30, 31, 32, 33, 37, 39]))):
            cfg = plan()
            cfg["rounds"][kind].update(change)
            self.input.write_text(json.dumps(cfg))
            with self.assertRaises(ValueError):
                self.generate()
        self.input.write_text('{"fullDaa":15,' + json.dumps(plan())[1:])
        with self.assertRaises(ValueError):
            self.generate()
        self.assertFalse(any(self.root.iterdir()))

    def test_duplicate_public_key_is_never_published(self):
        with patch.object(base, "_derive_public_key", return_value=b"x"*2592), self.assertRaises(ValueError):
            self.generate()
        self.assertFalse((self.root/direct.MANIFEST).exists())
        self.assertFalse((self.root/direct.SUMMARY).exists())


if __name__ == "__main__":
    unittest.main()
