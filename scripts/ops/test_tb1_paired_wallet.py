"""Synthetic responses only. No key reads, processes, live grants or network requests."""
from copy import deepcopy
import os
from pathlib import Path
from types import SimpleNamespace as NS
import unittest
from unittest.mock import Mock, patch

import testnet12_tb1_paired_wallet as w
import test_testnet12_tb1_edge_payments as synthetic

pay = w.pay


class Adapter(unittest.TestCase):
    def setUp(self):
        sim = self.sim = synthetic.PaymentsTest('test_lost_response_is_read_only')
        self.addCleanup(sim.doCleanups)
        sim.setUp()
        book = self.book = sim.holder_book()
        sim.payments.reserve, sim.payments.state = book.reserve, book.state
        wallet = self.wallet = w.Wallet(None, plan_pin=sim.t.pin, other_reservations=lambda point:[])
        wallet.drive = NS(fleet=sim.fleet, cfg=sim.cfg, rounds=NS(point=sim.point))
        wallet.root,wallet.cli=sim.home,sim.home/'cli'
        wallet.peers=tuple(sim.fleet.peers)
        wallet.capture, wallet.plan, wallet.phase = sim.reader, deepcopy(sim.t.p), 'QUOTE'
        wallet.log, wallet.cwd, wallet.book = sim.home/'setup-cli', sim.root, book.log.root
        pay._mkdir(wallet.log)
        wallet.origin = '3'*64
        wallet.argv = pay._profile(sim.reader, sim.cfg)
        wallet.source = dict(wallet.plan['root'], address=wallet.plan['payer'])
        self.guard = wallet._guard = Mock()
        self.enterContext(patch.object(w.lane, 'room', return_value=True))
        self.execute = self.enterContext(patch.object(w, '_execute', side_effect=self.fake))
        self.secret = self.enterContext(patch.object(w, '_stdin', side_effect=AssertionError('unexpected key read')))
        for peer in sim.peers:
            original = peer.call
            def call(method, params, peer=peer, original=original):
                if method == 'getPalwAcceptanceReads':
                    reads = peer.data['reads']
                    return dict(reads, outpoints=[r for r in reads['outpoints'] if r['outpoint'] in params['outpoints']])
                return original(method, params)
            peer.call = call
        sim.payments.invoke = wallet.invoke
        book.competing = wallet.competing

    def fake(self, root, cli, args, cwd, guard, secret):
        self.assertEqual((root,cli),(self.wallet.root,self.wallet.cli))
        self.assertIs(guard, self.guard)
        self.assertEqual(secret is None, 'quote-send' in args)
        self.assertTrue(secret is None or callable(secret))
        label = self.sim.t.p['chain']['purposes'][len(self.sim.t.records)]
        self.sim.t.history['blocks'][-1]['header'].setdefault('palwStateRoot', '5' * 128)
        parent = deepcopy(self.sim.t.history)
        reply = self.sim.fake(args, cwd=cwd, stage=label, signing=secret is not None)
        if secret is not None:
            # The live adapter also requires the three transport records.
            self.wallet.capture.history = parent
            row = self.sim.t.records[-1]
            q, journal = row['quote'], row['journal']
            f = pay.f
            _, body = f.wallet_packet(q, journal)
            scope = journal['scope.json']['binding']
            header = parent['blocks'][-1]['header']
            target = dict(version=1, purpose='ordinary-wallet-send-v1', subject=scope,
                          genesis=q['genesis'], parameters=q['consensusParamsId'], schedule=q['consensusScheduleId'],
                          endpoint=f.jd(['service-wrpc-v1', 'ws://127.0.0.1:2222']), parent=q['checkpoint'],
                          headerCommitment=header['palwStateRoot'], nativePostState=None, importEpoch=0)
            dispatch = dict(destination=target, binding=f.quote_binding(q),
                            signedPacket=f.jd(['ordinary-wallet-send-v1', list(body)]), attempt=1, remaining=0)
            for name, data in zip(f.HANDOFF, (target, dispatch, dispatch), strict=True):
                pay._save(cwd/row['journalId']/'native'/name, data)
                journal[name] = data
            self.sim.t.sealed[-1]["journalSha256"] = f.pin(journal)
            reply.update(defaultAmount=False, operationId=scope, submission='rpc-acknowledged', selectedAcceptance=None)
        return reply

    def issue(self):
        sim = self.sim
        self.wallet.drive.rounds.point = sim.point
        bundle = sim.payments.issue(sim.point)
        self.assertEqual(bundle['kind'], 'wallet')
        sim.refresh()
        self.wallet.drive.rounds.point = sim.point
        sim.payments.accept(sim.point)
        return bundle

    def test_two_stages_with_role_and_native_originals(self):
        self.issue()
        self.sim.t.role()
        self.sim.refresh()
        self.issue()
        self.assertEqual(self.wallet.ids, self.sim.t.inventory)
        self.assertEqual(self.execute.call_count, 4)
        self.secret.assert_not_called()
        self.assertEqual(pay._names(self.wallet.log), {'00.QUOTE.json','00.SEND.json','01.QUOTE.json','01.SEND.json'})

    def test_replaced_argv_stops_before_quote(self):
        def tamper(argv, **kw):
            argv[3] = '127.0.0.1:2223'
            return self.wallet.invoke(argv, **kw)
        self.sim.payments.invoke = tamper
        with self.assertRaises(ValueError):
            self.issue()
        self.assertEqual(self.wallet.phase, 'STOP')
        self.execute.assert_not_called()

    def test_replaced_destination_stops_before_signer(self):
        def tamper(argv, **kw):
            if kw['signing']:
                argv[argv.index('--to')+1] = self.wallet.plan['payer']
            return self.wallet.invoke(argv, **kw)
        self.sim.payments.invoke = tamper
        with self.assertRaises(ValueError):
            self.issue()
        self.assertEqual(self.execute.call_count, 1)
        self.assertEqual(self.wallet.phase, 'STOP')

    def test_quote_bytes_replaced(self):
        def tamper(argv, **kw):
            if kw['signing']:
                path = kw['cwd']/argv[argv.index('--quote')+1]
                with path.open('ab') as stream:
                    stream.write(b' ')
            return self.wallet.invoke(argv, **kw)
        self.sim.payments.invoke = tamper
        with self.assertRaises(ValueError):
            self.issue()
        self.assertEqual(self.execute.call_count, 1)

    def test_lost_ack_is_terminal(self):
        self.sim.case = 'lost'
        with self.assertRaises(TimeoutError):
            self.issue()
        self.assertEqual(self.wallet.phase, 'STOP')
        with self.assertRaises(ValueError):
            self.wallet.invoke([], cwd=self.wallet.cwd, stage='modelBinding', signing=True)
        self.assertEqual(self.execute.call_count, 2)
        self.secret.assert_not_called()

    def test_missing_or_replaced_independent_reservation(self):
        def tamper(argv, **kw):
            if kw['signing']:
                (self.wallet.book/'00.json').unlink()
            return self.wallet.invoke(argv, **kw)
        self.sim.payments.invoke = tamper
        with self.assertRaises(ValueError):
            self.issue()
        self.assertEqual(self.execute.call_count, 1)

    def test_competing_union(self):
        a, b, c = self.sim.t.protected[:3]
        self.wallet.others = lambda p:[a]
        self.sim.peers[5].data['locks']['lockedBondOutpoints'] = [pay.gate._token(b)]
        self.sim.peers[7].data['mempool']['mempoolEntries'] = [
            dict(is_orphan=True, transaction=dict(inputs=[dict(previousOutpoint=c)]))]
        self.assertEqual(set(map(w.f.point, self.wallet.competing(self.sim.point))), set(map(w.f.point,[a,b,c])))

    def test_unavailable_competing_gate(self):
        self.wallet.others = lambda p:None
        with self.assertRaises(ValueError):
            self.issue()
        self.execute.assert_not_called()

    def test_late_lock_stops_signing(self):
        def invoke(argv, **kw):
            if kw['signing']:
                locked = pay.gate._token(self.wallet.source['outpoint'])
                self.sim.peers[6].data['locks']['lockedBondOutpoints'] = [locked]
            return self.wallet.invoke(argv, **kw)
        self.sim.payments.invoke = invoke
        with self.assertRaises(ValueError):
            self.issue()
        self.assertEqual(self.execute.call_count, 1)

    def test_new_duty_during_quote(self):
        def invoke(argv, **kw):
            if kw['signing']:
                self.sim.peers[6].data['mempool']['mempoolEntries'] = [
                    dict(transaction=dict(inputs=[dict(previousOutpoint=self.sim.t.protected[2])]))]
            return self.wallet.invoke(argv, **kw)
        self.sim.payments.invoke = invoke
        with self.assertRaises(ValueError):
            self.issue()
        self.assertEqual(self.execute.call_count, 1)

    def test_49_originals_and_last_seal(self):
        self.wallet.scope=dict(started=41.25,planSha256=self.wallet.pin,origin=self.wallet.origin,argv=self.wallet.argv,
                               genesis=self.wallet.plan['identity']['genesis'],sourceCommit=self.wallet.plan['identity']['sourceCommit'])
        pay._save(self.wallet.log/'scope.json',self.wallet.scope)
        for _ in range(49):
            self.issue()
        self.assertEqual(self.wallet.phase,'LAST')
        self.assertEqual(len(self.wallet.sealed),48)
        report=self.sim.payments.finish(self.sim.point)
        self.wallet.finish(report)
        self.assertEqual(self.wallet.phase,'FINISHED')
        self.assertEqual(self.wallet.sealed,self.sim.t.sealed)
        self.assertEqual(self.wallet.fees,49*250000)
        self.assertEqual(self.execute.call_count,98)
        self.secret.assert_not_called()
        with self.assertRaises(ValueError):
            self.wallet.finish(report)
        path=self.wallet.log/'48.SEND.json'
        item=pay._read(path)
        item['argv'][3]='127.0.0.1:65001'
        path.write_bytes(w.f.encoded(item))
        with self.assertRaisesRegex(ValueError,'command'):
            w.check_intents(self.wallet.log,self.wallet.cwd,self.wallet.book,self.wallet.plan,report,self.wallet.scope)

    def test_changed_observer(self):
        self.wallet.peers=tuple(reversed(self.wallet.peers))
        with self.assertRaises(ValueError):
            self.issue()
        self.execute.assert_not_called()

    def test_wrong_candidate(self):
        with self.assertRaises(ValueError):
            w._build(dict(build=dict(directory=str(self.sim.home))),dict(build={}))

    def test_no_sign_after_guard_stop(self):
        def invoke(argv, **kw):
            if kw['signing']:
                self.guard.side_effect = ValueError('capacity stop')
            return self.wallet.invoke(argv, **kw)
        self.sim.payments.invoke = invoke
        with self.assertRaisesRegex(ValueError, 'capacity stop'):
            self.issue()
        self.assertEqual(self.execute.call_count, 1)


