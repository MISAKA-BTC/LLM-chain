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

    def test_known_node_only_report_uses_external_identity_and_retains_null(self):
        sha, rev = n.NODE_ONLY
        rows = [dict(v, commit=None) for v in self.rows.values()]
        responses = [SimpleNamespace(stdout=b'--palw-inspect-network')]
        responses += [SimpleNamespace(stdout=json.dumps(v).encode()) for v in rows]
        responses.append(SimpleNamespace(stdout=f'kaspad 1.1.0 {rev}'.encode()))
        with patch.object(n, 'run', side_effect=responses), patch.object(n, 'digest', side_effect=[sha,n.PROFILE,sha,n.PROFILE,sha]):
            result = n.inspect(n.RC3, sha, rev)
        self.assertTrue(all(v['commit'] is None for v in result['profiles'].values()))
        self.assertEqual(result['nodeVersion'], f'kaspad 1.1.0 {rev}')

    def test_refuses_unattested_or_contradictory_reports(self):
        sha, rev = n.NODE_ONLY
        rows = [dict(commit=None)]
        for a,b,c in [('1'*64,rev,rows),(sha,'f'*40,rows),(sha,rev,rows+[dict(commit=rev)])]:
            with patch.object(n,'run',side_effect=AssertionError), self.assertRaises(ValueError):
                n.node_only_revision(n.RC3,a,b,c)
        for version, digest in [(rev,'1'*64),('f'*40,sha)]:
            out = SimpleNamespace(stdout=f'kaspad 1.1.0 {version}'.encode())
            with patch.object(n,'run',return_value=out),patch.object(n,'digest',return_value=digest),self.assertRaises(ValueError):
                n.node_only_revision(n.RC3,sha,rev,rows)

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

    def test_g1_checks_native_identity_and_one_additional_fence(self):
        from hashlib import sha256
        from test_testnet12_tb1_g1_fence import capture
        from pathlib import Path
        raw = n.fence.canonical(capture())
        rule = n.fence.review(capture(),profile=n.RC3.read_bytes())
        prior = self.rows['misaka-testnet-12']
        prior['tb1Capacity'] = n.fence.g1.tb.ADOPTED_STAGE_POLICY_ID
        row = dict(prior, params='1'*64, schedule='2'*64, tb1Generation=rule['successorRule'],
                   fences=prior['fences']+[rule['activationDaa']])
        release = dict(genesis=n.PRIOR['genesis'], network='testnet-12',
                       consensus_params_fingerprint=row['params'], consensus_schedule_id=row['schedule'],
                       external_profile={'profile_sha256':rule['canonicalMergedSha256']})
        def rehearse(candidate, desc=None):
            def run(command, **kwargs):
                self.assertEqual(command[:4],[n.RC3,'--palw-inspect-network','--testnet','--netsuffix=12'])
                path = Path(command[4].split('=',1)[1])
                self.assertEqual(n.digest(path),rule['canonicalMergedSha256'])
                return SimpleNamespace(stdout=json.dumps(candidate).encode())
            with patch.object(n,'run',side_effect=run), patch.object(n,'inspect',return_value={'profiles':self.rows}):
                options = {}
                if desc is not None:
                    data = n.fence.canonical(desc)
                    options = dict(release=data, release_sha256=sha256(data).hexdigest())
                return n.rehearse(n.RC3,n.PROFILE,self.revision,raw,sha256(raw).hexdigest(),**options)['tb1Rehearsal']
        report = rehearse(row)
        self.assertFalse(report['releaseIdentityMatched'] or report['deploymentAuthorized']
                         or report['activationConfirmed'] or report['liveAnchorVerified'])
        self.assertTrue(rehearse(row,release)['releaseIdentityMatched'])
        for key, bad in [('params',n.PRIOR['params']), ('tb1Capacity',None), ('privateClock',True),
                         ('schedule',n.PRIOR['schedule']),('tb1Generation','0'*128),('fences',prior['fences']),
                         ('commit','b'*40),('privateIntegration',True),('genesis','a'*128)]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                rehearse(dict(row,**{key:bad}))
        with self.assertRaisesRegex(ValueError,'release differs'):
            rehearse(row,dict(release,consensus_schedule_id='3'*64))

    def test_g1_rejects_moving_capture_before_invocation(self):
        with patch.object(n,'run') as run, self.assertRaisesRegex(ValueError,'different service capture'):
            n.rehearse(n.RC3,n.PROFILE,self.revision,b'{}','0'*64)
        run.assert_not_called()
