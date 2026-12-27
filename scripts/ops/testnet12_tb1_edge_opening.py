"""Private run after five initial admissions, before starting any resident worker.

The caller holds Progress and supervises the private heartbeat worker. The
paid plan is unsigned. Worker claims and funding dispatch are separate steps.
"""
from hashlib import sha256
import os
from pathlib import Path

import testnet12_tb1_continuous_setup as setup
import testnet12_tb1_edge_float as funding
import testnet12_tb1_edge_paid_inputs as paid
import testnet12_tb1_edge_standby as standby
import testnet12_tb1_trial_local as local
from testnet12_mad2_payments import canonical, retained, private_directory
from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_session import approve_once
from testnet12_tb1_trial_progress import document


def paid_root(root, plan, manifest):
    base, receipts, _, seats, _ = document(root/'initial/submitted-and-confirmed.json')['history']
    records = {k:document(root/'initial'/f'{k}-receipt.json')
               for k in ('recovery',*(f'bond-{i}' for i in range(4)))}
    require(plan['proposal']['seats'] == seats and all(v['receipt']==receipts[k] for k,v in records.items()),
            'different admission record')
    return paid.treasury.change_root(manifest,plan,base,records)


def review_change(ctrl, row, change):
    entry = change['utxoEntry']
    key = standby.point(change['outpoint'])
    views = standby.observe(ctrl,row,[key])
    coin = views[0]['outpoints'][0]
    require(coin['present'] is True and coin['isCoinbase'] is False and coin['amount']==entry['amount']
            and coin['blockDaaScore']==entry['blockDaaScore']
            and format(coin['scriptVersion'],'04x')+coin['scriptHex']==entry['scriptPublicKey'],
            'unavailable paid treasury change')


def approve_residents(ctrl, row, *, funded_sha256, guard):
    root = ctrl.root
    cfg, manifest, installed = local.load_session(root,launch=True)
    raw = setup.read(root/'funded-plan.json',private=True)
    plan = setup.decode(raw)
    require(cfg==ctrl.cfg and installed==ctrl.after==plan['installed'] and sha256(raw).hexdigest()==funded_sha256
            and plan['manifest']==cfg['profile'][1] and plan['economics']==cfg['profile'][3]
            and plan['virtualDaa']==row['virtual'] and document(root/'standby/accepted-7.json')['child']==row
            and plan['limits']==dict(pending_actions=16,pending_input=10**10,protected_input=1249875000,
                                     fleet_actions=128,fleet_input=8*10**10), 'different funded opening')
    rows = {r['bond']:r for r in plan['candidates']}
    change, excluded, _ = paid_root(root,plan,manifest)
    directory = root/'resident-approvals'
    directory.mkdir(mode=0o700,exist_ok=True)
    private_directory(directory)
    retained(directory/'protected.json',canonical(dict(plan=funded_sha256,change=change,protected=sorted(excluded))))
    cli = Path(cfg['build']['directory'])/'bin/misaka'
    authority = setup.Authority(cli,plan,directory)
    paths = [root/f'holder-{i}' for i in range(8)]
    from testnet12_tb1_isolated_rules import generation_bytes
    pins = {root/'funded-plan.json':raw, root/'paid-genesis-v2.borsh':manifest,
            root/'generation.json':generation_bytes(installed['tb1Generation']),
            directory/'rules.json':generation_bytes(installed['tb1Generation'])}
    for i,path in enumerate(paths):
        private_directory(path)
        duty = path/setup.FILES[setup.DUTY]
        pins[duty] = setup.read(duty,private=True)
        require(rows[i]['root']==str(path) and sha256(pins[duty]).hexdigest()==document(
                root/f'duty-proof-{i}.json')['signed'], 'different signed duty')

    def review():
        ctrl.check()
        guard()
        require(all(setup.read(path,private=True)==data for path,data in pins.items())
                and not any(os.path.lexists(path/stop) for path in paths for stop in (*setup.STOPS,setup.PIN))
                and not any(list(path.glob('autonomous-reservation-*')) for path in paths),
                'changed opening documents or running worker')
        standby.final_inventory(ctrl,row,rows,installed,plan['payer'],plan['successors'])
        review_change(ctrl,row,change)
        return True

    for phase,kind in (('prepare-operation',setup.POLICY),('prepare-continuation',setup.CONTINUE),('verify',None)):
        review()
        require(local.binaries(cli.parent.parent)==cfg['build'], 'changed native authority')
        docs, report = setup.review(phase,plan,manifest,authority)
        require(report['phase']==phase and report['network']=='devnet-1' and report['successors']==6
                and report['genesis']==installed['genesis'] and len(report['authorities'])==8
                and report['allSignaturesVerified'] is (kind is None), 'different approval phase')
        if kind is None:
            review()
            verified = root/'verify'
            verified.mkdir(mode=0o700,exist_ok=True)
            private_directory(verified)
            retained(verified/'verify.json',canonical(report))
            return report
        for i,path in enumerate(paths):
            stage = directory/f'{kind}-{i}'
            stage.mkdir(mode=0o700,exist_ok=True)
            seed = root/f'node-{1+i%4}/keys/bond-{i}-owner.seed'
            start = standby.holders.BOND_START+2*i*standby.holders.KEY_WIDTH
            require(funding.sponsor_public(seed)==manifest[start:start+standby.holders.KEY_WIDTH], 'wrong bond owner')
            request = docs[i][kind+'.prepared.json']
            identity = report['authorities'][i][kind]
            desc = dict(genesis=installed['genesis'],bond=i,plan=funded_sha256,kind=kind,
                        authority=identity,draft=sha256(request).hexdigest())
            if kind==setup.POLICY:
                common = setup.FILES['common-fees']
                retained(path/common,docs[i][common])
                pins[path/common] = docs[i][common]
            target = path/setup.FILES[kind]
            require(not os.path.lexists(target) or os.path.lexists(stage/'operation.receipt.json'),
                    'unknown resident signature')
            signed = approve_once(stage,authority,seed,request,desc,review,kind=kind)
            retained(target,signed)
            pins[target] = signed
            retained(root/f'{kind}-receipt-{i}.json',canonical(dict(desc,signed=sha256(signed).hexdigest())))


