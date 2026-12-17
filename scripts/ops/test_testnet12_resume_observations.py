from copy import deepcopy
from pathlib import Path
import tempfile
import unittest

from testnet12_resume_observations import PEERS, check, inspect


def h(i):
    return f"{i:0128x}"


def sample():
    # Synthetic records retain the equality pattern without embedding the audit.
    scores = [30545 + 2*i for i in range(20)] + [30592] + [30599 + 2*i for i in range(7)] + [30615]
    signed = dict(rows=[])
    reasons = dict(sha="a"*64, data={})
    fleet, red = {}, {}
    states = []
    stamp = dict(networkId="testnet-12", serverVersion="1.1.0", isSynced=True)
    for name, unit in PEERS.items():
        fleet[name] = dict(node=unit, first=stamp.copy(), last=stamp.copy(), rows=[])
        red[name] = dict(unit=unit, rows=[])
    for i, daa in enumerate(scores):
        block, claim = h(100+i), h(200+i)
        signed["rows"].append([block, claim, daa, h(10), h(11)+":0", h(300+i), str(i+1), "REAL"])
        destination_daa = 30595 if i == 20 else (scores[i+1] if i < 28 else 30618)
        states += [h(daa), h(destination_daa)]
        for label, split in zip(PEERS, [7, 13, 6, 6]):
            now = 30619 if i < split else 30620
            fleet[label]["rows"].append([block, claim, daa, f"{400+i:064x}", False, "REAL", True, False, now, h(500+i)])
            red[label]["rows"].append([block, h(600+i), f"{700+i:064x}", True, True, True, False, destination_daa])
        events = reasons["data"][block] = {}
        if i != 15:
            events["Accepted block"] = [1, "t", "t", 0]
        if i != 28:
            events["merged blue"] = [1, "t", "t", 1]
    roots = {key: h(800+i) for i, key in enumerate(["alg", "target", "registry", "aux", "claims"])}
    return signed, fleet, red, dict(count=29, states=states, cost=[1.0]*58, roots=roots), reasons


class ResumeObservations(unittest.TestCase):
    def test_cross_peer_join_by_hash_does_not_upgrade_the_evidence(self):
        records = sample()
        records[1]["c"]["rows"].reverse()
        records[2]["d"]["rows"].reverse()
        result = check(*records)
        self.assertEqual((result["realSubmissions"], result["observedOnAllPeers"], result["selectedRed"]), (29, 29, 29))
        self.assertEqual(result["claimLookupsNotFoundByDaa"], {30619: 32, 30620: 84})
        self.assertEqual(result["states"]["adjacentMatches"], 27)
        self.assertEqual(result["states"]["gapsDaa"], [[30595, 30599]])
        self.assertFalse(result["states"]["blockKeyed"])
        self.assertFalse(result["states"]["claimAbsenceIndependentlyVerified"])
        self.assertEqual(result["logs"]["both"], 27)
        self.assertFalse(result["logs"]["frozenForAllVerified"])
        for flag in ["signaturesIndependentlyVerified", "ticketsIndependentlyVerified", "qualification"]:
            self.assertFalse(result[flag])
        for fact in ["evaluationParent", "authorizationAtStartAndSubmission", "redCause"]:
            self.assertEqual(result[fact], "unknown")

    def test_changed_or_missing_rows_fail(self):
        original = sample()
        for path, replacement in [
            ((0, "rows", 0), original[0]["rows"][1]),  # duplicate submission
            ((0, "rows", 0, 1), original[0]["rows"][1][1]),  # duplicate Claim
            ((0, "rows", 0, 6), str(2**128)),
            ((0, "rows", 0, 7), "FALLBACK"),
            ((1, "d"), None),  # missing peer
            ((1, "d"), original[1]["c"]),  # duplicate peer
            ((1, "c", "rows", 0, 6), False),  # unavailable lookup
            ((1, "a", "rows", 0, 7), True),  # Claim found
            ((1, "d", "rows", 2, 3), "f"*64),
            ((2, "a", "rows", 0), None),  # missing merge
            ((2, "b", "rows", 0, 1), h(900)),
            ((2, "c", "rows", 0, 5), False),
            ((2, "c", "rows", 0, 6), True),
            ((2, "c", "rows", 0, 6), 0),  # integers do not substitute for booleans
            ((3, "states", 1), None),
            ((3, "states", 2), h(900)),
            ((3, "roots", "claims"), None),
            ((4, "data", h(100)), None),
            ((4, "data", h(100), "merged blue", 0), 2),
        ]:
            with self.subTest(path=path):
                records = deepcopy(original)
                target = records
                for key in path[:-1]:
                    target = target[key]
                if replacement is None:
                    target.pop(path[-1])
                else:
                    target[path[-1]] = replacement
                with self.assertRaises(ValueError):
                    check(*records)

    def test_changed_file_is_rejected_before_decoding(self):
        with tempfile.TemporaryDirectory() as root:
            (Path(root) / "signed.json").write_bytes(b"{}")
            with self.assertRaisesRegex(ValueError, "changed audit fixture"):
                inspect(Path(root))
