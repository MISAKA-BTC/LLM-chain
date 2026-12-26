"""Synthetic four-observer split fixtures. No signer or network."""
from copy import deepcopy
from hashlib import blake2b
from unittest import TestCase

from testnet12_selected_carrier import transaction_hash
from testnet12_tb1_edge_float import partition, session_inventory, mandate, GROUPS, ACTIONS, CAP, FLOAT
import testnet12_tb1_isolated_holders as holders


def digest(i):
    return bytes([i]).hex()*64


def script(payer):
    return '000076c440'+payer+'88a6'


def wire(source, outputs, payload=''):
    tx = dict(version=0, lockTime=0, gas=0, payload=payload, mass=100,
              subnetworkId=('4b' if payload else '00')+'00'*19, outputs=outputs,
              inputs=[dict(previousOutpoint=source, signatureScript='12'*7226,sigOpCount=1,sequence=2**64-1)])
    tid = transaction_hash(tx,identifier=True)
    tx['verboseData'] = dict(transactionId=tid,hash=transaction_hash(tx))
    rows = [dict(outpoint=source['transactionId']+':'+str(source['index']),present=False)]
    for i,o in enumerate(outputs):
        rows.append(dict(outpoint=f'{tid}:{i}',present=True,isCoinbase=False,amount=o['value'],
                         scriptVersion=0,scriptHex=o['scriptPublicKey'][4:],blockDaaScore=55))
    read = dict(available=True,sink=digest(40),virtualDaa=60,outpoints=rows)
    return dict(transaction=tx,selected=read['sink'],virtualDaa=60,reads=[deepcopy(read) for _ in range(4)])


def fixture(i, reserve=None):
    src = dict(transactionId=digest(22), index=41+i)
    owner = script(digest(100+i)) if i else script(blake2b(bytes([71])*2592,key=b'kaspa-pq-v2/address/mldsa87').hexdigest())
    origin = dict(outpoint=src,utxoEntry=dict(amount=10**10,scriptPublicKey=owner))
    if i < 4:
        return dict(source=origin,split={})
    value = 10**10-652062
    prior = wire(src,[dict(value=value,scriptPublicKey=owner)],b'TB1KEY02'.hex()+digest(1)+digest(2)+'00'*(33964-136))
    tx = prior.pop('transaction')
    tid = tx['verboseData']['transactionId']
    prior['payment'] = dict(fundingOutpoint=src,assignment=digest(2),feeSompi=652062,transactions=[tx],transactionId=tid)
    groups = GROUPS[i]
    width = 5 if i<6 else 13
    per,extra = divmod(value-CAP-(len(groups)*width+int(reserve is not None))*FLOAT,16)
    outputs = [dict(value=per+(extra if j==0 else 0),scriptPublicKey=owner,verboseData={}) for j in range(16)]
    keys = {}
    for gen in groups:
        key = bytes([gen])*2592
        keys[str(gen)] = key.hex()
        recipient = script(blake2b(key,key=b'kaspa-pq-v2/address/mldsa87').hexdigest())
        outputs.extend(dict(value=FLOAT,scriptPublicKey=recipient,verboseData={}) for _ in range(width))
    if reserve is not None:
        pay = script(blake2b(reserve,key=b'kaspa-pq-v2/address/mldsa87').hexdigest())
        outputs.append(dict(value=FLOAT,scriptPublicKey=pay,verboseData={}))
    split = wire(dict(transactionId=tid,index=0),outputs)
    if reserve is not None:
        split['sourceOwner'] = reserve.hex()
    split.update(bindingChange=prior,edgeSponsorKeys=keys)
    return dict(source=origin,split=split)


