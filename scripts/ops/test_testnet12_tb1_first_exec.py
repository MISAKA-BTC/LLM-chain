from copy import deepcopy
from hashlib import sha256
from unittest import TestCase
from testnet12_tb1_first_exec import observe, generation_bytes, EXEC_PRICE


class PrivateFirstExec(TestCase):
    def setUp(self):
        genesis = 'aa'*64
        rules = dict(genesis=genesis, activation_daa=141, receipt_calendar=True,
                     restart={'from': 1}, edge_commitments=['01'*64,'02'*64,'03'*64], follow_plan='test')
        generation = dict(rules=rules,firstExecV4Daa=142)
        generation['inputSha256'] = sha256(generation_bytes(generation)).hexdigest()
        self.native = dict(network='devnet-1', genesis=genesis, shortCourtProfile=False,
                           build=dict(privateIntegrationClock=True,privateIntegrationConfig=True),
                           tb1Generation=generation)
        self.point = dict(daa=142,sink='bb'*64,virtual=143)
        self.pool = dict(epoch=0, models=[],count=0,planned=[],truncated=False,
                         standbySompi=EXEC_PRICE, refundedSompi=0, ordinaryAccruedSompi=100,deductedSompi=EXEC_PRICE)
        self.reply = dict(kind='palwModelAllocation',nowDaa=143,tipBlock='bb'*64,engine=True,truncated=False,
                          epoch=dict(index=0,accruedSompi=EXEC_PRICE+100),firstExecPool=self.pool,
                          allocationRollPending=False,models=[],modelCount=0)

    def read(self):
        return observe(self.native, self.point, [self.reply]*4)

    def test_clock_is_selected_not_virtual(self):
        self.assertTrue(self.read()['active'])
        self.point.update(daa=141,virtual=142)
        self.reply.update(nowDaa=142)
        with self.assertRaises(ValueError):
            self.read()
        del self.reply['firstExecPool']
        self.assertFalse(self.read()['active'])

    def test_no_missing_pool_or_double_credit(self):
        self.pool['ordinaryAccruedSompi'] += 1
        with self.assertRaises(ValueError):
            self.read()
        del self.reply['firstExecPool']
        with self.assertRaises(ValueError):
            self.read()

    def test_one_other_chain(self):
        other = deepcopy(self.reply)
        other['tipBlock'] = '33'*64
        with self.assertRaises(ValueError):
            observe(self.native, self.point, [self.reply]*3+[other])

    def test_model_and_joint_ready_are_separate(self):
        model = '33'*64
        row = dict(model=model,status='waitingForJointReady',budgetReady=False,rewardSompi=EXEC_PRICE,
                   fundedSompi=EXEC_PRICE,expiresExclusiveEpoch=None,requiresSignedQuoteAndServiceChecks=True)
        self.pool.update(count=1,standbySompi=0,models=[row])
        read = lambda: observe(self.native,self.point,[self.reply]*8,model=model)
        self.assertFalse(read()['budgetReady'])
        row.update(status='reserved',budgetReady=True,expiresExclusiveEpoch=2)
        result=read()
        self.assertTrue(result['budgetReady'])
        self.assertFalse(result['signingAuthorized'])
        self.pool['planned']=[dict(model=model)]
        with self.assertRaises(ValueError):
            read()

    def test_selected_pre_vote_plan_is_not_a_grant(self):
        from testnet12_tb1_first_exec import observe_proposal
        model, anchor = '33'*64, '44'*64
        row = dict(model=model,anchor=anchor,deadlineExclusiveDaa=155,fundedSompi=0)
        self.pool.update(planned=[row])
        def read():
            return observe_proposal(self.native,self.point,[self.reply]*8,model=model,anchor=anchor,deadline=155)
        result=read()
        self.assertEqual(result['status'],'planned')
        self.assertFalse(result['signingAuthorized'] or result['budgetReady'])
        for bad in ([],[row,row],[dict(row,anchor='11'*64)],[dict(row,deadlineExclusiveDaa=154)],
                    [dict(row,model='12'*64)],[dict(row,fundedSompi=EXEC_PRICE+1)]):
            self.pool.update(planned=bad)
            with self.assertRaises(ValueError):
                read()

    def test_first_grant_consistent_across_all_rows(self):
        model = '33'*64
        row = dict(model=model, status='reserved', budgetReady=True, rewardSompi=EXEC_PRICE,
                   fundedSompi=EXEC_PRICE, expiresExclusiveEpoch=2, requiresSignedQuoteAndServiceChecks=True)
        grant = {k:v for k,v in row.items() if k != 'model'}
        self.pool.update(count=1, standbySompi=0, models=[row])
        self.reply.update(modelCount=1,models=[dict(model=model,firstExec=grant)])
        def read():
            return observe(self.native,self.point,[self.reply]*8,model=model)
        self.assertTrue(read()['budgetReady'])
        for change in [dict(firstExec=None),dict(firstExec=dict(grant,budgetReady=False))]:
            self.reply['models'] = [dict(model=model,**change)]
            with self.subTest(change=change), self.assertRaises(ValueError):
                read()
        self.reply.update(models=[],modelCount=0)
        for change in [dict(expiresExclusiveEpoch=1),dict(expiresExclusiveEpoch=True)]:
            self.pool.update(models=[dict(row,**change)])
            with self.subTest(change=change), self.assertRaises(ValueError):
                read()
        self.pool.update(models=[row])
        self.reply['allocationRollPending']=0
        with self.assertRaises(ValueError):
            read()

    def test_pending_conflicting_anchor_and_other_opening(self):
        from testnet12_tb1_first_exec import observe_proposal
        model, anchor = '33'*64, '44'*64
        plan = dict(model=model, anchor=anchor, deadlineExclusiveDaa=155, fundedSompi=0)
        def read():
            return observe_proposal(self.native,self.point,[self.reply]*8,model=model,anchor=anchor,deadline=155)
        for second in [dict(plan,model='55'*64),dict(plan,model='55'*64,anchor='66'*64,fundedSompi=True)]:
            self.pool.update(planned=[plan,second])
            with self.subTest(second=second), self.assertRaises(ValueError):
                read()

    def test_first_pool_rejects_unaccounted_epoch_zero_funds(self):
        self.pool.update(planned=[dict(model='33'*64,anchor='44'*64,deadlineExclusiveDaa=155,fundedSompi=EXEC_PRICE)])
        from testnet12_tb1_first_exec import observe_proposal
        with self.assertRaises(ValueError):
            observe_proposal(self.native,self.point,[self.reply]*8,model='33'*64,anchor='44'*64,deadline=155)

    def test_prior_epoch_carry_is_not_a_current_epoch_debit(self):
        model = '33'*64
        self.point.update(daa=732,virtual=732)
        self.reply.update(nowDaa=733,epoch=dict(index=1,accruedSompi=100))
        grant = dict(model=model, status='reserved', budgetReady=True, rewardSompi=EXEC_PRICE,
                     fundedSompi=EXEC_PRICE, expiresExclusiveEpoch=2, requiresSignedQuoteAndServiceChecks=True)
        self.pool.update(epoch=1,deductedSompi=0,standbySompi=0,count=1,models=[grant])
        def read():
            return observe(self.native,self.point,[self.reply]*8,model=model)
        self.assertTrue(read()['budgetReady'])
        self.point.update(daa=1451,virtual=1451)
        self.reply.update(nowDaa=1452)
        with self.assertRaises(ValueError):
            read()
        self.reply.update(allocationRollPending=True)
        grant.update(budgetReady=False)
        with self.assertRaises(ValueError):
            read()
        self.point.update(daa=1452,virtual=1452)
        self.reply.update(nowDaa=1453,epoch=dict(index=2,accruedSompi=100),allocationRollPending=False)
        self.pool.update(epoch=2)
        grant.update(budgetReady=True)
        with self.assertRaises(ValueError):
            read()
