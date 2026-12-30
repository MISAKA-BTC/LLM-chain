"""Unsigned G1, ordered G1/G2 or G5/G6 material for one MSKPDW09 (legacy MSKPDV09) session. No keys or RPC."""
from dataclasses import dataclass
from hashlib import file_digest, sha256
import os
from pathlib import Path
import stat
import subprocess

from testnet12_mad2_payments import private_directory, retained, sync_directory
from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_worker import job_plan, paired_candidate
from testnet12_tb1_edge_worker.scope import ONE, PAIR, layout, FIRST_MODE, FIRST
from testnet12_tb1_edge_worker.paid_observer import parse, same
from testnet12_tb1_isolated_rules import generation_bytes
from testnet12_tb1_trial_progress import canonical, issue_once, read
import testnet12_tb1_trial_local as local

FIRST_TEXT = ((b'Blue',23390),)
TEXT = FIRST_TEXT + ((b'Green',15420),)
FIRST_REPORT = 'first-job-inputs.json'
REPORT = 'two-fresh-job-inputs.json'
ORDERED_REPORT = 'ordered-job-inputs.json'
OPENING = 'a60adc8cadd1e28769c30f791c6843fa01e9bc4fdf9083b589e3132e07e47924'
TOKENIZER_ID = ('57c55fb228e8bb272c1d3e3a75eb8e7a238fe2e6a7ccc5e4cd6b874c1278fbc7'
                '9342c2d466bc52d53000bb0de6de57cb196fc0a413c2751d45cfb69551615ac2')
PINS = dict(artifact=job_plan.ARTIFACT,
            tokenizer='9ca9acddb6525a194ec8ac7a87f24fbba7232a9a15ffa1af0c1224fcd888e47c',
            inspector=paired_candidate.INSPECTOR,
            base='fd15ab43fe675d9903d4a46286165260482b227bdb2e5dca8a8afd8c6d89990a',
            frame='cf46bdf362969909f7265e43b232b73506b06a2d9d782ee13638cf4a4b6fffe6')


@dataclass(frozen=True)
class Assets:
    artifact: Path
    tokenizer: Path
    inspector: Path
    base: Path
    frame: Path


def stamp(path):
    st = path.lstat()
    require(path.resolve(strict=True) == path and stat.S_ISREG(st.st_mode),'expected regular paired asset')
    return st.st_dev,st.st_ino,st.st_size,st.st_mtime_ns,st.st_ctime_ns


def verify(assets):
    """Read the large model in place. Never copy it into a new session."""
    records = {}
    for name,pin in PINS.items():
        path = getattr(assets,name)
        records[name] = stamp(path)
        with os.fdopen(os.open(path,os.O_NOFOLLOW|os.O_RDONLY|os.O_NONBLOCK),'rb') as stream:
            require(file_digest(stream,'sha256').hexdigest() == pin and stamp(path) == records[name],
                    'changed paid asset '+name)
    require(os.access(assets.inspector,os.X_OK),'missing private decoder')
    return records


def verify_inspector(assets, records, commit):
    """Check the staged decoder after verify(), before opening an isolated session."""
    from tempfile import TemporaryDirectory
    inspector = assets.inspector
    require(commit == paired_candidate.COMMIT and stamp(inspector) == records['inspector'],
            'different inspector source or executable')
    with TemporaryDirectory() as tmp:
        cwd = Path(tmp).resolve(strict=True)
        result = subprocess.run([inspector, '--version'], cwd=cwd, env=local.environment(cwd),
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=45)
        expected = f'inspect-paid-job native {paired_candidate.VERSION} {commit}\n'.encode('ascii')
        require(result.returncode == 0 and result.stdout == expected and not result.stderr
                and not any(cwd.iterdir()) and stamp(inspector) == records['inspector'],
                'unmatched paid Job inspector or native revision')


def _contract(shape):
    if shape == FIRST:
        return TEXT, ORDERED_REPORT
    if shape is ONE:
        return FIRST_TEXT, FIRST_REPORT
    require(shape is PAIR, 'unknown paid input contract')
    return TEXT, REPORT


def _derive(root,native,source,shape):
    _contract(shape)
    first = shape is ONE or shape == FIRST
    economics = read(root/'economics.json',private=True)
    if first:
        require(read(root/'generation.json',private=True) == generation_bytes(native['tb1Generation']),
                'changed initial generation rules')
    plan,_,_ = job_plan.derive(native,source,economics,first_window=first,single_final=shape is ONE)
    expected = PAIR if shape == FIRST else shape
    mode = FIRST if shape == FIRST else FIRST_MODE if first else None
    require(layout(plan) == expected and len(plan['jobs']) == expected.jobs
            and plan.get('observation') == mode,
            'different paid input contract')
    return plan


def _materials(wire,assets,shape=PAIR):
    require(wire[:8] in (b'MSKPDV09', b'MSKPDW09') and sha256(wire[85812:]).hexdigest() == OPENING,'different model opening')
    model = local.first_candidate()
    del model['container']
    files = {'smol-devnet-candidate.json':canonical(model),'smol-genesis-class-opening.borsh':wire[85812:]}
    for name in ('base','frame'):
        raw = read(getattr(assets,name))
        require(sha256(raw).hexdigest() == PINS[name],'different prompt material')
        files['smol-'+name+'.borsh'] = raw
    for i,(text,_) in enumerate(_contract(shape)[0],1):
        files[f'fresh-job-{i}.txt'] = text
    return files


