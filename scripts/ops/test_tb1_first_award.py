"""Regression tests with fake peers. No signing, RPC or real-source publication."""
import os
import unittest
from pathlib import Path
from types import SimpleNamespace as NS
from unittest.mock import patch
import test_tb1_trial_source as fx
import testnet12_tb1_first_award as award
from testnet12_tb1_edge_worker import scope
from testnet12_tb1_trial_progress import document, issue_once, canonical


class InitialTurn(unittest.TestCase):
    setup_path = fx.PaidPath.setup_path
    final = fx.PaidPath.final
    install = fx.PaidPath.install
    win = fx.PaidPath.win
    fund = fx.PaidPath.award
    accept = fx.PaidPath.accept

    def setUp(self):
        self.enterContext(patch.dict(os.environ,RETRY_SCOPE=scope.AWARD))
        self.enterContext(patch.object(scope,'FIRST_TURNS',True))
        self.enterContext(patch.object(award,'FIRST_TURNS',True))
        self.setup_path(1)
        p = self.p
        p.r.fleet = p.x.fleet
        p.r.directory = p.p.directory
        plan = dict(observation=scope.AWARD,roles=dict(originalWindowBounds={'generation0':{}}),
                    jobs=[dict(slot=0,producer=6,supplier=4,watchWindow=dict(latestPossibleFinalDaa=99))])
        owner = self.owner = NS(plan=plan,rounds=p.r,awards={},pending={},count=1,
                               observer=NS(continuous=True),total=dict(worker=19,provider=4),
                               refs=[self.job.job_ref],accepted=[self.job.done])
        self.session = NS(pair=p.c,owner=owner,f=p.x.fleet,first=1,initial_window=True,
                          guard=p.c.guard,complete=False)
        award.save_final(self.session,self.before)

    def test_final_only_and_paired_cannot_continue_as_initial(self):
        for mode in (scope.SINGLE,scope.PAIRED,scope.FIRST):
            with self.subTest(mode=mode),patch.dict(os.environ,RETRY_SCOPE=mode),self.assertRaises(ValueError):
                award.check_turn(self.session,self.before,1)
            with patch.dict(self.owner.plan,observation=mode),self.assertRaises(ValueError):
                award.check_turn(self.session,self.before,1)
        with self.assertRaises(ValueError):
            award.save_final(self.session,self.before)
        with self.assertRaises(ValueError):
            award.check_turn(self.session,self.before,2)
        with self.assertRaises(ValueError):
            award.finish(self.session,self.p.p.directory,self.before)

    def test_last_grant_is_valid_only_for_this_parent(self):
        self.owner.count=3
        award.check_turn(self.session,self.before,1)
        (self.queue/(self.before['sink']+'.json')).unlink()
        with self.assertRaisesRegex(ValueError,'opportunity'):
            award.check_turn(self.session,self.before,1)

    def test_changed_final_baseline(self):
        path = self.p.p.directory/'first-award-start.json'
        path.write_bytes(path.read_bytes()+b' ')
        with self.assertRaisesRegex(ValueError,'award start'):
            award.check_turn(self.session,self.before,1)

    def test_different_ticket_is_rejected_even_if_all_peers_agree(self):
        self.win()
        self.fund()
        with self.assertRaisesRegex(ValueError,'different work'):
            self.accept(alter=lambda d,i:d['receipt']['consumedExecSlot'].update(reservation='ae'*64))
        self.assertFalse(self.p.c.complete)

    def test_single_final_source_award_acceptance_and_replay(self):
        p = self.p
        self.assertFalse(p.c.complete)
        award.check_turn(self.session,self.before,1)
        source = self.win()
        self.assertFalse(p.c.complete)
        block = self.fund()
        self.assertFalse(p.c.complete)
        point = self.accept()
        self.assertTrue(p.c.complete)
        self.session.complete = p.c.complete
        self.owner.total['worker'] += 3
        self.owner.awards[0] = block['sink']
        directory = p.p.directory
        row = p.c.awards[1]
        self.assertEqual(row['receipt']['source'],source['sink'])
        self.assertEqual(point['parent'],block['sink'])
        terminal = dict(row['accounting'],claim=row['claim'])
        with patch.object(award,'terminal_award',return_value=(0,terminal)):
            final, fees, extra = award.finish(self.session,directory,point)
            with self.assertRaises(FileExistsError):
                award.finish(self.session,directory,point)
        self.assertEqual(fees,dict(worker=19,provider=4))
        self.assertEqual(final,self.before)
        obs = dict(extra,requests=1,selected=final['sink'],fees=fees)
        proof = dict(claim=row['claim'],genesis=row['genesis'],acceptingBlock=final['sink'],
                     blue=final['blue'],daa=final['daa'],reservation=self.job.job_ref[-64:].hex(),
                     accepted={k:dict(parent=h) for k,h in self.job.done.items()})
        saved = {directory.parent/'active.json':canonical(dict(peers=list(p.x.fleet.ids))),
                 directory/f"body-{block['blue']}.json":canonical(dict(selected=block))}
        for v in (final,point):
            saved[directory/f"view-{v['blue']}.json"]=canonical(dict(row=v))
        def load(path):
            return saved[path] if path in saved else path.read_bytes()
        award.audit(directory,proof,obs,read_raw=load)
        for k in ('claim','reservation','acceptingBlock'):
            with self.subTest(k=k),self.assertRaises((ValueError,FileNotFoundError)):
                award.audit(directory,dict(proof,**{k:'aa'*64}),obs,read_raw=load)
        with self.assertRaises(ValueError):
            award.audit(directory,proof,dict(obs,fees=self.owner.total),read_raw=load)


class InitialCarrier(unittest.TestCase):
    def test_gate_only_on_the_private_queue_reader(self):
        from testnet12_tb1_edge_source import settings, SOURCE_ONLY
        root = Path('/private')
        launch = dict(argv=['--palw-produce'],sourceDirectory='/private/queue',
                      initialScope=scope.AWARD,floorParent='/private/run/floor-parent')
        with patch.dict(os.environ,RETRY_SCOPE=scope.AWARD), patch.object(scope,'FIRST_TURNS',True), \
             patch('testnet12_tb1_trial_local.launch_settings',side_effect=lambda *_:(['node'],{})):
            for i in range(8):
                argv,env=settings(root,{},i,1,launch)
                self.assertNotIn(SOURCE_ONLY,argv)
                self.assertEqual('--palw-produce' in argv,i==0)
                self.assertEqual(env,{} if i else dict(MISAKA_PRIVATE_SOURCE_ONLY='1',
                    MISAKA_MOE3_SOURCE_REQUEST=launch['sourceDirectory'],
                    MISAKA_PRIVATE_FLOOR_PARENT=launch['floorParent']))
            for override in [dict(initialScope=scope.SINGLE),dict(initialScope=None),
                             dict(argv=['--palw-produce',SOURCE_ONLY]),dict(floorParent='/other')]:
                with self.assertRaises(ValueError):
                    settings(root,{},0,1,dict(launch,**override))
            with self.assertRaises(ValueError):
                settings(root,{},0,1,{k:v for k,v in launch.items() if k!='floorParent'})
            with patch.dict(os.environ,RETRY_SCOPE=scope.PAIRED),self.assertRaises(ValueError):
                settings(root,{},0,1,launch)