def open_after_keys(ctrl, *, helper_sha256, plan_sha256, guard):
    """New isolated session only. Never regenerate or resubmit on ambiguous results."""
    from testnet12_tb1_edge_duties import derive
    guard()
    require(not os.path.lexists(ctrl.root/'run'/'diagnostic.json'),'diagnostic session cannot fund')
    _,_,installed = local.load_session(ctrl.root,launch=True)
    require(installed==ctrl.after,'different funding session')
    path = ctrl.root/'edge-duties.json'
    raw = canonical(derive(installed,document(ctrl.root/'edge-review.json')))
    retained(path,raw)
    duties_pin = sha256(raw).hexdigest()
    row,pin = standby.fund_standby(ctrl,helper_sha256=helper_sha256,plan_sha256=plan_sha256,guard=guard)
    report = approve_residents(ctrl,row,funded_sha256=pin,guard=guard)
    require(setup.read(path,private=True)==raw,'duties changed during funding')
    from testnet12_tb1_edge_source import source
    guard()
    source(ctrl.root,pin,create=True)
    return row,pin,report,duties_pin


def prepare_paid(root, funded_sha256, peers, model_rows, worker_rows, owners):
    """Persist the exact unsigned handoff once all eight identities are known."""
    cfg, manifest, installed = local.load_session(root,launch=True)
    request = review_paid(root,funded_sha256,peers,model_rows,worker_rows,owners,cfg,manifest,installed)
    retained(root/'paid-input-plan.json',paid.encoded(request))
    return request,paid.pin(request)


def review_paid(root,funded_sha256,peers,model_rows,worker_rows,owners,cfg,manifest,installed):
    """Rebuild the unsigned request from receipts. No persistence or current spend authority."""
    raw = setup.read(root/'funded-plan.json',private=True)
    plan = setup.decode(raw)
    require(sha256(raw).hexdigest()==funded_sha256 and plan['installed']==installed, 'changed funding plan')
    review = document(root/'verify/verify.json')
    require(review['allSignaturesVerified'] is True and review['genesis']==installed['genesis']
            and review['phase']=='verify' and review['successors']==6, 'missing resident review')
    for i in range(8):
        for kind in (setup.POLICY,setup.CONTINUE):
            rec = document(root/f'{kind}-receipt-{i}.json')
            signed = setup.read(root/f'holder-{i}'/setup.FILES[kind],private=True)
            require(rec['plan']==funded_sha256 and rec['signed']==sha256(signed).hexdigest()
                    and rec['authority']==review['authorities'][str(i)][kind], 'different resident approval')
    base = document(root/'initial/submitted-and-confirmed.json')['history'][0]
    records = {k:document(root/'initial'/f'{k}-receipt.json')
               for k in ('recovery',*(f'bond-{i}' for i in range(4)))}
    request = paid.prepare(manifest,plan,base,records,peers,model_rows,worker_rows,owners,cfg['build']['commit'])
    expected = document(root/'resident-approvals/protected.json')
    require(expected==dict(plan=funded_sha256,change=request['root'],protected=list(map(list,request['protected']))),
            'changed protected funding')
    return request
