"""One retained source publication, without a producer or private inputs."""
from hashlib import blake2b
import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'drills'))
from testnet12_tb1_first_source import publication, trace


class FirstSource(unittest.TestCase):
    def setUp(self):
        self.parent, self.claim, self.slot, genesis, final = (f'{i:0128x}' for i in range(1,6))
        self.proof = dict(genesis=genesis,claim=self.claim,acceptingBlock=self.parent,reservation=self.slot,
                          daa=90,accepted={'Final':dict(parent=final)})
        self.ref = b'MOE2REF1'+bytes.fromhex(self.claim)+bytes(104)+bytes.fromhex(self.slot)
        key = blake2b(b'MISAKA/producer/source-allowance/v1'+bytes.fromhex(genesis+self.slot)).hexdigest()
        self.packet = dict(parent=self.parent,extraData='MOE3SRC1'+genesis+self.ref.hex())
        names = [self.parent+'.json',f'.session-{genesis}-0.json',f'.source-{key}-0.json']
        self.files = dict.fromkeys(names,json.dumps(self.packet).encode())
        self.event = dict(outcome='source_request_published',sink=self.parent,claim=self.claim,
                          reservation=self.slot,headerDaa=90,stateAt=final)
        self.worker = json.dumps(self.event).encode()+b'\n'
        self.start = self.line('read')+self.line('funding_checked')

    def line(self,phase,bucket=None,block=None):
        def option(value):
            return 'None' if value is None else f'Some({value})'
        return (f'[palw-producer] award_source phase={phase} parent={self.parent} claim={self.claim} '
                f'reservation={self.slot} contract=Legacy bucket={option(bucket)} block={option(block)}\n').encode()

    def test_exact_grants_and_reference(self):
        self.assertEqual(len(publication(self.proof,self.ref,self.files)),64)
        for n in self.files:
            for files in ({k:v for k,v in self.files.items() if k!=n},
                          dict(self.files,**{n:b'{}'}),dict(self.files,**{n+'.copy':self.files[n]})):
                with self.subTest(n=n),self.assertRaises(ValueError):
                    publication(self.proof,self.ref,files)
        raw = next(iter(self.files.values()))
        for bad in (raw.replace(b'MOE3SRC1',b'MOE3SRC2'),raw.replace(self.parent.encode(),self.slot.encode()),
                    b'{"parent":"fake",'+raw[1:]):
            with self.assertRaises(ValueError):
                publication(self.proof,self.ref,dict.fromkeys(self.files,bad))
        with self.assertRaises(ValueError):
            publication(self.proof,self.ref[:72]+b'x'+self.ref[73:],self.files)

    def test_reread_is_not_another_draw(self):
        for lost in ('class_lost','network_lost','network_check_error'):
            one = trace(self.proof,self.worker,self.start+self.line(lost,0)+self.start)
            self.assertEqual(one['lastPhasePerRead'],[lost,'funding_checked'])
            self.assertEqual(one['observedDraws'],1)
        self.assertEqual(trace(self.proof,self.worker,b'')['observedDraws'],0)
        self.assertEqual(trace(self.proof,self.worker,self.line('read')+self.line('zero_issuance'))['observedDraws'],0)

    def test_draw_and_submission_are_only_logged_events(self):
        win = self.start+self.line('draw_won',1)
        submit = win+self.line('submitting',1,self.claim)
        for raw,last in [(win,'draw_won'),(submit,'submitting'),(submit+self.line('submitted',1,self.claim),'submitted'),
                         (win+self.line('external_selected',1,self.claim),'external_selected')]:
            row = trace(self.proof,self.worker,raw)
            self.assertEqual(row['lastPhasePerRead'],[last])
            self.assertNotIn('award',row)

    def test_malformed_or_foreign_observation(self):
        loss = self.line('class_lost',0)
        win = self.start+self.line('draw_won',1)
        for raw in (b'[palw-producer] award_source',self.start+loss.strip()+loss,
                    loss,self.line('read')+loss,self.start+loss+loss,self.start+self.line('bad'),
                    self.start+self.line('class_lost'), self.start.replace(b'Legacy',b'Expiry'),
                    self.start.replace(self.claim.encode(),self.slot.encode()),
                    win+self.line('submitting',2,self.claim),win+self.line('submitted',1,self.claim),
                    win+self.line('submitting',1,self.claim)+self.line('submitted',1,self.slot)):
            with self.subTest(phase=raw[-64:]),self.assertRaises(ValueError):
                trace(self.proof,self.worker,raw)

    def test_publication_is_not_optional_or_repeatable(self):
        bad = [b'',self.worker*2]
        for k,v in [('stateAt',self.claim),('headerDaa',91),('claim',self.parent),
                    ('sink',self.claim),('reservation',self.claim)]:
            bad.append(json.dumps(dict(self.event,**{k:v})).encode())
        for row in bad:
            with self.assertRaises(ValueError):
                trace(self.proof,row,self.start)
