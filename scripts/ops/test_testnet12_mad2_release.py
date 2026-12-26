from copy import deepcopy
import json
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_mad2_handoff as fixture
import testnet12_mad2_release as r


class ParticipantRelease(TestCase):
    def setUp(self):
        f = self.f = fixture.Handoff()
        self.addCleanup(f.doCleanups)
        f.setUp()
        self.doc = dict(network="testnet-12", schema="misaka/release/v1", genesis=r.gate.IDENTITY["genesis"],
                        consensus_params_fingerprint=r.gate.IDENTITY["params"], consensus_schedule_id=r.gate.IDENTITY["schedule"],
                        external_profile=dict(profile_sha256=r.gate.PROFILE_SHA256, declarations_sha256={"model": "abc"}))
        self.release = dict(zip(("kaspad", "misaka", "misaka-dnsseeder"), ["a"*64, "b"*64, "c"*64]))
        ids = {k: f.native[k] for k in r.gate.IDENTITY}
        cp = dict(ids, block="aa"*64, daa=31005, parentDaa=31004, blue=31104)
        cp.update(parent="ff"*64, palwCommitment="ee"*64, parentStateRoot="ee"*64)
        nodes = [dict(sink=cp["block"], selectedDaa=31005, importEpoch=i, peer=str(i)) for i in range(4)]
        snap = dict(nodes=nodes, checkpoint=cp)
        services = {u: dict(ids, unit=u, service=dict(peer=str(i), importEpoch=i), activationDaa=31004,
                            sourceCommit=r.SOURCE, binarySha256="a"*64, cliSha256="b"*64, seederSha256="c"*64,
                            nativeSha256=f.receipt, profileSha256=f.digest) for i, u in enumerate(r.PINS)}
        self.live = dict(before=dict(snap, observedAt="t1"), after=dict(deepcopy(snap), observedAt="t2"), matchingPeers=4, matchedServices=4,
                         crossing=dict(block="ff"*64, parent="1"*128, palwCommitment="3"*128, daa=31004, blue=31103),
                         history=dict(phase="boundary_only", stageId=r.sha3_512(r.DOMAIN+r.encoded(f.stage)).hexdigest()),
                         serviceObservations=services)

        self.live["parent"] = deepcopy(self.live["crossing"])

    def render(self):
        f = self.f
        old = json.dumps(self.doc).encode()
        return json.loads(r.descriptor(old, r.sha256(old).hexdigest(), f.prior.read_bytes(), f.path.read_bytes(),
                                      (json.dumps(f.native)+"\n").encode(), dict(profile=f.digest, native=f.receipt),
                                      self.release, self.live))

    def test_only_descriptor_identity_changes(self):
        out = self.render()
        self.assertEqual(out["external_profile"], dict(self.doc["external_profile"], profile_sha256=self.f.digest))
        self.assertEqual(out["source_commit"], r.SOURCE)
        self.assertEqual(out["consensus_params_fingerprint"], self.f.native["params"])
        self.assertEqual(out["consensus_schedule_id"], self.f.native["schedule"])

    def test_refuse_stale_or_mixed_observations(self):
        row = next(iter(self.live["serviceObservations"].values()))
        for target, change in [(self.live["parent"], dict(block="88"*64)),
                               (self.live["crossing"], dict(block="1"*128)),
                               (self.live["crossing"], dict(blue=31102)),
                               (row, dict(cliSha256="0"*64)), (row["service"], dict(importEpoch=9)),
                               (self.live["history"], dict(phase="awaiting_child_of_crossing")),
                               (self.live["history"], dict(stageId="e"*128)), (self.live, dict(matchedServices=3)),
                               (self.live["after"]["checkpoint"], dict(daa=31006))]:
            with self.subTest(change=change), patch.dict(target, change):
                self.assertRaises(ValueError, self.render)
