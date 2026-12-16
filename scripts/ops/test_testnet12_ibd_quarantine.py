from copy import deepcopy
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

import testnet12_ibd_quarantine as q


class Quarantine(unittest.TestCase):
    def setUp(self):
        self.pin = dict(genesis="g", params="p", schedule="s")
        self.status = dict(genesisHash="g", consensusParamsId="p", consensusScheduleId="s", importSessionEpoch=1,
                           importSessionAvailable=True, pruningImportStable=True, importSessionPhase="idle", importSessionPoint="")
        self.client = Mock()
        self.client.call.side_effect = [self.status,
            dict(p2pId="id", serverVersion="v", isUtxoIndexed=True, isSynced=False),
            dict(networkId="testnet-12", hasUtxoIndex=True, serverVersion="v", isSynced=False),
            dict(isSynced=False), self.status]
        with patch.object(q.time, "monotonic_ns", side_effect=[10, 20]):
            self.row = q.sample(self.client)
        self.prefix = b"[WARN ] " + q.QUARANTINE + b" until that resolves.\n"
        self.tail = q.BANNER + b"\n"
        self.stop = dict(pid=11, dbBefore=[1, 2], dbAfter=[1, 2], returncode=0, requested=True, exitSignal=None,
                         forced=False, timedOut=False, groupRemaining=False, killWaitTimedOut=False,
                         preStopLogBytes=len(self.prefix), requestMonotonicNs=30, waitStartedMonotonicNs=31,
                         waitCompletedMonotonicNs=32)
        self.observation = dict(samples=[self.row], beforeSampleLogBytes=len(self.prefix), pid=11, ticks=7,
                                db=[1, 2], binarySha256="d"*64)

    def test_negative_status_on_all_three_methods(self):
        self.assertEqual([c.args[0] for c in self.client.call.call_args_list],
                         ["getPalwNodeStatus", "getInfo", "getServerInfo", "getSyncStatus", "getPalwNodeStatus"])
        self.assertEqual(q.check_samples([self.row], self.pin, 1, 30), 1)
        for name in q.METHODS:
            for value in (True, None, 0, "false"):
                bad = deepcopy(self.row)
                bad["replies"][name]["isSynced"] = value
                with self.subTest(name=name, value=value), self.assertRaises(ValueError):
                    q.check_samples([bad], self.pin, 1, 30)

    def test_inconsistent_sampling_or_profile(self):
        for changes in ({"getInfo": {"p2pId": "other"}}, {"getServerInfo": {"networkId": "testnet-11"}},
                        {"getServerInfo": {"serverVersion": "b"}}, {"getInfo": {"isUtxoIndexed": 1}}):
            bad = deepcopy(self.row)
            for name, change in changes.items():
                bad["replies"][name].update(change)
            with self.assertRaises(ValueError):
                q.check_samples([self.row, dict(bad, startNs=21, endNs=22)], self.pin, 1, 30)
        for rows in ([], [self.row, self.row], [dict(self.row, startNs=0)], [dict(self.row, endNs=30)],
                     [dict(self.row, before=dict(self.status, consensusParamsId="x"))],
                     [dict(self.row, after=dict(self.status, importSessionEpoch=2))],
                     [dict(self.row, after=dict(self.status, importSessionPoint="active"))]):
            with self.assertRaises(ValueError):
                q.check_samples(rows, self.pin, 1, 30)

    def test_missing_expected_generation_cannot_hide_epoch_change(self):
        different = dict(self.row, after=dict(self.status, importSessionEpoch=2))
        for expected in (None, True, 0):
            with self.subTest(expected=expected), self.assertRaises(ValueError):
                q.check_samples([different], self.pin, expected, 30)
        with self.assertRaises(ValueError):
            q.check_samples([self.row], self.pin, None, 30)

    def test_rpc_alone_or_corrupt_restore_is_not_enough(self):
        for failure in (*q.INVALID, q.RESTORE + b"ready", q.QUARANTINE):
            for i in range(3):
                lines = [self.prefix, self.tail]
                lines.insert(i, failure + b" test\n")
                boundary = sum(map(len, lines[:2])) if i < 2 else len(self.prefix)
                with self.subTest(token=failure, index=i), self.assertRaises(ValueError):
                    q.check_log(lines, boundary, boundary)
        length = len(self.prefix)
        for lines, limit in (([self.tail], 1), ([self.prefix], length), ([self.prefix, self.tail], length-1),
                             ([self.prefix, self.tail, self.tail], length)):
            with self.assertRaises(ValueError):
                q.check_log(lines, length, limit)

    def test_both_boots_match_original_db_and_stop_records(self):
        with tempfile.TemporaryDirectory() as temp:
            log = Path(temp) / "replay.log"
            log.write_bytes(self.prefix + self.tail)
            def read(stop, obs):
                log.with_name("replay-exit.json").write_text(json.dumps(stop))
                return q.boot(log, obs, self.pin, 1, [1, 2])
            first = read(self.stop, self.observation)
            for change in (dict(pid=12), dict(dbBefore=[1, 9]), dict(dbAfter=[1, True]), dict(forced=True),
                           dict(requestMonotonicNs=20), dict(waitCompletedMonotonicNs=30), dict(returncode=False)):
                with self.assertRaises(ValueError):
                    read(self.stop | change, self.observation)
            second = read(dict(self.stop, pid=12, requestMonotonicNs=50, waitStartedMonotonicNs=51, waitCompletedMonotonicNs=52),
                          dict(self.observation, pid=12, ticks=8, samples=[dict(self.row, startNs=40, endNs=41)]))
            result = q.verify_pair(first, second, "d"*64)
            self.assertTrue(result["quarantineObserved"])
            self.assertFalse(result["publicJoinVerified"] or result["participationRestored"] or result["syncCompletionVerified"])
            for change in (dict(db=[2, 2]), dict(epoch=2), dict(startTicks=7), dict(firstSampleNs=32), dict(binarySha256="c"*64)):
                with self.assertRaises(ValueError):
                    q.verify_pair(first, second | change, "d"*64)
