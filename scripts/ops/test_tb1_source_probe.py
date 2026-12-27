from copy import deepcopy
from hashlib import sha3_512
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/'drills'))
from testnet12_tb1_source_probe import job_reference, inspect_template


class FundingTemplate(unittest.TestCase):
    def setUp(self):
        genesis, claim, close, original, replay, final, sink, reservation = (f'{n:0128x}' for n in range(1,9))
        stages = dict(EXEC=dict(parent=close), Original=dict(parent=original), G14=dict(parent=replay), Final=dict(parent=final))
        self.proof = dict(genesis=genesis, claim=claim, reservation=reservation, acceptingBlock=sink, accepted=stages)
        self.tip = dict(sink=sink, daa=289, virtual=290, blue=580, parent=final)
        self.ref = b'MOE2REF1'+bytes.fromhex(claim+'ae'*32+close+'00'*8+reservation)
        context = b'MOE2REF2'+self.ref[8:]+b'context'
        self.bodies = {k: dict(header=dict(hash=k), transactions=[{}, dict(payload=p.hex())])
                       for k, p in ((original, context), (replay, self.ref), (final, self.ref))}
        wire = bytes.fromhex(genesis)+self.ref
        program = sha3_512(b'MISAKA/private/MOE3/PQ-source/v1'+wire).hexdigest()
        score = (581).to_bytes(8, 'little')
        self.payload = score.hex()+(1000).to_bytes(8, 'little').hex()+'00004576c440'+program+'88a6'
        tx = dict(inputs=[], subnetworkId='01'+'00'*19, payload=self.payload)
        h = dict(parentsByLevel=[[sink]], daaScore=290, blueScore=581)
        self.reply = dict(claim=claim, originalBlock=original, sink=sink,
                          producerRequest=dict(parent=sink, extraData='MOE3SRC1'+wire.hex()),
                          template=dict(isSynced=True, block=dict(header=h, transactions=[tx])))

    def test_template_only(self):
        self.assertEqual(job_reference(self.proof, self.bodies), self.ref)
        result = inspect_template(self.reply, self.proof, self.tip, self.ref)
        self.assertEqual(result['subsidySompi'], 1000)
        for key in ('requestPublished', 'awardVerified', 'settlementVerified'):
            self.assertIs(result[key], False)

    def test_wrong_edge_or_contract(self):
        for path, value in [
                (('sink',), self.tip['parent']), (('claim',), self.tip['sink']),
                (('originalBlock',), self.tip['parent']),
                (('producerRequest','parent'), self.tip['parent']),
                (('producerRequest','extraData'), 'MOE3SRC2'+self.reply['producerRequest']['extraData'][8:]),
                (('template','isSynced'), 1),
                (('template','block','header','parentsByLevel'), [[self.tip['sink'], self.tip['parent']]]),
                (('template','block','header','daaScore'), 289),
                (('template','block','header','blueScore'), 580),
                (('template','block','transactions',0,'inputs'), [{}]),
                (('template','block','transactions',0,'subnetworkId'), '00'*20),
                (('template','block','transactions',0,'payload'), self.payload[:-2]),
                (('template','block','transactions',0,'payload'), self.payload[:16]+'00'*8+self.payload[32:]),
                (('template','block','transactions',0,'payload'), self.payload[:-2]+'a7')]:
            with self.subTest(path=path):
                reply = deepcopy(self.reply)
                item = reply
                for k in path[:-1]:
                    item = item[k]
                item[path[-1]] = value
                with self.assertRaises(ValueError):
                    inspect_template(reply, self.proof, self.tip, self.ref)

    def test_different_attempt_even_for_same_claim(self):
        for name in ('Original', 'G14', 'Final'):
            bodies = deepcopy(self.bodies)
            tx = bodies[self.proof['accepted'][name]['parent']]['transactions'][1]
            tx['payload'] = tx['payload'][:144]+'af'+tx['payload'][146:]
            with self.assertRaises(ValueError):
                job_reference(self.proof, bodies)

    def test_identical_nonzero_slot_across_all_three_stages(self):
        for body in self.bodies.values():
            tx = body['transactions'][1]
            tx['payload'] = tx['payload'][:336]+'01'+tx['payload'][338:]
        with self.assertRaises(ValueError):
            job_reference(self.proof, self.bodies)

    def test_duplicate_reference(self):
        stage = self.bodies[self.tip['parent']]['transactions']
        stage.append(stage[-1])
        with self.assertRaises(ValueError):
            job_reference(self.proof, self.bodies)
