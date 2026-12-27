"""Exercise the G1 inventory and restart contexts together, without launching a node."""
from contextlib import nullcontext
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch
import time

import test_tb1_first_inventory as staged
import testnet12_tb1_edge_restart as restart
from testnet12_tb1_trial_progress import document, issue_once


class ObserverHandoff(TestCase):
    bind = staged.Staged.bind
    handoff = staged.Staged.handoff
    checked = staged.Staged.checked
    rebuilt = staged.Staged.rebuilt
    prepare = staged.Staged.prepare

    def setUp(self):
        staged.Staged.setUp(self)
        self.staged = staged.handoff.stage(*self.args,ledger=self.ledger)
        root = self.root
        for name in ['readers','standby','run',*(f'node-{n}' for n in range(1,9))]:
            (root/name).mkdir(mode=0o700,exist_ok=True)
        self.watch.authority.started = time.monotonic()
        row = dict(parent='b'*128,sink='c'*128,blue=308,virtual=154)
        issue_once(root/'connected.json',dict(genesis=self.native['genesis'],originMs=12))
        issue_once(root/'run/clock',dict(timestampMs=20))
        issue_once(root/'standby/accepted-7.json',dict(child=row))
        issue_once(root/'standby/inventory.json',dict(row=row))
        issue_once(root/'stopped.json',dict(connected=True,exits=[0]*4))
        issue_once(root/'readers/stopped.json',dict(exits=[0]*4,issues=[]))
        (root/'run/heartbeat-permit.submitted-child').write_bytes(bytes.fromhex(row['parent']+row['sink']))
        report=dict(view={},row=row,coins=[],splits=[],peers=self.peers)
        issue_once(root/'readers/observer-report.json',dict(report,origin=12,initial=dict(timestampMs=20)))
        for module, attrs in [
            (restart,dict(eight_ports=self.cfg,inventory={},source={},single_writer=nullcontext(lambda:None),
                          check_retention=None,install=None,await_restart_ports=0,settings=(['fixture'],{}),
                          join=report,bind_nodes=None)),
            (restart.local,dict(load_session=(self.cfg,self.wire,self.native),space=None,
                                node_stack_prefix=[],stop_nodes=([0]*8,[])))]:
            for key,value in attrs.items():
                self.enterContext(patch.object(module,key,return_value=value))
        self.launch = self.enterContext(patch.object(restart.subprocess,'Popen',side_effect=[
            SimpleNamespace(pid=i+1000,poll=lambda:None) for i in range(8)]))

    def run_observers(self):
        return restart.observers(self.root,extra_base=48100,funded_sha256='4'*64,watch=self.watch,
                                 restart=True,verification=self.ledger)

    def test_initial_active_through_unsigned_handoff(self):
        with self.run_observers() as report:
            self.assertEqual(report['peers'],self.peers)
            self.assertEqual(self.launch.call_count,8)
            active=document(self.root/'runtime/active.json')
            self.assertNotIn('sourceTurns',active)
            self.assertEqual(active['verification'],document(self.root/staged.inv.FIRST_RECORD)['verification'])
            self.assertEqual(self.prepare(self.staged).plan_pin,staged.pin(self.request))
        self.assertEqual(document(self.root/'runtime/stopped.json'),dict(exits=[0]*8,issues=[]))

    def test_changed_verification_before_restart(self):
        self.data['cases'][0]['plan']='new'
        self.ledger.write_bytes(staged.canonical(self.data))
        with self.assertRaises(ValueError), self.run_observers():
            self.fail('must not restart')
        self.launch.assert_not_called()

    def test_changed_plan_after_join_does_not_publish_active(self):
        original = restart.join.return_value
        def replace(*args):
            self.data['cases'][0]['plan']='different'
            self.ledger.write_bytes(staged.canonical(self.data))
            return original
        restart.join.side_effect=replace
        with self.assertRaises(ValueError), self.run_observers():
            self.fail('must not yield')
        self.assertFalse((self.root/'runtime/active.json').exists())
        self.assertTrue((self.root/'runtime/stopped.json').exists())
