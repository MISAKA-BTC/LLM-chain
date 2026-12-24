"""Synthetic RPC and wire fixtures. These never issue a permit or sign."""
from copy import deepcopy
from hashlib import blake2b
from struct import pack
from types import SimpleNamespace
from unittest import TestCase

import testnet12_tb1_trial_edge as edge
import testnet12_tb1_trial_fleet as fleet
from test_testnet12_tb1_trial_fleet import transaction


def key(i):
    return bytes([i])*64


def booked():
    public = bytes(2592)
    payer = blake2b(public, key=b'kaspa-pq-v2/address/mldsa87').digest()
    wire = (b'TB1EBK01'+key(1)+bytes(96)+key(2)+pack('<H',1)+key(3)+pack('<IH',7,1)+bytes(88)
            +pack('<BQBBB',4,9,2,1,3)+payer+pack('<QQQQH',9,14,0,9,1)+public+bytes(4627))
    tx = transaction(1)
    tx['payload'] = wire.hex()
    tx['outputs'][0]['scriptPublicKey'] = '000076c440'+payer.hex()+'88a6'
    tx['verboseData'] = dict(transactionId=fleet.carrier.transaction_hash(tx, identifier=True),
                             hash=fleet.carrier.transaction_hash(tx))
    return tx


class Edge(TestCase):
    def setUp(self):
        self.point = dict(sink=key(1).hex(), blue=20, virtual=14, daa=13)
        self.current = dict(assignment=key(2).hex(), authority=key(4).hex(), generation=2,
                            startBlock=key(5).hex(), stage='AwaitingRoleFreeze')
        cuts = [dict(block=key(i+10).hex(), parent=key(i+9).hex(), blue=3*i+1, daa=i+5) for i in range(5)]
        lane = dict(round=key(19).hex(), phases=cuts)
        self.row = dict(**{k:self.current[k] for k in ('assignment','authority','generation')},
                        point=self.point['sink'], handover=self.current['startBlock'], signingAuthorized=False,
                        stateRoot=key(6).hex(), reservation=key(7).hex(), acceptingChild=key(8).hex(),
                        handoverTransaction=key(9).hex(), rulesId=key(20).hex(), paidFailed=False, role=lane,
                        nextRole=dict(blue=23, daa=14, status='TimingOnly'), jointCandidate=None,
                        paid=dict(exec=deepcopy(lane), panel=dict(lane, round=key(21).hex())))
        self.group = SimpleNamespace(transaction=fleet._transaction, edge_current=self.current, edge_booked=self.current['assignment'],
                                     after=dict(tb1Generation=dict(id=self.row['rulesId'])),
                                     _all=lambda read:[self.row]*8, fleet=lambda synced:self.point)

    def test_booking_parent_and_reserved_spend(self):
        row = fleet._transaction(booked())
        reserved = key(3).hex()+':7'
        self.assertEqual(row['edge']['reserved'], [reserved])
        edge.review(self.group, self.point, {'a':row})
        with self.assertRaises(ValueError):
            edge.review(self.group, dict(self.point, sink=key(24).hex()), {'a':row})
        for pools in ([{'a':row}, {'b':dict(inputs=[reserved])}], [{'b':dict(inputs=[reserved])}, {'a':row}]):
            self.group._all = lambda read:pools+[{}]*6
            with self.assertRaises(ValueError):
                fleet.Fleet._observed(self.group)

    def test_frame_and_payer(self):
        tx = booked()
        for wire in (tx['payload'][:-2], tx['payload']+'00', b'TB1JRD03'.hex()+'00'*64):
            with self.assertRaises(ValueError):
                edge.decode(dict(tx,payload=wire))
        tx['outputs'][0]['scriptPublicKey'] = '0002ac'
        with self.assertRaises(ValueError):
            edge.decode(tx)

    def test_role_guard_with_blue_jumps_and_paid_failure(self):
        self.row.update(paidFailed=True, paid=None)
        self.assertTrue(edge.freeze_required(self.group,self.point))
        self.row['nextRole']['status'] = 'Pending'
        self.assertFalse(edge.freeze_required(self.group,self.point))
        self.row['nextRole']['daa'] += 1
        with self.assertRaises(ValueError):
            edge.freeze_required(self.group,self.point)

    def test_observers_and_holes(self):
        self.group._all = lambda read:[self.row]*7+[dict(self.row, generation=3)]
        with self.assertRaises(ValueError):
            edge.snapshot(self.group,self.point,self.current)
        self.group._all = lambda read:[self.row]*8
        self.row['role']['phases'][2] = None
        with self.assertRaises(ValueError):
            edge.snapshot(self.group,self.point,self.current)

    def test_joint_preview_and_retained_dealers(self):
        digest = key(30).hex()
        payload = b'TB1JRD03'.hex()+digest
        self.row['jointCandidate'] = dict(blue=23, daa=14, commitment=digest)
        row = dict(transactionId='tx', tag='TB1JRD03', edge=edge.decode(dict(payload=payload)))
        edge.review(self.group,self.point,{'tx':row})
        block = dict(header=dict(hash='b', blueScore=23, daaScore=14),
                     verboseData=dict(hash='b', selectedParentHash=self.point['sink']),
                     transactions=[{},dict(verboseData=dict(transactionId='tx'),payload=payload)])
        joint = dict(block='b',parent=self.point['sink'],plan=self.current['assignment'])
        for name,lane in self.row['paid'].items():
            joint[name] = dict(round=lane['round'],cut=lane['phases'][4]['block'],holderMasks=[7,14,15,0],
                               ends=[[digest,lane['phases'][3]['block']]]*3+[None])
        edge.check_joint(self.group.edge_joint,block,joint,self.current,'tx')
        joint['panel']['holderMasks'][1] = 3
        with self.assertRaises(ValueError):
            edge.check_joint(self.group.edge_joint,block,joint,self.current,'tx')
        row['edge']['commitment'] = key(31).hex()
        with self.assertRaises(ValueError):
            edge.review(self.group,self.point,{'tx':row})

    def test_sponsor_binding_and_repeat_observation(self):
        row = fleet._transaction(booked())
        data = row['edge']
        permit = dict(assignment=self.current['assignment'], parent=self.point['sink'],
                      inputs=row['inputs']+data['reserved'], payer=data['payer'], seat=data['seat'])
        for change in [dict(inputs=permit['inputs'][::-1]), dict(payer='ff'*64), dict(seat=9)]:
            self.group.edge_expected = dict(permit, **change)
            with self.assertRaises(ValueError):
                edge.review(self.group, self.point, {'a':row})
            self.assertNotIn('signedHash', self.group.edge_expected)
        self.group.edge_expected = permit
        edge.review(self.group, self.point, {'a':row})
        for field in ('signedHash','transactionId'):
            with self.assertRaises(ValueError):
                edge.review(self.group, self.point, {'a':dict(row, **{field:'ff'*64})})
