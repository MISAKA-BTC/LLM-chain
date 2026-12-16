"""T12-OPS-010, 2026-12-16 02:41 UTC. Observations only.

The handoff labels the pending cohort awaitsCapacityAudit and the DAA 30535
control Qwen b78be3e3…. The summaries omit individual audit responses and
gc.json has no control Claim ID. Neither copy counts nor unlinks establish
audit receipt, cause of absence, or permission to discard material.
"""
from collections import Counter
from hashlib import sha256
import json
import os
from pathlib import Path
import unittest


# Claim -> (reservation deadline, material retention deadline, observed hosts)
PENDING = {
    "adb59a6c029c4d5badbabc4b409eec6957b651171daa218bcb67019ba23661c218fb72ed89df03d3edb14f522fdbc8d122830847e5f7ccdc5b6164f627ec9618":
        (33522, 117509638, "bd"),
    "36dba1c0f39e5ed8a8e988d799f9888ff4f1fdb991621d7af02c978b943bdfbb544f5b1bf60a91900a8623bf1bee4d0330dd2a1473fe9d1be8f2695d5622b45e":
        (33051, 117509167, "bc"),
    "24a9f2da46bb75680c1ee1d0baaa4bb4547816a5fbe0002a43e12e9f453d78bed9cbdf9717ab2389e9476a36ecf8127c9b07fd6a2bb6281aeaee708cc2ec3635":
        (32451, 117508567, "b"),
    "293fbaf41a174e684921694bcaffd09f08d39c18159026ee5f7408f59f6dd876185a387d08cd53862d96b29d9ff31fec312dcdd4e3f216c1cd4f5f326c795d8c":
        (32387, 117508503, "b"),
    "4d6d609f63ce20a1bba0502cb2b21f1d98d1077462400915aa184eb12630c23d73112f085e8a46b857e1a193484ddc9227520aebd8b285c64622730dbb19bf8a":
        (32386, 117508502, "b"),
    "caff796e46a4f37d4ea22737e2ecd7560e65741ff909ee9792568e4ae51e68babdb0af53feb5165b91e0d296b04db4f3dafe170363eed955d4eff7d337a30f2b":
        (32386, 117508502, "bd"),
    "91ab89b75d253ac2c9927a59a72e972fec0f9a41069e15be6bf6a169cd1f8e09afc5e35305493b9856765d68b0db17f4e35ddb7b099f02ea0c946a809b501acf":
        (32385, 117508501, "bd"),
    "3c4e21a0d879a432768405349d93b3eae05fbe6bee24a5e2efe45b61dafcdd07bdd82faf7c69443794747e035daab126cc641c4c175f8273a429368acebcdbaf":
        (32383, 117508499, "bd"),
    "54c20c02ec4b41c2f02bffae2c7d67953549686fc64f26dcb21d2fbf9c4e07cd8f85f1c2fed12fb49a1751b76266ec79da931576037fac4838aa38fafc2fa8f6":
        (32382, 117508498, "b"),
    "f00d464aaa10547c7ea76eb8bb9b59b840e8d6bd4280720f14c0124eea1d06221415ec76c34a6a1b5a318593bb08cdf5604a6421b9ac9aedd5491b199cabe30c":
        (32382, 117508498, "b"),
    "6d0668047668bc000a5f9c54c7b68a18bad4559f000dee39742ff7f30546f3e7634f7ac10ae6645be95f96d1ce689ef9210aade260eaa0955dce85d181c8eaff":
        (32380, 117508496, "b"),
    "62187f8674009f1f0921f5c9439b08c3201489f2d7c49bc47cf82d313e9c4106532db0c537024cf0d1dbab9463223d3e871cbff649625a2e1a4fdf31c10e99e8":
        (31617, 117507733, "bd"),
    "e4700a295d5eaf097fee99dca0a4534bf5624b4c6871fcba2b965827f1b3199752ed938f78442a97fc77925ca3f32d2befcc3556063f4a689c9cee715beec64e":
        (31616, 117507732, "bd"),
    "902f01202240b67ac8a76a4d60c862566943c3e87bce37f8b2846f5e5f9fdb9a00442905335399d0f7296f3e3d624a10672b4111620e06dcbe28ee0a968c6528":
        (31614, 117507730, "bd"),
    "c85afecf9d9b6f2765820a3484aca89a24738fa887d7ae22a9e06f436812472788485c9c70376ca66c3bf36054d01cf505af4ce7733ad214347abcb2138bedcf":
        (31613, 117507729, "bd"),
}


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires retain64")
class Retain64(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_EPOCH_ROOT"])
        manifest = (root / "retain64/sha256").read_bytes()
        if sha256(manifest).hexdigest() != "ce77480e19ea2a4e9110b79898f159e10ca93a9b39886f99f2d7c0bdd2ea21ed":
            raise ValueError("changed retain64 manifest")
        cls.files = {}
        for line in manifest.decode().splitlines():
            pin, name = line.split()
            raw = (root / name).read_bytes()
            if sha256(raw).hexdigest() != pin:
                raise ValueError(name)
            cls.files[Path(name).stem] = json.loads(raw)

    def test_binding_and_receipt_lags_for_the_same_pending_claims(self):
        raw = (Path(os.environ["T12_EPOCH_ROOT"]) / "copies68/result.json").read_bytes()
        self.assertEqual(sha256(raw).hexdigest(), "4ed7015420326a3988e1defb26332f15509b3984b8ad025e5088c3080e468945")
        copies = json.loads(raw)
        previous = {r["cid"]: r for r in self.files["verified"]["pending"]}
        self.assertCountEqual([row["cid"] for row in copies["rows"]], previous.keys())
        for row in copies["rows"]:
            old = previous[row["cid"]]
            for field in ("reserve", "hosts", "escrow", "allocated"):
                self.assertEqual(row[field], old[field])
            self.assertEqual(row["bound"] - row["accepted"], row["bindLag"])
            self.assertEqual(row["credit"] - row["bound"], row["receiptLag"])
            self.assertEqual(row["reserve"] - row["accepted"], 10000)
            self.assertLess(row["credit"], row["reserve"])
        slow = max(copies["rows"], key=lambda r: r["bindLag"])
        self.assertEqual((slow["cid"][:8], slow["bindLag"], slow["receiptLag"], slow["reserve"]),
                         ("24a9f2da", 599, 1, 32451))
        late = max(copies["rows"], key=lambda r: r["receiptLag"])
        self.assertEqual((late["cid"][:8], late["bindLag"], late["receiptLag"]), ("54c20c02", 67, 2))
        single = [r for r in copies["rows"] if r["hosts"] == ["b"]]
        self.assertEqual(len(single), 6)
        first = min(single, key=lambda r: r["reserve"])
        self.assertEqual((first["cid"][:8], first["reserve"]), ("6d066804", 32380))

    def test_pending_ids_deadlines_and_observed_copies(self):
        report = self.files["verified"]
        rows = report["pending"]
        self.assertEqual(len(rows), 15)
        self.assertEqual({r["cid"] for r in rows}, set(PENDING))
        self.assertTrue(set(PENDING).isdisjoint(report["final"]))
        copies = Counter()
        for row in rows:
            cid = row["cid"]
            with self.subTest(claim=cid):
                self.assertRegex(cid, r"^[a-f0-9]{128}$")
                reserve, retention, hosts = PENDING[cid]
                self.assertEqual((row["reserve"], row["retention"]), (reserve, retention))
                self.assertLess(30714, reserve)
                self.assertLess(reserve, retention)
                self.assertEqual(row["hosts"], list(hosts))
                copies[tuple(row["hosts"])] += 1
                self.assertEqual(row["allocated"], 1601536 * len(hosts))
        self.assertEqual(copies, {("b",): 6, ("b", "d"): 8, ("b", "c"): 1})
        deadlines = [r["reserve"] for r in rows]
        self.assertEqual((min(deadlines), max(deadlines)), (report["minReserve"], report["maxReserve"]))
        for key in ("allocated", "logical", "escrow"):
            self.assertEqual(sum(r[key] for r in rows), report[key])

    def test_unaccepted_control_at_common_cut_and_missing_files(self):
        nodes = self.files["gc"]
        self.assertEqual({k: v["unit"] for k, v in nodes.items()},
                         {"a": "kaspad-t12", "b": "misaka-t12-seat5",
                          "c": "misaka-t12-node0", "d": "misaka-t12-seat7"})
        cut = nodes["a"]["first"]
        self.assertEqual(cut[1], 30714)
        self.assertIn(cut[0], cut[2])
        for row in nodes.values():
            self.assertEqual(row["first"], cut)
            self.assertEqual(row["last"], cut)
            self.assertEqual((row["daa"], row["now"]), (30535, 30715))
            self.assertIs(row["available"], True)
            self.assertIs(row["found"], False)
            self.assertIs(row["chain"], False)
            self.assertIs(row["childChain"], True)
            self.assertIs(row["red"], True)
        self.assertEqual(nodes["c"]["owned"], {"material": False, "answer": False, "attempt-pressure": False})

    def test_gc_totals_without_individual_attribution(self):
        report = self.files["verified"]
        events = self.files["gc"]["c"]["events"]
        self.assertEqual(len(events), 16)
        self.assertEqual(len({event[3] for event in events}), 16)
        groups = allocated = delta = 0
        for _, fields, matched, digest in events:
            self.assertIs(matched, False)
            self.assertRegex(digest, r"^[a-f0-9]{64}$")
            self.assertEqual(int(fields["free_prompt_removed"]), 0)
            self.assertTrue(30535 < int(fields["virtual_daa"]) <= 30714)
            groups += int(fields["removed_groups"])
            allocated += int(fields["unlinked_allocated_bytes"])
            delta += int(fields["volume_free_after"]) - int(fields["volume_free_before"])
        self.assertEqual(groups, 16)
        self.assertEqual((groups, allocated, delta),
                         (report["gcGroups"], report["gcAllocated"], report["gcFreeDelta"]))

    def test_public_source_excerpt_has_planning_and_recheck(self):
        snapshot = self.files["source"]
        self.assertEqual(snapshot["commit"], "2b67d21d62e08d232139eed1afa4c9e1469e9e29")
        source = snapshot["source"]
        retention = source["kaspad/src/palw_retention.rs"]["lines"]
        self.assertIn("palw_material_gc_pinned_v1(row.claim)", retention["911"])
        self.assertIn("palw_material_gc_recheck_v1(row.claim)", retention["933"])
        reorg = source["consensus/src/consensus/material_reorg.rs"]["lines"]
        self.assertIn("pruning_import_status()", reorg["107"])
        self.assertIn("palw_material_retention_owed_v1(claim)", reorg["129"])
        self.assertIn("cut != self.material_reorg_cut()", reorg["209"])
        self.assertIn("material_owed_from_snapshot_v1", reorg["222"])