class ProcessBoundary(unittest.TestCase):
    def setUp(self):
        from tempfile import TemporaryDirectory
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        (self.root/'runtime').mkdir(mode=0o700)
        self.cli=self.root/'bin/misaka'
        self.spawn = self.enterContext(patch.object(w.subprocess, 'Popen'))

    def test_quote_has_no_secret_channel(self):
        def fake(args, **kw):
            self.assertEqual(args[0], str(self.cli))
            self.assertIs(kw['stdin'], w.subprocess.DEVNULL)
            self.assertNotIn('OPENSSL', kw['env'])
            self.assertTrue(kw['close_fds'])
            kw['stdout'].write(b'{"ok":true}\n')
            kw['stdout'].flush()
            return NS(wait=lambda timeout:0, poll=lambda:0)
        self.spawn.side_effect = fake
        self.assertEqual(w._execute(self.root,self.cli,['synthetic'], self.root, lambda:None, None), dict(ok=True))

    def test_stop_reaps_only_owned_cli(self):
        child = self.spawn.return_value
        child.poll.return_value = None
        guard = Mock(side_effect=[None, None, ValueError('stopped')])
        with self.assertRaisesRegex(ValueError,'stopped'):
            w._execute(self.root,self.cli,['synthetic'], self.root, guard, None)
        child.kill.assert_called_once_with()
        child.wait.assert_called_once_with()

    def test_stop_before_input(self):
        supplier = Mock()
        with self.assertRaises(ValueError):
            w._execute(self.root,self.cli,[], self.root, Mock(side_effect=ValueError('stopped')), supplier)
        self.spawn.assert_not_called()
        supplier.assert_not_called()