def _geometry(native,token):
    """Regression contract for these exact two prompts, model and private profile."""
    return dict(genesis=native['genesis'], descriptor=local.first_candidate()['descriptor'],
                tokenizerCommitment=TOKENIZER_ID, jobTokenIds=[token], decodeLimit=2, frameTokens=96,
                allocationFromDaa=12,allocationEpochDaa=720,seasoningEpochs=1,courtPolicyFromDaa=40,
                directComputeMass=49837,directTransientMass=113668,maxLeaves=99,
                winnerReservedBytes=20089560,workMaterialBytes=25482,**{'class':job_plan.SMOL})


def _source(dest,native,assets,shape=PAIR):
    jobs = [dict(job=str(dest/f'fresh-job-{i}.txt'),sha256=sha256(text).hexdigest(),geometry=_geometry(native,token))
            for i,(text,token) in enumerate(_contract(shape)[0],1)]
    scope = dict(selectedSeries=True) if shape == FIRST else {}
    return dict(**scope,genesis=native['genesis'],candidate=native['build']['sourceCommit'],jobs=jobs,
                sha256=job_plan.ARTIFACT,artifact=str(assets.artifact),tokenizer=str(assets.tokenizer),
                inspector=str(assets.inspector))


def _inspect(root,native,assets,records,guard,shape=PAIR):
    dest = root/'job-inputs'
    profile = ['devnet-1',str(root/'paid-genesis-v2.borsh'),native['manifestSha256'],str(root/'economics.json')]
    source = _source(dest,native,assets,shape)
    require(set(records) == set(PINS),'incomplete paired asset record')
    for slot,job in enumerate(source['jobs'],1):
        guard()
        require(all(stamp(getattr(assets,k)) == v for k,v in records.items()),'asset replaced before decoder')
        with assets.inspector.open('rb') as stream:
            require(file_digest(stream,'sha256').hexdigest() == PINS['inspector'],'changed paired decoder')
        raw = subprocess.check_output([assets.inspector,*profile,dest,assets.tokenizer,job['job']],
                                      stdin=subprocess.DEVNULL,cwd=dest,env=local.environment(dest),timeout=45)
        guard()
        observed = parse(raw)
        require(same(observed,job['geometry']),'unexpected paid input geometry')
        issue_once(dest/f'decoded-{slot}.json',observed)
        guard()
    return source


def _recheck(root,native,wire,assets,records,approved,shape):
    """Reopen all inputs after the split. Never repair a partial handoff."""
    dest = root/'job-inputs'
    private_directory(root)
    private_directory(dest)
    texts,report = _contract(shape)
    files = _materials(wire,assets,shape)
    names = set(files) | {report} | {f'decoded-{i}.json' for i in range(1,len(texts)+1)}
    require({p.name for p in dest.iterdir()} == names, 'unexpected paid input inventory')
    source = _source(dest,native,assets,shape)
    require(canonical(source) == approved == read(dest/report,private=True)
            and verify(assets) == records, 'different approved paid inputs')
    for slot,job in enumerate(source['jobs'],1):
        require(read(dest/f'decoded-{slot}.json',private=True) == canonical(job['geometry']),
                'changed paired decoder report')
    for name,raw in files.items():
        require(read(dest/name,private=True) == raw,'changed paid input file')
    require(sha256(wire).hexdigest() == native['manifestSha256']
            and read(root/'paid-genesis-v2.borsh',private=True) == wire,'changed input manifest')
    plan = _derive(root,native,source,shape)
    require({p.name for p in dest.iterdir()} == names, 'changed paid input inventory')
    return source,plan


def _prepare(root,native,wire,assets,records,guard,shape):
    guard()
    private_directory(root)
    require(native['build']['sourceCommit'] == job_plan.provider.COMMIT
            and sha256(wire).hexdigest() == native['manifestSha256']
            and read(root/'paid-genesis-v2.borsh',private=True) == wire,'wrong paired worker or manifest')
    # Run the normal budget and calendar checks before writing input files.
    dest = root/'job-inputs'
    _derive(root,native,_source(dest,native,assets,shape),shape)
    files = _materials(wire,assets,shape)
    dest.mkdir(mode=0o700)
    sync_directory(root)
    for name,raw in files.items():
        retained(dest/name,raw)
    source = _inspect(root,native,assets,records,guard,shape)
    approved = canonical(source)
    issue_once(dest/_contract(shape)[1],source)
    _recheck(root,native,wire,assets,records,approved,shape)
    guard()
    return approved


def prepare(root,native,wire,assets,records,guard):
    return _prepare(root,native,wire,assets,records,guard,PAIR)


def recheck(root,native,wire,assets,records,approved):
    return _recheck(root,native,wire,assets,records,approved,PAIR)


def prepare_first(root,native,wire,assets,records,guard):
    """Materialize a single first-window input without consulting another slot."""
    return _prepare(root,native,wire,assets,records,guard,ONE)


def recheck_first(root,native,wire,assets,records,approved,guard):
    guard()
    result = _recheck(root,native,wire,assets,records,approved,ONE)
    guard()
    return result


def prepare_ordered(root,native,wire,assets,records,guard):
    """Pin both ordinary Jobs before the initial recovery. Never reuse G5/G6 material."""
    return _prepare(root,native,wire,assets,records,guard,FIRST)


def recheck_ordered(root,native,wire,assets,records,approved,guard):
    guard()
    result = _recheck(root,native,wire,assets,records,approved,FIRST)
    guard()
    return result
