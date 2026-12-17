#!/usr/bin/env python3
"""Offline replay of exact saved native RPC bytes through full pool_state.

Only WsRpc transport is replaced. Production pool_state, need, core, encode and
transaction-ID validation execute unchanged. No live RPC, CLI or signing.
"""
from __future__ import annotations
import argparse
import copy
import hashlib
import importlib.util
import json
from pathlib import Path

READBACK_SHA='07275da928345d49d0cc8d81ed9b51cdc9b8ead78f70ec341cc890c0b91e1ef1'
WIRE_SHA='034973a4746a5b2e4672f1edb3afd3cad2671af0a9463f26ffe91bc85096554d'
TXID='9d1bda55d141623f2459facbceb0aae2016f911c14e3958c14d75ddaefc0d7e4ca03e811ee3b5ed818e97cfe54cc1c2d6aa94fefb398e9ab8dbae4ae0a74b857'
PACERS=('advance_same_claim_workers_locks_v7.py','advance_same_claim_workers_future_v3.py',
        'advance_same_claim_workers_gc2_v2.py')

def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()

def module(path,name):
    spec=importlib.util.spec_from_file_location(name,path)
    value=importlib.util.module_from_spec(spec)
    spec.loader.exec_module(value)
    return value

class Peer:
    def __init__(self,audit,node):
        self.audit=audit
        self.node=node
        self.closed=False
        self.dags=0
    def close(self):
        assert not self.closed
        self.closed=True
        self.audit.closes.append(self.node)

