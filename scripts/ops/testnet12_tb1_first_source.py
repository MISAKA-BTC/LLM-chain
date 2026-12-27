"""Offline diagnosis of a single MOE3SRC1 request at the initial Final.

The log may end inside a draw. Even a submission cannot prove selection,
Ticket consumption, or an award. No private producer or worker is invoked.
"""
import argparse
from hashlib import blake2b
import json
from pathlib import Path

from paid_session_rewards import trace_source_requests
from testnet12_mad2_payments import private_directory
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_first_checkpoint import sha
from testnet12_tb1_post_final import reference
from testnet12_tb1_source_probe import job_reference
from testnet12_tb1_trial_progress import decode, read


def publication(proof, ref, files):
    genesis, parent = proof['genesis'], proof['acceptingBlock']
    require(all(digest64(proof[k]) for k in ('genesis','acceptingBlock','claim','reservation'))
            and len(ref)==240 and ref[:8]==b'MOE2REF1' and ref[8:72].hex()==proof['claim']
            and ref[-64:].hex()==proof['reservation'], 'wrong source reference')
    network = bytes.fromhex(genesis)
    key = blake2b(b'MISAKA/producer/source-allowance/v1'+network+ref[-64:]).hexdigest()
    expected = {parent+'.json', f'.session-{genesis}-0.json', f'.source-{key}-0.json'}
    require(set(files)==expected and len(set(files.values()))==1, 'expected one publication and both exact grants')
    raw = files[parent+'.json']
    require(len(raw)<=4096 and decode(raw)==dict(parent=parent, extraData='MOE3SRC1'+(network+ref).hex()),
            'wrong native source request')
    return sha(raw)


def phases(events):
    """Each read starts a new observation, including reads without a draw."""
    groups = []
    for e in events:
        phase = e['phase']
        if phase=='read':
            groups.append([])
        require(groups and e['contract']=='Legacy', 'unbound source event')
        group = groups[-1]
        prev = group[-1]['phase'] if group else None
        allowed = {None: ('read',), 'read': ('funding_checked','zero_issuance'),
                   'funding_checked': ('class_lost','network_check_error','network_lost','draw_won'),
                   'draw_won': ('submitting','external_selected'), 'submitting': ('submitted',)}
        require(phase in allowed.get(prev, ()), 'out-of-order source phase')
        if phase in ('submitting','external_selected','submitted'):
            require(e['bucket']==group[-1]['bucket'] and
                    (phase!='submitted' or e['block']==group[-1]['block']), 'changed draw or block')
        group.append(e)
    return [group[-1]['phase'] for group in groups]


def trace(proof, worker, native):
    rows = [(i,decode(line)) for i,line in enumerate(worker.splitlines(),1) if line.startswith(b'{')]
    published = [(5,i,v) for i,v in rows if v.get('outcome')=='source_request_published']
    require(len(published)==1, 'missing or repeated publication')
    event = published[0][2]
    require(uint(event['headerDaa']) and event['headerDaa']==proof['daa']
            and event['stateAt']==proof['accepted']['Final']['parent'], 'wrong publication point')
    request = (proof['acceptingBlock'],proof['claim'],proof['reservation'],'Legacy')
    lines = native.decode().splitlines()
    marker = '[palw-producer] award_source'
    require(all(line.count(marker)==1 and marker+' ' in line for line in lines if marker in line),
            'ambiguous producer line')
    report = trace_source_requests(published,lines,[request])
    require(len(report['requests'])==1 and not report['malformedProducerRows']
            and not report['unmatchedProducerRows'], 'foreign or malformed source log')
    row = report['requests'][0]
    row['lastPhasePerRead'] = phases(row['events'])
    row['observedDraws'] = sum(row['phaseCounts'][k] for k in
                               ('class_lost','network_check_error','network_lost','draw_won'))
    return row


def diagnose(root, evidence, pins, digest):
    def load(path):
        require(path.is_absolute() and path.resolve(strict=True)==path, 'indirect source input')
        return read(path,private=True)
    raw = load(pins)
    require(sha(raw)==digest, 'changed diagnostic manifest')
    plan = decode(raw)
    observed = {}
    def pinned(name):
        data = load(root/name)
        observed[name] = sha(data)
        require(observed[name]==plan['inputs'][name], 'changed source input')
        return data
    def sealed(name):
        data = load(evidence/name)
        require(sha(data)==plan['sealed'][name], 'changed sealed evidence')
        return decode(data)
    closed = sealed('first-closed.json')
    audit = sealed('final-audit.json')
    anchor, end, _, bodies, _ = reference(root, evidence/'recheck-Final.json', plan['sealed']['recheck-Final.json'])
    proof = anchor['accepted']
    parent = proof['acceptingBlock']
    result = pinned('runtime/paid-parent-result.json')
    require(closed['fleetStopped'] is True and closed['firstObservationComplete'] is True
            and closed['firstResultSha256']==sha(result), 'unconfirmed supervisor stop')
    status = decode(result)
    obs = status['observation']
    require(status['genesis']==audit['genesis']==proof['genesis']
            and obs['firstReceipt']['claim']==audit['claim']==proof['claim']
            and obs['selected']==end['row']['sink']==parent
            and uint(obs['requests']) and obs['requests']==audit['sourceRequests']==1,
            'different selected Job or request count')
    directory = root/'claim-worker-launch/producer-requests'
    private_directory(directory)
    names = {f.name for f in directory.iterdir()}
    require(len(names)==3, 'unexpected publication inventory')
    grant = publication(proof,job_reference(proof,bodies),
                        {n:pinned(str((directory/n).relative_to(root))) for n in names})
    require(names=={f.name for f in directory.iterdir()}, 'changed publication inventory')
    roster = decode(pinned('runtime/active.json'))['peers']
    snapshot = decode(pinned('runtime/drive/first-final-producers.json'))
    peers = snapshot['observers']
    require(snapshot['genesis']==proof['genesis'] and snapshot['acceptingBlock']==parent
            and len(set(roster))==len(roster)==8 and roster==[p['peer'] for p in peers]
            and snapshot['producerPeer']==roster[0] and snapshot['allStable'] is True
            and all(p['stableAtFinal'] is True and p['before']==p['after']==parent for p in peers),
            'wrong producer observations')
    row = trace(proof,pinned('paid-worker-runtime/worker-5.log'),pinned('runtime/node-1.log'))
    # The grant pair and native log were first pinned during the diagnostic.
    # The request itself, worker log, roster, counters, and result must also
    # match their digests in the prior closed-session evidence.
    later = {'runtime/node-1.log'} | {str((directory/n).relative_to(root)) for n in names if n.startswith('.')}
    require(observed==plan['inputs'] and len(later)==3
            and all(audit['inputs'][k]==observed[k] for k in observed.keys()-later)
            and anchor['inputs']['runtime/active.json']==observed['runtime/active.json'],
            'different retained observation')
    require(all(uint(p[k]) for p in peers for k in ('draws','producedBlocks','receiptBlocks')),
            'missing native counters')
    return dict(genesis=proof['genesis'],manifestSha256=digest,publicationSha256=grant,
                request=row,atFinal={k:peers[0][k] for k in ('draws','producedBlocks','receiptBlocks')},
                diagnosticOnly=True,signingAuthorized=False,awardVerified=False,settlementVerified=False)


if __name__=='__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('root','evidence','manifest'):
        parser.add_argument(key,type=Path)
    parser.add_argument('--sha256',required=True)
    args = parser.parse_args()
    print(json.dumps(diagnose(args.root,args.evidence,args.manifest,args.sha256),sort_keys=True))
