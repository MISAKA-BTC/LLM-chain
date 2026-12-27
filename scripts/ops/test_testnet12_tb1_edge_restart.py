from hashlib import sha256
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock, patch
import testnet12_tb1_edge_restart as restart
from testnet12_tb1_trial_progress import issue_once

from test_testnet12_tb1_edge_standby import Standby, fixture
from testnet12_mad2_payments import canonical, retained
from testnet12_tb1_edge_restart import inventory,verify_coins
from testnet12_tb1_edge_source import settings


class Restart(TestCase):
    def test_join_rechecks_paid_policy_on_all_eight(self):
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        policy = dict(genesis='ab'*64, baseDaa=1, longDaa=600, withoutAnchorDaa=600)
        issue_once(root/'opening.json',dict(coinbaseSpendPolicy=policy))
        ref = dict(sink='tip',daa=150,virtual=151)
        view = dict(selectedTip='tip',initialRecovery=dict(state='authorized'),currentGeneration=dict(keysRegistered=4))
        peers = [Mock(identity=str(i),policy=policy) for i in range(8)]
        def rpc(peer, method, params):
            if method == 'getConnectedPeerInfo':
                return dict(peerInfo=[dict(id='0')])
            if method == 'getBlockDagInfo':
                return dict(sink='tip', virtualDaaScore=151)
            if method == 'getUtxosByAddresses':
                return dict(entries=[])
            self.assertEqual((method,params),('getPalwFenceSchedule',dict(view='fence-schedule',key='')))
            doc = dict(kind='palwFenceSchedule',network='devnet-1',version=1,nowDaa=151,coinbaseSpendPolicy=peer.policy)
            return dict(available=True,found=True,nowDaa=151,viewJson=json.dumps(doc))
        for peer in peers:
            peer.call.side_effect = lambda method,params,p=peer: rpc(p,method,params)
        self.enterContext(patch.object(restart.local,'peer',lambda cfg,i: peers[i]))
        self.enterContext(patch.object(restart.local,'identity',lambda p,n: p.identity))
        self.enterContext(patch.object(restart,'sample',return_value=(0,True,ref,True)))
        self.enterContext(patch.object(restart,'read_view',return_value=view))
        def join(previous):
            return restart.join(root,dict(addresses=[]),b'',dict(genesis=policy['genesis']),ref,{},lambda:None,
                                previous,check_policy=True)
        self.assertEqual(join(['0','1','2','3'])['coinbaseSpendPolicy'],policy)
        self.assertEqual(join([])['coinbaseSpendPolicy'],policy)
        peers[-1].policy = dict(policy,longDaa=601,withoutAnchorDaa=601)
        with self.assertRaisesRegex(ValueError,'unexpected paid coinbase policy'):
            join([])
        peers[-1].policy = policy
        (root/'opening.json').write_bytes(canonical(dict(coinbaseSpendPolicy=dict(policy,baseDaa=True))))
        with self.assertRaisesRegex(ValueError,'changed paid opening policy'):
            join([])

    def test_full_inventory(self):
        fx = Standby()
        fx.setUp()
        self.addCleanup(fx.doCleanups)
        fx.rows[4] = fixture(4,bytes([71])*2592)
        coins = fx.rows[4]['split']['reads'][0]['outpoints'][1:]
        fx.coins.update({c['outpoint']:c for c in coins})
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        raw = canonical(dict(candidates=[dict(v,bond=k) for k,v in fx.rows.items()]))
        retained(root/'funded-plan.json',raw)
        expected = inventory(root,sha256(raw).hexdigest())
        self.assertEqual(len(expected),175)
        peer = fx.ctrl.peers[0]
        self.assertEqual(len(verify_coins(peer,fx.row,expected)),175)
        self.assertEqual(peer.call.call_count,3)
        coins[-1]['amount'] += 1
        with self.assertRaisesRegex(ValueError,'wrong selected split'):
            verify_coins(peer,fx.row,expected)
        with self.assertRaisesRegex(ValueError,'different signed split'):
            inventory(root,'0'*64)

    def test_one_reader(self):
        launch = dict(argv=['--palw-produce'],sourceDirectory='/private/requests')
        with patch('testnet12_tb1_trial_local.launch_settings',side_effect=lambda *_:(['node'],{})):
            for i in range(8):
                args,env = settings(Path('/private'),{},i,1,launch)
                self.assertEqual('--palw-produce' in args,i==0)
                self.assertEqual('MISAKA_MOE3_SOURCE_REQUEST' in env,i==0)
                self.assertEqual(env.get('MISAKA_PRIVATE_SOURCE_ONLY'),'1' if i==0 else None)
                self.assertIn('--palw-tb1-custody-dir=/private/holder-'+str(i),args)
                self.assertNotIn('MISAKA_PRIVATE_FLOOR_PARENT',env)
                path='/private/run/floor-parent'
                gated_args,gated=settings(Path('/private'),{},i,1,dict(launch,floorParent=path))
                self.assertEqual(gated_args.count('--palw-moe3-source-only'), int(i==0))
                self.assertNotIn('MISAKA_PRIVATE_SOURCE_ONLY',gated)
                self.assertEqual(gated.get('MISAKA_PRIVATE_FLOOR_PARENT'),path if i==0 else None)
            with self.assertRaisesRegex(ValueError,'foreign private turn'):
                settings(Path('/private'),{},0,1,dict(launch,floorParent='/elsewhere'))


class PortRestart(TestCase):
    def test_busy_port_is_rechecked_on_real_loopback(self):
        import socket
        from testnet12_tb1_edge_restart import await_restart_ports
        from testnet12_tb1_trial_local import HOST
        with socket.socket() as listener:
            listener.bind((HOST, 0))
            listener.listen()
            layout = dict(ports=[[listener.getsockname()[1]]], candidates=[])
            guards = []
            self.assertEqual(await_restart_ports(layout, lambda: guards.append(1),
                                                  sleep=lambda _: listener.close()), 1)
            self.assertEqual(len(guards), 3)

    def test_busy_port_has_bounded_budget(self):
        import errno
        from testnet12_tb1_edge_restart import await_restart_ports
        now = [0.]
        with patch('testnet12_tb1_trial_local.free_ports', side_effect=OSError(errno.EADDRINUSE, 'busy')):
            with self.assertRaises(OSError):
                await_restart_ports({}, lambda: None, clock=lambda: now[0],
                                    sleep=lambda delta: now.__setitem__(0, now[0]+delta))
        self.assertEqual(now[0], 65)

    def test_other_error_and_expired_session_are_terminal(self):
        import errno
        from testnet12_tb1_edge_restart import await_restart_ports
        with patch('testnet12_tb1_trial_local.free_ports', side_effect=OSError(errno.EACCES,'denied')):
            with self.assertRaises(PermissionError):
                await_restart_ports({}, lambda: None, sleep=lambda _: self.fail())
        from unittest.mock import Mock
        with patch('testnet12_tb1_trial_local.free_ports', side_effect=OSError(errno.EADDRINUSE, 'busy')) as bind:
            with self.assertRaises(TimeoutError):
                await_restart_ports({}, Mock(side_effect=[None, TimeoutError()]), sleep=lambda _: None)
            self.assertEqual(bind.call_count, 1)