class SponsorFloat(TestCase):
    def setUp(self):
        self.rows = {i:fixture(i) for i in range(8)}
        self.installed = dict(network='devnet-1',genesis=digest(21),premineTxid=digest(22),bondCount=8,
            consensusParamsId=digest(44),consensusScheduleId=digest(45),shortCourtProfile=False,
            build=dict(privateIntegrationConfig=True,privateIntegrationClock=True),
            tb1Generation=dict(rules=dict(genesis=digest(21),edge_commitments=['example'],follow_plan=[1])))
        self.payer = dict(actions=ACTIONS,fee_cap=CAP,bytes_per_action=1<<20)

    def inventory(self):
        return session_inventory(self.rows,self.installed,self.payer,6)

    def test_zero_spend_source_policy(self):
        from hashlib import sha256
        from testnet12_tb1_edge_source import policy
        key = bytes([71])*2592
        manifest = b'MSKPDV02'.ljust(holders.BOND_START,b'0')+key
        self.installed['manifestSha256'] = sha256(manifest).hexdigest()
        self.rows[4] = fixture(4,key)
        plan = dict(installed=self.installed,candidates=[dict(row,bond=i) for i,row in self.rows.items()],
                    payer=self.payer,successors=6,virtualDaa=30)
        terms = dict(payer=self.rows[0]['source']['utxoEntry']['scriptPublicKey'][10:-4],
                     genesis=self.installed['genesis'],authorized_sources=[],not_before_daa=1,expires_daa=50)
        result = policy(plan,manifest,terms)
        self.assertEqual(result['original']['index'],26)
        self.assertEqual(result['purpose'],'source_requests_only')
        for field in ('maximum_transactions','maximum_fee_sompi','maximum_total_fee_sompi'):
            self.assertEqual(result[field],0)
        for changed in (dict(terms,expires_daa=30),dict(terms,authorized_sources=[result['original']]),
                        dict(terms,payer=digest(9))):
            with self.assertRaises(ValueError):
                policy(plan,manifest,changed)
        with self.assertRaises(ValueError):
            policy(plan,manifest+b'X',terms)

    def test_disjoint_source(self):
        original = self.inventory()
        self.rows[4] = fixture(4, bytes([71])*2592)
        fresh = self.inventory()
        self.assertEqual(set(fresh), set(original))
        self.assertEqual(sum(len(g['authorized_sources']) for g in fresh.values()),46)
        for i,value in [(4,2),(5,71),(4,0)]:
            self.rows[i] = fixture(i,bytes([value])*2592)
            with self.assertRaises(ValueError):
                self.inventory()
            self.rows[i] = fixture(i)

    def test_six_disjoint_and_bounded(self):
        inventory = self.inventory()
        self.assertEqual([len(inventory[i]['authorized_sources']) for i in range(2,8)], [5,5,5,13,13,5])
        for i in GROUPS:
            item = self.rows[i]
            split = item['split']
            source = holders.before_split(item['source'],dict(initial_assignment=digest(2),not_before_daa=10),split,CAP)
            with self.assertRaises(ValueError):
                holders.split_sources(source,split,CAP)
            roots, per, grants = partition(source,split,self.installed,CAP,ACTIONS)
            self.assertEqual(len(roots),16)
            self.assertGreater(per,CAP*ACTIONS)
            parent = dict(version=1,network=digest(46),genesis=digest(21),consensus_params=digest(44),
                          consensus_schedule=digest(45),payer=digest(100+i),change_recipient=digest(100+i),
                          authorized_sources=roots,service_income=None,maximum_actions=ACTIONS,
                          maximum_fee_per_action_sompi=CAP,maximum_total_fees_sompi=ACTIONS*CAP,
                          maximum_signed_bytes=ACTIONS*(1<<20),not_before_daa=10,expires_daa=100,drain_until_daa=110)
            fees = ACTIONS*CAP
            for g, grant in grants.items():
                addr, policy = mandate(self.installed,parent,split,g,bytes([g])*2592)
                self.assertTrue(addr.startswith('misakadev:'))
                self.assertEqual(grant['authorized_sources'],policy['authorized_sources'])
                self.assertTrue(all(p['index']>=16 for p in policy['authorized_sources']))
                self.assertIsNone(policy['confirmed_change'])
                fees += policy['maximum_total_fees_sompi']
                with self.assertRaises(ValueError):
                    mandate(self.installed,parent,split,g,bytes(2592))
            self.assertLessEqual(fees,535*CAP)

    def test_changed_key_observer_budget_or_witness(self):
        for mutation in (lambda s:s['edgeSponsorKeys'].update({'2':'ed'*2592}),
                         lambda s:s['reads'][2]['outpoints'][18].update(amount=FLOAT-1),
                         lambda s:s['transaction']['inputs'][0].update(signatureScript='67'*7226),
                         lambda s:s['transaction']['outputs'][17].update(value=FLOAT-10),
                         lambda s:s.pop('edgeSponsorKeys')):
            original = self.rows[4]
            self.rows[4] = deepcopy(original)
            mutation(self.rows[4]['split'])
            with self.assertRaises(ValueError):
                self.inventory()
            self.rows[4] = original
        self.payer['actions'] = 535
        with self.assertRaises(ValueError):
            self.inventory()

    def test_failed_recheck_cannot_publish_partial_plan_or_reuse_seed(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory
        from unittest.mock import Mock, patch
        from testnet12_mad2_payments import retained, canonical
        from testnet12_tb1_continuous_setup import FILES, POLICY
        from testnet12_tb1_edge_float import publish
        from testnet12_tb1_edge_booking import sponsor_plan, consistency
        from test_testnet12_tb1_edge_booking import fixture as booking
        inputs = booking()
        inputs['installed']['build']['privateIntegrationClock'] = True
        inputs['funding'][1][0] = consistency(2, 1, 3)
        inputs['paid'][2][1][0] = consistency(0, 2, 3)
        payer = blake2b(bytes(2592),key=b'kaspa-pq-v2/address/mldsa87').hexdigest()
        inputs['policy'].update(payer=payer,change_recipient=payer)
        for item in inputs['coins']:
            item['utxoEntry']['scriptPublicKey'] = script(payer)
        resident = dict(genesis=inputs['installed']['genesis'],payer=digest(9),authorized_sources=[])
        bundle = sponsor_plan(3,resident,**inputs)
        _, _, terms = bundle
        inputs['edge_review'] = object()
        auth = Mock()
        auth.call.side_effect = lambda op,kind,data,wire: (dict(signaturesVerified=kind==POLICY,
            authorityId=digest(50) if kind==POLICY else terms['fee_plan']),wire)
        with TemporaryDirectory() as tmp, patch('testnet12_tb1_edge_booking.sponsor_plan',return_value=bundle), \
             patch('testnet12_tb1_edge_float.sponsor_public',return_value=bytes(2592)):
            root = Path(tmp).resolve()
            holder = root/'holder-4'
            holder.mkdir(mode=0o700)
            retained(holder/FILES[POLICY],canonical(dict(terms=resident)))
            original = root/'tb1-edge-generation-5.seed'
            retained(original,bytes(32))
            inode = original.stat().st_ino
            final = holder/('edge-sponsor-'+inputs['funding'][0])
            args = (root,holder,5,auth,3,canonical(dict(terms=terms)),inputs)
            with self.assertRaises(ValueError):
                publish(*args,lambda:False)
            self.assertFalse(final.exists())
            self.assertFalse(original.exists())
            report = publish(*args,lambda:True)
            self.assertFalse(report['nativeAdmissionConfirmed'])
            self.assertEqual((final/'ready-fee.seed').stat().st_ino,inode)
            self.assertEqual(publish(*args,lambda:False),report)
            (final/FILES[POLICY]).unlink()
            with self.assertRaises(FileNotFoundError):
                publish(*args,lambda:True)
            self.assertFalse((final/FILES[POLICY]).exists())
