"""Local failures around the one-time native approval boundary."""
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import Mock, patch
import subprocess
import testnet12_tb1_edge_session as session
from testnet12_mad2_payments import canonical, retained


class Approval(TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        terms = dict(genesis='ab'*64)
        self.evidence = dict(genesis=terms['genesis'],authority='12'*64,selected='23'*64)
        self.request = canonical(dict(kind=session.setup.POLICY,terms=terms,authority_id=self.evidence['authority']))
        self.signed = canonical(dict(terms=terms))
        self.response = dict(authorityId=self.evidence['authority'],signaturesVerified=True)
        self.authority = SimpleNamespace(prefix=['isolated-cli'],call=Mock(return_value=(self.response,self.signed)))

        def sign(cmd,**kwargs):
            self.assertEqual(cmd[1:3],['sign','--prepared'])
            self.assertEqual(cmd[3].read_bytes(),self.request)
            self.assertTrue((self.root/'operation.intent.json').exists())
            retained(cmd[cmd.index('--out')+1],self.signed)
            return canonical(self.response)
        self.command = self.enterContext(patch.object(session.subprocess,'check_output',side_effect=sign))

    def approve(self, review=lambda:True):
        return session.approve_once(self.root,self.authority,self.root/'unused.seed',self.request,self.evidence,review)

    def test_no_signature_after_view_change(self):
        with self.assertRaises(ValueError):
            self.approve(lambda:False)
        self.command.assert_not_called()
        self.assertFalse((self.root/'operation.intent.json').exists())

    def test_resumes_only_same_original_after_post_signing_failure(self):
        with self.assertRaises(ValueError):
            self.approve(Mock(side_effect=[True,False]))
        self.assertFalse((self.root/'operation.receipt.json').exists())
        self.assertEqual(self.approve(),self.signed)
        self.assertEqual(self.approve(),self.signed)
        self.evidence['selected'] = 'cf'*64
        with self.assertRaises(ValueError):
            self.approve()
        self.command.assert_called_once()

    def test_timeout_without_file_keeps_intent(self):
        self.command.side_effect = subprocess.TimeoutExpired('isolated-cli',60)
        with self.assertRaises(subprocess.TimeoutExpired):
            self.approve()
        with self.assertRaises(FileNotFoundError):
            self.approve()
        self.command.assert_called_once()
        self.assertTrue((self.root/'operation.intent.json').exists())


class FleetReview(TestCase):
    def test_last_peer_group_disagrees_before_signing(self):
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        obj = session.SuccessorSession.__new__(session.SuccessorSession)
        obj.session = obj.directory = root
        obj.cli = root/'cli'
        retained(obj.cli,b'fixture')
        obj.cli_pin = session.sha256(b'fixture').hexdigest()
        retained(root/'tb1-edge-generation-2.seed',b'fixture')
        owner = 'ab'*64
        point = dict(parent='bc'*64,sink='cd'*64,virtual=22)
        committee = dict(selectedTip=point['sink'],currentGeneration=dict(
            generation=2,startBlock=point['parent'],assignment=owner))
        prior = dict(currentGeneration=dict(generation=1,successor=dict(assignment=owner)))
        obj.fleet = SimpleNamespace(peers=list(range(8)),ids=list(range(8)),epochs=[1]*8,
                                    fleet=Mock(return_value=point))
        obj.rows = {i:dict(split={}) for i in range(8)}
        obj.policies = {i:{} for i in obj.rows}
        obj.occupied, obj.review, obj.manifest, obj.authority = [], {}, {}, Mock()
        obj.installed = dict(genesis='ef'*64)
        obj.verify_files = Mock()
        obj.slots = Mock(return_value=dict(role=[1],paid=[]))
        grant = dict(payer='aa'*64,authorized_sources=[{},{}])
        obj.inventory = {2:grant}
        cut = dict(assignment=owner,selected=point['sink'],virtualParents=[point['sink']],
                   virtualDaa=22,observerSessionsSha256='11'*32,authority='21'*64)
        second = dict(cut,observerSessionsSha256='22'*32)
        self.enterContext(patch.object(session.funding,'sponsor_public',return_value=b'x'*2592))
        prepare = self.enterContext(patch.object(session.funding,'prepare_successor',
            return_value=(dict(policy=grant,coins=[1]),b'prepared',cut)))
        observe = self.enterContext(patch.object(session.booking,'observe_sponsor',side_effect=[
            (second,committee,[1]),(cut,committee,[1]),(second,committee,[2])]))
        def before_signing(*args):
            args[-1]()
            self.fail('changed source accepted')
        self.enterContext(patch.object(session,'approve_once',side_effect=before_signing))
        publish = self.enterContext(patch.object(session.funding,'publish'))
        with self.assertRaisesRegex(ValueError,'changed original sponsor observations'):
            obj.accepted(point,committee,prior,dict(seats=[dict(index=i) for i in range(4)]))
        prepare.assert_called_once()
        self.assertEqual([c.args[0] for c in observe.call_args_list],[[4,5,6,7],[0,1,2,3],[4,5,6,7]])
        publish.assert_not_called()