class RecordedTransport:
    def __init__(self,records):
        self.records=copy.deepcopy(records)
        self.calls=[]
        self.closes=[]
    def WsRpc(self,*,port,timeout):
        assert 38120<=port<=38123 and timeout==90
        return Peer(self,port-38119)
    def request(self,peer,method,args=None):
        assert not peer.closed
        self.calls.append({'node':peer.node,'method':method,'args':copy.deepcopy(args)})
        record=self.records[peer.node-1]
        if method=='getBlockDagInfo':
            assert args is None and peer.dags<2
            key='before' if peer.dags==0 else 'after'
            peer.dags+=1
            return copy.deepcopy(record[key])
        assert method=='getMempoolEntries'
        assert args=={'includeOrphanPool':True,'filterTransactionPool':False}
        return copy.deepcopy(record['pool'])

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--source-dir',type=Path,required=True)
    parser.add_argument('--original-dir',type=Path,required=True)
    parser.add_argument('--fixtures',type=Path,required=True)
    parser.add_argument('--wire',type=Path,required=True)
    parser.add_argument('--out',type=Path,required=True)
    args=parser.parse_args()
    source=args.source_dir
    cases=[]
    def passed(label):
        cases.append({'case':label,'status':'PASS'})
    assert sha(args.fixtures/'readback.json')==READBACK_SHA
    readback=json.loads((args.fixtures/'readback.json').read_bytes())
    records=[]
    for row in readback['nodes']:
        path=args.fixtures/Path(row['record']['path']).name
        assert sha(path)==row['record']['sha256']
        record=json.loads(path.read_bytes())
        assert record['node']==row['node'] and record['before']==record['after']
        assert record['before']['sink']==row['sink']
        entries=record['pool']['mempoolEntries']
        assert len(entries)==1 and set(entries[0])=={'fee','transaction','is_orphan'}
        assert entries[0]['is_orphan'] is False and type(entries[0]['fee']) is int and entries[0]['fee']==250000
        assert entries[0]['transaction']['verboseData']['transactionId']==TXID
        records.append(record)
    assert [r['node'] for r in records]==[1,2,3,4]
    passed('exact-four-native-records-readback-hashes-and-held-source')
    assert sha(args.wire)==WIRE_SHA
    wire=module(args.wire,'review_exact_native_wire')
    actual=records[0]['pool']['mempoolEntries'][0]['transaction']
    core=wire.core(actual)
    encoded=wire.encode(core)
    assert core['id']==wire.transaction_id(core)==TXID
    passed('actual-native-body-real-core-encoder-and-cached-id')

    changes=json.loads((source/'mechanical-changes.json').read_bytes())
    files={}
    for change in changes:
        old=source/change['old']
        if not old.exists():old=args.original_dir/change['old']
        new=source/change['new']
        assert sha(old)==change['oldSha256'] and sha(new)==change['newSha256']
        expected=old.read_text()
        for replacement in change['replacements']:
            assert expected.count(replacement['before'])==1
            expected=expected.replace(replacement['before'],replacement['after'])
        assert new.read_text()==expected
        files[new.name]=sha(new)
        passed('exact-only-documented-replacement:'+new.name)
    old=module(source/'advance_same_claim_workers_locks_v6.py','review_original_v6_pool')
    try:
        old.pool_state({'audit':RecordedTransport(records)},wire)
    except KeyError as error:
        assert error.args==('isOrphan',)
    else:
        raise AssertionError('original v6 no longer reproduces actual failure')
    passed('original-v6-reproduces-isOrphan-KeyError-before-an-edge')

    def mutation(label,fn):
        value=copy.deepcopy(records)
        fn(value)
        return label,value
    def field(name,value):
        return lambda rs:rs[0]['pool']['mempoolEntries'][0].__setitem__(name,value)
    def remove(name):
        return lambda rs:rs[0]['pool']['mempoolEntries'][0].pop(name)
    def camel_only(rs):
        entry=rs[0]['pool']['mempoolEntries'][0]
        entry.pop('is_orphan')
        entry['isOrphan']=False
    def orphan_on_fourth(rs):
        rs[3]['pool']['mempoolEntries'][0]['is_orphan']=True
    def duplicate(rs):
        rs[0]['pool']['mempoolEntries'].append(copy.deepcopy(rs[0]['pool']['mempoolEntries'][0]))
    def changed_body(rs):
        rs[0]['pool']['mempoolEntries'][0]['transaction']['outputs'][0]['value']+=1
    def no_id(rs):
        rs[0]['pool']['mempoolEntries'][0]['transaction']['verboseData'].pop('transactionId')
    def no_mass(rs):
        rs[0]['pool']['mempoolEntries'][0]['transaction'].pop('mass')
    def source_drift(rs):
        rs[0]['after']['virtualDaaScore']+=1
    def peer_fee(rs):
        rs[3]['pool']['mempoolEntries'][0]['fee']+=1
    def peer_source(rs):
        for key in ('before','after'):rs[3][key]['sink']='00'*64
    def peer_daa(rs):
        for key in ('before','after'):rs[3][key]['virtualDaaScore']+=1
    negative=[
        mutation('native-orphan-true',field('is_orphan',True)),
        mutation('native-orphan-fourth-peer',orphan_on_fourth),
        mutation('native-orphan-missing',remove('is_orphan')),
        mutation('camelCase-only-is-not-native-proof',camel_only),
        mutation('orphan-integer-zero-is-not-False',field('is_orphan',0)),
        mutation('orphan-null-is-not-False',field('is_orphan',None)),
        mutation('orphan-string-is-not-False',field('is_orphan','false')),
        mutation('fee-negative',field('fee',-1)),
        mutation('fee-bool',field('fee',False)),
        mutation('fee-float',field('fee',250000.0)),
        mutation('fee-string',field('fee','250000')),
        mutation('fee-missing',remove('fee')),
        mutation('duplicate-native-transaction',duplicate),
        mutation('altered-body-retained-id',changed_body),
        mutation('missing-native-transaction-id',no_id),
        mutation('missing-native-mass-field',no_mass),
        mutation('source-moves-during-peer-read',source_drift),
        mutation('four-peer-fee-disagreement',peer_fee),
        mutation('four-peer-source-disagreement',peer_source),
        mutation('four-peer-virtual-daa-disagreement',peer_daa),
    ]
    actual_results=[]
    for ordinal,name in enumerate(PACERS):
        helper=module(source/name,'review_new_native_pool_'+str(ordinal))
        audit=RecordedTransport(records)
        result=helper.pool_state({'audit':audit},wire)
        assert result=={'sink':records[0]['before']['sink'],'virtualDaa':records[0]['before']['virtualDaaScore'],
                        'pool':{TXID:{'transaction':core,'fee':250000}}}
        assert len(audit.calls)==12 and audit.closes==[1,2,3,4]
        assert wire.encode(result['pool'][TXID]['transaction'])==encoded
        actual_results.append({'helper':name,'sha256':sha(source/name),'requestCount':len(audit.calls),
                               'closedPeers':audit.closes,'transactionId':TXID,'encodedBodySha256':hashlib.sha256(encoded).hexdigest()})
        passed('full-pool-state-actual-four-records:'+name)
        for label,rows in negative:
            try:
                helper.pool_state({'audit':RecordedTransport(rows)},wire)
            except (RuntimeError,KeyError,ValueError,TypeError):
                passed(label+':'+name)
            else:
                raise AssertionError(name+' accepted '+label)
        empty=copy.deepcopy(records)
        for row in empty:row['pool']['mempoolEntries']=[]
        result=helper.pool_state({'audit':RecordedTransport(empty)},wire)
        assert result['pool']=={} and result['sink']==records[0]['before']['sink']
        passed('unchanged-four-peer-empty-pool:'+name)
    assert all(sha(source/name)==digest for name,digest in files.items())
    report={'schema':'same-claim-native-mempool-shape-offline-review-v1','status':'PASS','passed':len(cases),'cases':cases,
            'helper':{'path':str(Path(__file__).resolve()),'sha256':sha(Path(__file__))},'sourceFiles':files,
            'readbackSha256':READBACK_SHA,'fixtureFiles':{Path(r['record']['path']).name:r['record']['sha256'] for r in readback['nodes']},
            'wireSha256':WIRE_SHA,'actualFullPoolReplays':actual_results,'onlyTransportFaked':True,
            'sourceBytesUnchangedAfterRun':True,'nativeRPC':0,'nativeCLI':0,'signatures':0,'submissions':0,'clockWrites':0,'fleetChanges':0,
            'livePacingVerified':False}
    assert not args.out.exists()
    args.out.write_text(json.dumps(report,indent=2,sort_keys=True)+'\n')
    print(json.dumps({'status':'PASS','passed':len(cases),'report':str(args.out),'sha256':sha(args.out)}))

if __name__=='__main__':
    main()
