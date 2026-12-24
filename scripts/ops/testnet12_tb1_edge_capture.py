"""Read-only, eight-peer input for confirmed.review. Reuse only an identical selected prefix."""
from pathlib import Path
from copy import deepcopy
import testnet12_tb1_edge_confirmed as gate
from testnet12_tb1_ledger_capture import read_prefix
from testnet12_tb1_trial_fleet import Fleet

need=gate.require
pin=gate.f.pin

def endpoint(peer):
    return dict(status=peer.call('getPalwNodeStatus',{}),info=peer.call('getInfo',{}),
                dag=peer.call('getBlockDagInfo',{}),links=peer.call('getConnectedPeerInfo',{}))

def join(previous, more):
    if previous is None:
        return more
    # The old tip now has children. Its committed block and signed transactions
    # must agree. Replace only after an independent native body check by read_prefix.
    old,new=previous['blocks'][-1],more['blocks'][0]
    need(old['header']==new['header'] and old['verboseData']['transactionIds']==new['verboseData']['transactionIds']
         and old['transactions']==new['transactions'],'changed prefix boundary')
    return dict(blocks=previous['blocks'][:-1]+more['blocks'],
                acceptedTransactionIds=previous['acceptedTransactionIds']+more['acceptedTransactionIds'])

class Capture:
    def __init__(self,fleet,setup,model_rows,worker_rows,owners,expected_pin):
        need(type(fleet) is Fleet and list(fleet.epochs)==[0]*8 and len(set(fleet.ids))==8
             and len(fleet.peers)==len(set(map(id,fleet.peers)))==8,'wrong private fleet')
        self.fleet=fleet
        self.args=deepcopy((setup,list(fleet.ids),model_rows,worker_rows,owners))
        self.plan=gate.prepare(*self.args)
        self.expected=expected_pin
        self.native=deepcopy(setup['plan']['installed'])
        need(self.native==fleet.after and self.native['network']=='devnet-1'
             and self.native['build']['sourceCommit']==gate.COMMIT
             and pin(self.plan)==expected_pin,'unreviewed private plan')
        self.start=setup['opening']['point']['sink']
        self.history=None
        self.failed=False
        self.index={id(peer):i for i,peer in enumerate(fleet.peers)}

    def _one(self,peer,point,query):
        i=self.index[id(peer)]
        expected=(point['sink'],point['virtual'],'0')
        before=endpoint(peer)
        need(gate._cut(self.plan,i,before)==expected,'unconfirmed opening cut')
        cursor=self.start if self.history is None else self.history['blocks'][-1]['header']['hash']
        if cursor==point['sink']:
            history=self.history
        else:
            who,delta=read_prefix(peer,self.native,cursor,point['sink'])
            need(who==self.plan['peers'][i],'replaced reader')
            history=join(self.history,delta)
        need(history is not None and history['blocks'][-1]['header']['hash']==point['sink'],'missing history')
        utxos=peer.call('getUtxosByAddresses',dict(addresses=query['addresses']))
        locks=peer.call('getPalwProducerFacts',dict(classId='',bondTransactionId='',bondIndex=0,withBond=False))
        pool=peer.call('getMempoolEntries',dict(includeOrphanPool=True,filterTransactionPool=False))
        reads=peer.call('getPalwAcceptanceReads',dict(reserveBlocks=[],outpoints=query['outpoints']))
        need(reads['available'] is True and reads['sink']==point['sink'] and reads['virtualDaa']==point['virtual']
             and [r['outpoint'] for r in reads['outpoints']]==query['outpoints'],'detached or missing outputs')
        stakes={k:peer.call('getStakeBond',dict(bondOutpoint=k)) for k in query['outpoints']}
        after=endpoint(peer)
        need(gate._cut(self.plan,i,after)==expected,'observer changed')
        return dict(before=before,after=after,history=history,utxos=utxos,locks=locks,mempool=pool,reads=reads,stakes=stakes)

    def review(self,point,*,records,inventory,sealed,holder_originals,reservations,reservation_pin,quote=None):
        need(not self.failed,'capture sealed')
        self.failed=True
        f=self.fleet
        need(point==f.fleet(synced=True) and f.after==self.native and pin(self.plan)==self.expected
             and self.plan['peers']==list(f.ids) and list(f.epochs)==[0]*8 and point['blue']>=self.args[0]['ready']['blue'],
             'changed funding snapshot')
        query=gate.queries(self.args[0],self.plan,records)
        need(0<len(query['outpoints'])==len(set(query['outpoints']))<=50,'invalid paid subset')
        captures=f._all(lambda peer:self._one(peer,point,query))
        need(len(captures)==8 and point==f.fleet(synced=True),'incomplete read or selected tip changed')
        report=gate.review(*self.args,plan_pin=self.expected,records=records,inventory=inventory,sealed=sealed,
             holder_originals=holder_originals,reservations=reservations,reservation_pin=reservation_pin,
             captures=captures,quote=quote)
        need(point==f.fleet(synced=True) and f.after==self.native and list(f.epochs)==[0]*8,'changed after replay')
        if report['status']!='RECONCILE_ONLY':
            self.history=deepcopy(captures[0]['history'])
            self.failed=False
        return report
