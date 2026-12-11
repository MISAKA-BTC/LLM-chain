import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import testnet12_lifecycle_preflight as preflight


class Lifecycle(unittest.TestCase):
    def test_four_peer_cut_retries_only_whole_observations_on_branch_race(self):
        import threading
        from unittest.mock import patch
        tip1,tip2,root,parent=(str(i)*128 for i in range(1,5))
        barrier=threading.Barrier(4,timeout=3)
        class Peer:
            def __init__(self,index):
                self.index=index
                self.attempt=0
                self.lock=threading.Lock()

            def call(self,name,params=None):
                # A single connection must never receive overlapping calls.
                if not self.lock.acquire(False):
                    raise AssertionError('concurrent calls on a single connection')
                try:
                    tip=tip1 if self.attempt==1 and self.index==0 else tip2
                    if name=='getBlockDagInfo':
                        barrier.wait()
                        return dict(sink=tip,virtualDaaScore=10)
                    if name=='getPalwStateCarriage':
                        return dict(available=True,offset=0,totalBytes=3,header={'hash':tip},
                                    parentHeader={'hash':parent},stateRoot=root)
                    raise AssertionError(name)
                finally:
                    self.lock.release()
        peers=[Peer(i) for i in range(4)]
        candidate=dict(genesis='g',params='p',schedule='s')
        def attempt(checks):
            for peer in peers:
                peer.attempt+=1
            checks.check('before','ledger',lambda:peers[0].attempt)
            checks.check('cut','ledger',lambda:preflight.selected(peers,candidate,11))
        with patch.object(preflight,'identity',side_effect=lambda p:dict(candidate,peer=str(p.index),importEpoch=1)), \
             patch.object(preflight,'selected_header',side_effect=lambda p,t:dict(block=t,parent=parent)):
            rows,n=preflight.retry_cut(attempt,3)
            self.assertEqual(n,2)
            self.assertEqual(rows[0]['evidence'],2)
            self.assertEqual(rows[1]['evidence']['checkpoint']['block'],tip2)
            rows,n=preflight.retry_cut(lambda c:c.check('cut','ledger',lambda:preflight.selected(peers,candidate,10)),3)
            self.assertEqual(n,1)
            self.assertEqual(rows[0]['status'],'blocked')

    def test_exhausted_cut_discards_passes_and_persistent_errors_do_not_retry(self):
        def race(checks):
            checks.check('old-view','ledger',lambda:'stale')
            checks.check('tip','ledger',lambda:preflight.same_cut(False,'cut moved'))
        rows,n=preflight.retry_cut(race,3)
        self.assertEqual(n,3)
        self.assertTrue(all(r['status']=='blocked' and 'evidence' not in r for r in rows))
        rows,n=preflight.retry_cut(lambda c:c.check('contract','ledger',lambda:preflight.require(False,'wrong scope')),3)
        self.assertEqual(n,1)

    def test_negative_stock_cannot_offset_existing_reservations(self):
        row = dict(job=0, status='selected-state-lower-bound', selectedCapacityVerified=False,
                   currentNativeAdmissionStillRequired=True, minimum={'stockBytes':5}, stockLimitBytes=10,
                   unassignedBytes='-8', assignedBytes='12')
        capacity = dict(profile='ordinary-paid', stateParent='p', stateRoot='s', status='future-demands-pending',
                        refusal=None, fullSeriesAdmissionProven=False, fixedInputBoundsComplete=True,
                        currentNativeAdmissionStillRequired=True, runtimeRecheck='ordinary-exec-registration-before-signing',
                        reservationsCreated=0, signatures=0, jobs=[row])
        with self.assertRaisesRegex(ValueError, 'invalid native stock counter'):
            preflight.check_capacity(capacity, dict(parent='p', parentStateRoot='s'), 1)

    def test_receipt_alias_across_generations_is_rejected(self):
        with tempfile.TemporaryDirectory() as t:
            root=Path(t)
            for i,role in enumerate(('worker','holder','successor-holder')):
                data=dict(genesis='g',nodes=[0,1,2,3],outputs=[dict(label=role,address='a',amountSompi=5,
                         transactionId='01'*64,index=min(i,1))])
                (root/f'{role}-fee-outputs-confirmed.json').write_text(json.dumps(data))
            with self.assertRaisesRegex(ValueError,'duplicate outpoint'):
                preflight.inventory(root,{'genesis':'g'})

    def test_shared_capacity_pending_refused_and_different_parent_fail_closed(self):
        cut=dict(parent='p',parentStateRoot='s')
        quote=dict(stateParent='p',stateRoot='s',reservationsCreated=0,signatures=0,
                   jobs=[dict(job=i,status='exact-current-native-demand') for i in (0,1)],
                   refusal=None,status='exact-prospective-set-fits',fullSeriesAdmissionProven=True,
                   unresolvedJobs=0,prospectivePhases=[1],currentNativeAdmissionStillRequired=True,
                   requestedBytes=20,limitBytes=25,unassignedBytes='2',assignedBytes='3')
        self.assertEqual(preflight.check_capacity(quote,cut,2)['requestedBytes'],20)
        for changes in ({'requestedBytes':21},{'stateParent':'moved'},{'unresolvedJobs':1},
                        {'status':'future-demands-pending'}, {'refusal':'full'},{'jobs':quote['jobs'][:1]}):
            with self.subTest(changes=changes),self.assertRaises(ValueError):
                preflight.check_capacity(dict(quote,**changes),cut,2)
        with self.assertRaises(ValueError):
            preflight.check_capacity(None,cut,2)

    def test_future_native_recheck_is_conditional_without_reserving_or_promising_seats(self):
        cut=dict(parent='p',parentStateRoot='s')
        future=dict(job=1,status='awaiting-native-election',minimum={
            'stockBytes':8,'service':dict(compute_mass=3,transient_mass=5,verification_units=4)})
        data=dict(stateParent='p',stateRoot='s',reservationsCreated=0,signatures=0,requestedBytes=13,
                  limitBytes=20,assignedBytes='5',unassignedBytes='2',refusal=None,unresolvedJobs=1,
                  jobs=[dict(job=0,status='exact-current-native-demand',quote={'status':'native-unsigned-admission-quote'}),future],
                  runtimeRecheck='ordinary-exec-registration-before-signing',fixedInputBoundsComplete=True,
                  fullSeriesAdmissionProven=False,currentNativeAdmissionStillRequired=True,status='future-demands-pending')
        report=preflight.Checks()
        out=report.check('aggregate-service-mass-verification-and-stock','ledger',lambda:preflight.check_capacity(data,cut,2))
        self.assertEqual(report.rows[0]['status'],'conditional')
        self.assertFalse(out['fullSeriesAdmissionProven'])
        for change in ({'fixedInputBoundsComplete':False},{'runtimeRecheck':'manual'},{'requestedBytes':14},
                       {'fullSeriesAdmissionProven':True},{'jobs':[data['jobs'][0],dict(job=1,status='waiting')]}):
            with self.subTest(change=change),self.assertRaises((ValueError,KeyError)):
                preflight.check_capacity(dict(data,**change),cut,2)

    def test_native_quote_refuses_a_shared_payer_source_or_stale_cut(self):
        cut=dict(block='b',parent='p',parentStateRoot='root',genesis='g')
        def job(n):
            fee=dict(outpoint=dict(transactionId='23'*64,index=n),coinSelection='exact-authorized-input',
                     inputSompi=500,maximumFeeSompi=5)
            return dict(job=n,slot=n,assignment='a',funding=[fee])
        value=dict(outcome='finite_series_unsigned_preflight',genesis='g',sink='b',stateParent='p',
                   signatures=0,privateKeyReads=0,submitted=False,jobs=[job(0),job(1)],capacity=dict(stateRoot='root',stateParent='p'))
        self.assertEqual(len(preflight.quoted_series(value,cut,2)),2)
        with self.assertRaises(ValueError):
            preflight.quoted_series(dict(value,sink='prior'),cut,2)
        value['jobs'][1]['funding']=value['jobs'][0]['funding']
        with self.assertRaisesRegex(ValueError,'alias'):
            preflight.quoted_series(value,cut,2)


def native_ordinary_boundary():
    """Rust's normal serializer feeds its real report to this cross-language boundary."""
    envelope=json.load(sys.stdin)
    capacity=envelope['capacity']
    check=preflight.ordinary_capacity(capacity,envelope['checkpoint'],2)
    if not check['conditional'] or check['fullSeriesAdmissionProven'] or check['reservationsCreated']!=0:
        raise ValueError('native conditional observation was promoted to an actual reservation')
    # Change the selected commitment only on the consumer side; the same serialized
    # native quote must not authorize another branch.
    altered=dict(envelope['checkpoint'],parentStateRoot='stale')
    try:
        preflight.ordinary_capacity(capacity,altered,2)
    except ValueError:
        return
    raise ValueError('ordinary quote accepted a different selected root')


if __name__=='__main__':
    if sys.argv[1:]==['--native-ordinary-boundary']:
        native_ordinary_boundary()
    else:
        unittest.main()