class Pipe(unittest.TestCase):
    def setUp(self):
        from tempfile import TemporaryDirectory
        self.root=Path(self.enterContext(TemporaryDirectory())).resolve()
        (self.root/'runtime').mkdir(mode=0o700)
        self.raw=bytearray(b'a'*64+b'\n')
        self.proc=self.enterContext(patch.object(w.subprocess,'Popen')).return_value
        self.proc.poll.return_value=None
        self.proc.stdin.write.return_value=65

    def execute(self,guard):
        try:
            w._execute(self.root,self.root/'cli',[],self.root,guard,lambda:self.raw)
        finally:
            self.assertEqual(self.raw,bytes(65))

    def test_revoke_before_pipe(self):
        with self.assertRaisesRegex(ValueError,'revoked'):
            self.execute(Mock(side_effect=[None,None,ValueError('revoked')]))
        self.proc.stdin.write.assert_not_called()
        self.proc.kill.assert_called_once()
        self.proc.wait.assert_called_once_with()

    def test_partial_pipe(self):
        self.proc.stdin.write.return_value=40
        with self.assertRaisesRegex(ValueError,'incomplete'):
            self.execute(Mock())
        self.proc.kill.assert_called_once()
        self.proc.stdin.write.assert_called_once()

    def test_cancel_wait(self):
        self.proc.wait.side_effect=[w.subprocess.TimeoutExpired('fixture',0.2),0]
        with self.assertRaisesRegex(ValueError,'revoked'):
            self.execute(Mock(side_effect=[None]*4+[ValueError('revoked')]))
        self.proc.kill.assert_called_once()
        self.proc.stdin.write.assert_called_once()
        self.assertEqual(self.proc.wait.call_count,2)

    def test_lost_reply(self):
        self.proc.wait.return_value=0
        self.proc.poll.return_value=0
        with self.assertRaisesRegex(ValueError,'missing or oversized'):
            self.execute(Mock())
        self.proc.stdin.write.assert_called_once()
        self.proc.kill.assert_not_called()


