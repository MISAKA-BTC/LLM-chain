"""Regression tests with fake peers. No signing, RPC or real-source publication."""
import os
from copy import deepcopy
from hashlib import sha256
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
        self.current = dict(generation=1, roleDeadlineExclusiveDaa=457)
        p.r.committee = dict(currentGeneration=self.current)
        self.policy = dict(genesis=p.x.fleet.after['genesis'], baseDaa=1, longDaa=600, withoutAnchorDaa=600)
        with patch('testnet12_tb1_service_payments.coinbase_policy', return_value=self.policy):
            award.save_final(self.session,self.before)

    def test_role_limit_does_not_prevent_award_attempts(self):
        path = self.p.p.directory/'first-award-start.json'
        w = document(path)['serviceAgeWindow']
        self.assertTrue(w['excludedByRoleDeadline'])
        self.assertFalse(w['paymentObserved'] or w['signingAuthorized'])
        self.assertEqual(w['earliestPossibleDaa'], self.before['virtual']+600)
        award.check_turn(self.session, self.before, 1)

    def test_unanimous_policy_required_before_award(self):
        policies = [self.policy]*7 + [dict(self.policy, longDaa=601, withoutAnchorDaa=601)]
        with patch('testnet12_tb1_service_payments.coinbase_policy', side_effect=policies):
            with self.assertRaisesRegex(ValueError, 'different initial age policy'):
                award.read_window(self.session.f, self.before, self.current)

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

    def completed(self):
        p = self.p
        self.assertFalse(p.c.complete)
        award.check_turn(self.session,self.before,1)
        final_point = p.last[0]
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
        terminal = dict(row['accounting'],claim=row['claim'],serviceAge=dict(policy=self.policy))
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
        original = directory
        directory = self.log.parent/'drive'
        packet = directory/f"body-{block['blue']}.json"
        batch = directory/f"receipts-{block['blue']}.json"
        saved = {directory.parent/'active.json':canonical(dict(peers=list(p.x.fleet.ids))),
                 directory/f"body-{final_point['blue']}.json":canonical(dict(selected=final_point,block=p.x.blocks[row['final']])),
                 packet:canonical(dict(selected=block,block=p.x.blocks[block['sink']])),
                 batch:canonical(p.last[2])}
        for v in (final,point):
            saved[directory/f"view-{v['blue']}.json"]=canonical(dict(row=v, view=dict(currentGeneration=self.current)))
        def load(path):
            if path in saved:
                return saved[path]
            return (original/path.name if path.parent==directory else path).read_bytes()
        return directory,proof,obs,load,saved,packet,batch

    def test_single_final_source_award_acceptance_and_replay(self):
        directory,proof,obs,load,saved,_,batch = self.completed()
        award.audit(directory,proof,obs,read_raw=load)
        rows = deepcopy(self.p.last[2])
        rows['transactions'].reverse()
        saved[batch] = canonical(rows)
        award.audit(directory,proof,obs,read_raw=load)
        for k in ('claim','reservation','acceptingBlock'):
            with self.subTest(k=k),self.assertRaises((ValueError,FileNotFoundError)):
                award.audit(directory,dict(proof,**{k:'aa'*64}),obs,read_raw=load)
        with self.assertRaises(ValueError):
            award.audit(directory,proof,dict(obs,fees=self.owner.total),read_raw=load)


    def test_replay_log_interval_allows_appends_but_rejects_edits_truncation_and_replacement(self):
        directory,proof,obs,load,*_ = self.completed()
        raw = self.log.read_bytes()
        self.log.write_bytes(raw+b'[palw-producer] award_source different later turn\n')
        award.audit(directory,proof,obs,read_raw=load)
        for changed in (raw.replace(b'Some(42)',b'Some(41)'),raw[:-1]):
            self.assertNotEqual(raw,changed)
            self.log.write_bytes(changed)
            with self.assertRaises(ValueError):
                award.audit(directory,proof,obs,read_raw=load)
        self.log.rename(self.log.with_suffix('.previous'))
        self.log.write_bytes(raw)
        with self.assertRaisesRegex(ValueError,'replaced'):
            award.audit(directory,proof,obs,read_raw=load)

    def test_accepting_child_coinbase_receipts_grants_and_opening(self):
        directory,proof,obs,load,saved,packet,batch = self.completed()
        def reject(path, raw):
            with self.subTest(file=path.name),patch.dict(saved,{path:raw}),self.assertRaises(ValueError):
                award.audit(directory,proof,obs,read_raw=load)
        self.assertEqual(len(list(self.queue.iterdir())),3)
        for path in self.queue.iterdir():
            reject(path,path.read_bytes()+b' ')
        opening = directory/f"source-turn-{self.before['sink']}.json"
        reject(opening,load(opening)+b' ')
        for field, value in [('acceptedRoot','a4'*64),('acceptedCount',1),('acceptingBlock','b6'*64),
                             ('signedHash','cd'*64),('acceptingDaa',0)]:
            rows = deepcopy(self.p.last[2])
            rows['transactions'][0]['receipt'][field] = value
            reject(batch,canonical(rows))
        body = deepcopy(self.p.x.blocks[self.p.last[0]['sink']])
        body['transactions'][0]['outputs'][0]['value'] += 1
        reject(packet,canonical(dict(selected=self.p.last[0],block=body)))

    def test_rehashed_summary_cannot_substitute_another_winner(self):
        import json
        directory,proof,obs,load,saved,_,_ = self.completed()
        name = directory/f"source-turn-{self.before['sink']}.selected"
        record = directory/f"award-{proof['claim']}.json"
        summary = directory/'first-award.json'
        # Change one value, then refresh every enclosing digest. The
        # independent source files must still prevent a positive audit.
        for path, value in [(('native','events',2,'bucket'),99), (('subsidySompi',),3001),
                (('coinbaseHash',),'a5'*64), (('parentJournal',),'a1'*128),
                (('publication','grants','source'),1), (('publication','request','extraData'),'MOE3SRC2'),
                (('sourceBody','header','nonce'),43<<22),
                (('native','offset'),True), (('native','length'),(16<<20)+1)]:
            with self.subTest(path=path),patch.dict(saved):
                winner = json.loads(load(name))
                part = winner
                for field in path[:-1]:
                    part = part[field]
                part[path[-1]] = value
                saved[name] = canonical(winner)
                saved[record] = canonical(dict(json.loads(load(record)),sourceRecord=sha256(saved[name]).hexdigest()))
                saved[summary] = canonical(dict(json.loads(load(summary)),awardSha256=sha256(saved[record]).hexdigest()))
                changed = dict(obs,award=dict(obs['award'],sha256=sha256(saved[summary]).hexdigest()))
                with self.assertRaises(ValueError):
                    award.audit(directory,proof,changed,read_raw=load)

    def test_draw_must_have_one_unambiguous_winner_after_legal_misses(self):
        source = self.win()
        lines = self.log.read_text().splitlines()
        self.assertEqual(len(lines),5)
        miss = lines[:2]+[lines[2].replace('draw_won','class_lost')]
        def trace(prefix):
            return fx.source.trace_draw(prefix+lines,self.before['sink'],self.job.job_ref,'MOE3SRC1',source['sink'])
        self.assertEqual(len(trace(lines[:1]+lines[:2]+miss)),11)
        self.assertEqual(len(trace(lines[:3])),8)
        for prefix in (lines,lines[:4],miss[-1:],lines[1:2],miss+miss[-1:],
                       ['[palw-producer] award_source'],[lines[0]+' '+lines[0]]):
            with self.subTest(prefix=len(prefix)),self.assertRaises(ValueError):
                trace(prefix)


    def test_template_must_match_the_winning_draw_and_submission(self):
        source = self.win()
        lines = self.log.read_text().splitlines()
        def trace(templates):
            tagged = lines[:2]+[line+' template='+key for line,key in zip(lines[2:],templates,strict=True)]
            return fx.source.trace_draw(tagged,self.before['sink'],self.job.job_ref,'MOE3SRC1',source['sink'])
        key = 'dc'*64
        events = trace([key]*3)
        self.assertEqual(events[-1]['template'],key)
        for i in range(3):
            changed = [key]*3
            changed[i] = 'ed'*64
            with self.assertRaises(ValueError):
                trace(changed)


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

    def test_original_parent_poll_is_bounded_and_stops_on_completion(self):
        from testnet12_tb1_trial_source import wait_for_draw
        def simulate(first, end, installed=True, done=999):
            now = [0.]
            seen = []
            def sleep(delay):
                now[0] += delay
            clock = NS(monotonic=lambda:now[0],sleep=sleep)
            def present(p):
                return installed if p=='request' else now[0]>=done
            with patch.object(scope,'FIRST_TURNS',first), \
                 patch('testnet12_tb1_trial_source.time',clock), \
                 patch('testnet12_tb1_trial_source.os.path.lexists',side_effect=present):
                result = wait_for_draw('finish','request',lambda:seen.append(now[0]),end,
                                       initial=True,status=lambda:{})
            self.assertTrue(seen)
            self.assertLessEqual(max(seen),end)
            return result
        self.assertEqual(simulate(False,300),15000)
        self.assertEqual(simulate(True,300),180000)
        self.assertEqual(simulate(True,42),42000)
        self.assertTrue(6000 <= simulate(True,300,False) <= 6100)
        self.assertTrue(22000 <= simulate(True,300,done=22) <= 22100)
