from copy import deepcopy
from hashlib import sha256
import json
from unittest import TestCase

import test_testnet12_first_exec_archive_pin as pin
import test_testnet12_first_lead_history as history
import testnet12_first_exec_archive_sources as sources
from testnet12_first_lead_bootstrap import _source_bindings


class ArchiveSources(TestCase):
    def setUp(self):
        old = history.History()
        old.setUp()
        self.before = old.fleet(old.old)
        self.after = old.fleet(old.promoted())
        self.hosts, self.records, services = [], [], []
        self.continuity = dict(service=services, peers=[peer for peer, _ in self.after])
        witness = pin.capture([pin.Peer(i) for i in range(4)], [pin.Peer(i).node for i in range(4)], pin.h(2))
        self.through = witness["pin"]
        for i, (who, _) in enumerate(self.after):
            witness["observers"][i].update(peer=f"restarted-{i}", importEpoch=5)
            unit = sources.UNITS[i]
            boot, manifest = f"{i+1:064x}", f"{i+10:064x}"
            self.hosts.append(dict(unit=unit, boot=boot, exe="f"*64))
            state = dict(MainPID=str(i+50), ActiveState="active", NRestarts="0", InvocationID=f"{i+1:032x}")
            services.append(dict(service=dict(state, sha256="f"*64), who=deepcopy(who)))
            receipt = dict(bootSha256=boot, unit=unit, source=str(sources.DB), databaseOnly=True,
                           deploymentAuthorized=False, files=1, bytes=42, manifestSha256=manifest, stoppedSince="3")
            stopped = ("ActiveState=inactive\nMainPID=0\nResult=success\nExecMainExitTimestampMonotonic=2\n"
                       "InactiveEnterTimestampMonotonic=3\n")
            archive = dict(receipt=receipt, manifest=manifest, exe="f"*64, stopped=stopped,
                           before="".join(f"{k}={v}\n" for k, v in state.items()))
            self.records.append((archive, json.dumps(self.through).encode(), witness))

    def check(self):
        services = sources.census_services(self.continuity, self.before, self.after, self.hosts)
        return sources.source_table(services, self.records[::-1], self.through)

    def test_restart_uses_original_peer_and_exact_pin_bytes(self):
        rows = _source_bindings(self.check(), self.after)
        for i, (archive, raw, _) in enumerate(self.records):
            self.assertEqual(rows[str(i)], dict(peer=str(i), importEpoch=0,
                             backupManifestSha256=archive["manifest"], pinSha256=sha256(raw).hexdigest()))

    def test_different_invocation_or_boot(self):
        a, b = [r[0] for r in self.records[:2]]
        a["before"], b["before"] = b["before"], a["before"]
        with self.assertRaises(ValueError):
            self.check()
        a["before"], b["before"] = b["before"], a["before"]
        a["receipt"]["bootSha256"] = "a"*64
        with self.assertRaises(ValueError):
            self.check()

    def test_changed_import_and_duplicate_invocation(self):
        service = self.continuity["service"][0]
        service["who"]["importEpoch"] = False
        with self.assertRaises(ValueError):
            self.check()
        service["who"]["importEpoch"] = 0
        service["service"]["InvocationID"] = self.continuity["service"][1]["service"]["InvocationID"]
        with self.assertRaises(ValueError):
            self.check()

    def test_duplicate_or_incomplete_records(self):
        self.records.pop()
        with self.assertRaises(ValueError):
            self.check()
        self.records.append(self.records[0])
        with self.assertRaises(ValueError):
            self.check()

    def test_wrong_child_or_failed_stop(self):
        archive, _, witness = self.records[0]
        archive["stopped"] += "Result=success\n"
        with self.assertRaises(ValueError):
            self.check()
        archive["stopped"] = self.records[1][0]["stopped"]
        witness["child"]["parent"] = pin.h(7)
        with self.assertRaises(ValueError):
            self.check()