class Guard(unittest.TestCase):
    def setUp(self):
        from tempfile import TemporaryDirectory
        import threading
        root=Path(self.enterContext(TemporaryDirectory())).resolve()
        status=NS(is_set=lambda:False)
        watch=NS(root=root,started=50,thread=NS(is_alive=lambda:True),stopping=status,done=status,
                 closing=status,ready=None,guard=lambda:True,authority=NS(started=50,check_setup=lambda:True),
                 opening=NS(read=Mock(return_value=b'opening')),opening_sha256=w.sha256(b'opening').hexdigest())
        wallet=self.item=w.Wallet(watch,plan_pin='a'*64,other_reservations=lambda p:[])
        wallet.root=root
        wallet.owner=(os.getpid(),threading.get_ident())
        wallet.marker=root/'fixture'
        wallet.origin=watch.opening_sha256
        wallet.bound=True
        wallet.started=50
        wallet.cli=root/'bin/misaka'
        wallet.cli.parent.mkdir(mode=0o700)
        wallet.cli.write_bytes(b'fixture')
        wallet.cli.chmod(0o700)
        wallet.stamps={wallet.cli:w._binary(wallet.cli)}
        wallet.birth=1
        wallet.custody=object()
        self.custody=self.enterContext(patch.object(w,'_fresh_treasury',return_value=wallet.custody))
        self.clock=self.enterContext(patch.object(w.time,'monotonic',return_value=65))
        fleet=NS(after={})
        wallet.capture=NS(fleet=fleet,native={},failed=False)
        wallet.drive=NS(root=root,fleet=fleet,permit=root/'permit',cfg=dict(build=dict(directory=str(root))))
        wallet.parent=wallet.drive.paired_parent=NS(watch=watch,started=50,drive=wallet.drive,used=False,live=Mock())
        wallet._guard()

    def test_no_reset_of_time(self):
        self.clock.return_value=3050
        with self.assertRaises(ValueError):
            self.item._guard()

    def test_other_origin(self):
        self.item.watch.opening.read.return_value=b'other'
        with self.assertRaises(ValueError):
            self.item._guard()

    def test_foreign_process(self):
        self.item.owner=(os.getpid()+1,self.item.owner[1])
        with self.assertRaises(ValueError):
            self.item._guard()

    def test_lost_custody(self):
        self.custody.return_value=object()
        with self.assertRaises(ValueError):
            self.item._guard()

    def test_replaced_cli(self):
        self.item.cli.unlink()
        self.item.cli.write_bytes(b'changed fixture')
        self.item.cli.chmod(0o700)
        with self.assertRaises(ValueError):
            self.item._guard()

    def test_late_grant(self):
        self.item.parent.used=True
        with self.assertRaises(ValueError):
            self.item._guard()
