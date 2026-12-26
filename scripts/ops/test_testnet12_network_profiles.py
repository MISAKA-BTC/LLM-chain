import unittest
from unittest.mock import patch
from types import SimpleNamespace
import json
import testnet12_network_profiles as n


class NetworkProfiles(unittest.TestCase):
    revision = 'f' * 40

    def setUp(self):
        self.rows = {name: dict(network=name, format='palw-network-v1', diagnosticOnly=True,
                                privateIntegration=False, privateClock=False, commit=self.revision,
                                genesis=str(i)*128, params=str(i)*64, schedule=str(i)*64,
                                fences=[], tb1Generation=None)
                     for i, name in enumerate(n.SELECTORS, 1)}
        self.rows['misaka-testnet-12'].update(n.PRIOR, fences=list(n.RC3_FENCES))

    def test_inspects_one_pinned_executable(self):
        responses = [SimpleNamespace(stdout=b'--palw-inspect-network')]
        responses += [SimpleNamespace(stdout=json.dumps(r).encode()) for r in self.rows.values()]
        with patch.object(n, 'run', side_effect=responses) as call:
            result = n.inspect(n.RC3, n.PROFILE, self.revision)
            self.assertFalse(result['launchAuthorized'] or result['signingAuthorized'])
            self.assertEqual([c.args[0] for c in call.call_args_list[1:]],
                             [[n.RC3, '--palw-inspect-network', *args] for args in n.SELECTORS.values()])

    def test_rejects_nonmatching_profile(self):
        for key, value in [('genesis', '1'*128), ('commit', 'a'*40), ('privateIntegration', True),
                           ('privateClock', True), ('network', 'misaka-devnet'), ('diagnosticOnly', 1),
                           ('params', 'a'*64), ('schedule', 'a'*64), ('fences', [True]), ('tb1Generation', 'a'*128)]:
            with self.subTest(key=key):
                row = self.rows['misaka-testnet-12']
                with patch.dict(row, {key: value}), self.assertRaises(ValueError):
                    n.check(self.rows, self.revision)

    def test_refuses_unpinned_before_process_start(self):
        with patch.object(n, 'run') as call, self.assertRaises(ValueError):
            n.inspect(n.RC3, '0'*64, self.revision)
        call.assert_not_called()
