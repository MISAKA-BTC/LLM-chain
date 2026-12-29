"""Unsigned 316 DAA bootstrap. No funding, signing, or worker authority."""
from hashlib import sha256
import os
from pathlib import Path
import subprocess
import tempfile

from testnet12_public_fence_preflight import require
from testnet12_tb1_trial_progress import canonical, document, decode, issue_once, read
import testnet12_tb1_continuous_setup as setup
import testnet12_tb1_trial_local as local
import testnet12_tb1_trial_preflight as prep
import testnet12_tb1_paired_build as bundle

BLUE, ACTIVATION = 282, 141
DOCS = ('duty-keys.prepared.json', setup.ROLE, setup.ROUTES, setup.FILES['managed-archives'])
REPORT = 'unsigned-projection/prepare-duty.json'


def _fresh(root, candidates):
    require(root.resolve(strict=True) == root and [r['bond'] for r in candidates] == list(range(8)),
            'unexpected candidate order')
    for name in ('run','STOP','opening.json','plan.json','projection-start.json','predecessor.json',
                 'template.json','projected-plan.json','unsigned-projection','projection.json'):
        require(not os.path.lexists(root/name), 'stale opening')
    for i, row in enumerate(candidates):
        home = root/f'holder-{i}'
        local.private_directory(home)
        require(str(home) == row['root'] and home.resolve(strict=True) == home
                and not any(home.iterdir()), 'existing or relocated candidate')


def _pin(root, release, genesis):
    files = ['start.json','before.json','after.json','trial.json','generation.json','economics.json',
             'paid-genesis-v2.borsh','predecessor.json','template.json','projected-plan.json',REPORT]
    for i in range(8):
        files.append(f'holder-{i}/public.json')
        files.extend(f'unsigned-projection/{i}/{name}' for name in DOCS)
    hashes = {}
    for name in files:
        path = root/name
        require(path.resolve(strict=True) == path, 'relocated projection')
        hashes[name] = sha256(read(path,private=True)).hexdigest()
    return dict(release=release, genesis=genesis, files=hashes)


def project(root, build, release, guard):
    guard()
    cfg, wire, native = local.load_session(root, launch=True)
    bundle.verify_tools(build, cfg['build'], release)
    before = document(root/'before.json')
    trial = document(root/'trial.json')
    require(wire.startswith((b'MSKPDV09', b'MSKPDW09')) and native['network'] == 'devnet-1'
            and native['genesis'] != local.holders.tb.GENESIS and native['build']['privateIntegrationClock'] is True
            and native['tb1Generation']['rules']['activation_daa'] == ACTIVATION
            and native['shortCourtProfile'] is native['deferredAwardProfile'] is False,
            'wrong private opening')
    _fresh(root,cfg['candidates'])
    issue_once(root/'projection-start.json',dict(release=release,genesis=native['genesis']))

    def run(name, *args):
        guard()
        local.space(root)
        cmd = [*local.node_stack_prefix(), str(build/'bin'/name), *args]
        return decode(subprocess.check_output(cmd, stdin=subprocess.DEVNULL, env=local.environment(root),
                                              cwd=root, timeout=120))

    pred = run('verify-paid-devnet',*cfg['profile'])
    for k in ('network','genesis','manifestSha256','predecessorPlan','premineTxid','recoveryDaa',
              'capacityPolicy','consensusParamsId','consensusScheduleId'):
        require(canonical(pred[k]) == canonical(before[k]), 'different predecessor')
    issue_once(root/'predecessor.json',pred)
    materials, rows = {}, []
    for i, row in enumerate(cfg['candidates']):
        home = Path(row['root'])
        require(not any(home.iterdir()), 'candidate changed')
        args = ['--network','devnet-1','--output','json','mining','prepare-tb1-keys','--custody',str(home)]
        materials[i] = run('misaka',*args)
        require(canonical(materials[i]) == canonical(run('misaka',*args,'--existing-only')),
                'changed candidate material')
        issue_once(home/'public.json',materials[i])
        rows.append(dict(bond=i, root=str(home), port=row['port'], material=materials[i]))
    proposal = prep.opening(wire,before,native,pred,materials,seats=[0,1,2,3],valid_from=ACTIVATION,exposure=10**8)
    template = dict(manifest=cfg['profile'][1],economics=cfg['profile'][3],before=before,installed=native,
                    predecessor=pred,candidates=rows,proposal=proposal,successors=6,
                    archive=dict(total=8,live=2,payload=2**20),
                    payer=dict(fee_cap=10**6,actions=490,bytes_per_action=2**20),
                    limits=dict(pending_actions=16,pending_input=10**10,protected_input=1249875000,
                                fleet_actions=128,fleet_input=8*10**10))
    issue_once(root/'template.json',template)
    plan, capacity = prep.assemble(template,wire,trial,BLUE)
    require(capacity['fullLoadFeesAtCapSompi'] == 468000000, 'changed projected fees')
    issue_once(root/'projected-plan.json',plan)
    guard()
    out = root/'unsigned-projection'
    out.mkdir(mode=0o700)
    with tempfile.TemporaryDirectory(dir=out) as scratch:
        authority = setup.Authority(build/'bin/misaka',plan,Path(scratch))
        authority.prefix[:0] = local.node_stack_prefix()
        outputs, report = setup.review('prepare-duty',plan,wire,authority)
    require(report['genesis'] == native['genesis'] and report['successors'] == 6
            and report['allSignaturesVerified'] is report['nativeAdmissionConfirmed']
            is report['runtimeConfigurationInstalled'] is report['isolated316']['signingAuthorized'] is False
            and set(outputs) == set(range(8)), 'unexpected preparation')
    for i, docs in outputs.items():
        require(set(docs) == set(DOCS), 'unexpected prepared authority')
        (out/str(i)).mkdir(mode=0o700)
        for name in DOCS:
            local.retained(out/str(i)/name, docs[name])
    issue_once(root/REPORT,report)
    guard()
    pin = _pin(root,release,native['genesis'])
    issue_once(root/'projection.json',pin)
    return sha256(canonical(pin)).hexdigest()


def reconcile(root, release, expected, row, verified, epochs):
    cfg, wire, native = local.load_session(root, launch=True)
    bundle.verify_tools(Path(cfg['build']['directory']),cfg['build'],release)
    pin = _pin(root,release,native['genesis'])
    require(sha256(canonical(pin)).hexdigest() == expected
            and canonical(pin) == read(root/'projection.json',private=True), 'changed opening projection')
    observed, = root.glob('unspent-*.json')
    require(canonical([row['blue'],row['virtual'],row['transactions'],epochs]) == canonical([BLUE,ACTIVATION,1,[0]*4])
            and verified['cut']['selected'] == row['sink']
            and canonical(verified['rows']) == canonical(document(observed)['rows']), 'unconfirmed opening')
    plan, cap = prep.assemble(document(root/'template.json'),wire,document(root/'trial.json'),row['blue'])
    require(canonical(plan) == read(root/'projected-plan.json',private=True)
            and plan['proposal']['validFromDaa'] == row['virtual'], 'different selected projection')
    return plan, cap
