"""Run Studio main's mining queue against the owned TFO3 gateway and rail."""
from contextlib import ExitStack
import json
import os
from pathlib import Path
import shutil
import subprocess
import time
import urllib.error
import urllib.request

from rfc12_acceptance_observe import sha256_file
from protected_private_registration_run import (
    chain_identity, follow_studio_queue_submission, hash64, read_committed_queue_row,
    require, require_independent_funding, stop_child, wait_until, write_new,
)


def rail_environment(fp):
    environment = {k: v for k, v in os.environ.items() if not k.startswith(('MISAKA_', 'KASPA_'))}
    environment.update(MISAKA_PALW_NETWORK_ID='testnet-12', MISAKA_PALW_ARTIFACT=fp['artifact'],
                       MISAKA_PALW_TOKENIZER=fp['tokenizer'], MISAKA_PALW_TIR_CLASS_ID=fp['tir_class_id'],
                       MISAKA_PALW_TIR_SEMANTICS=fp['tir_semantics'])
    return environment


def run_queue(config, output, registration, clients, step, logs, executor, prompt, *, gateway_build=None):
    studio = config['studio']
    settings = json.loads(Path(studio['settings']).read_bytes())
    node = settings['node']
    fp = node['free_prompt']
    producer = studio['producerPeer']
    peer = config['peers'][producer]
    bootstrap = json.loads(Path(config['registration']['bootstrap']).read_bytes())
    bond = bootstrap['seats'][peer['seat']]['bond']
    require(executor == bond['bondOutpoint'] == fp['bond'], 'Studio executor bond differs')
    rpc = f"ws://127.0.0.1:{peer['borsh']}"
    listen = fp['listen']
    require(listen.startswith('127.0.0.1:') and listen.split(':')[1].isdigit(), 'expected owned loopback gateway')
    gateway_url = 'http://' + listen
    node['palw_gateway_url'] = gateway_url
    node['misaka_rpc'] = rpc
    directory = output / 'studio-queue'
    directory.mkdir(mode=0o700)
    if gateway_build is not None:
        require(sha256_file(gateway_build['path']) == gateway_build['sha256'], 'rebuilt gateway changed before Studio')
        fp['gateway_path'] = gateway_build['path']
        write_new(directory / 'gateway-build.json', gateway_build)
    settings_path = directory / 'settings.json'
    write_new(settings_path, settings)
    identity = directory / 'identity.json'
    outbox = directory / 'outbox'
    outbox.mkdir(mode=0o700)
    key = node['producer_key_path']
    rail = fp['rail_path']
    environment = rail_environment(fp)
    identity_args = [rail, '--print-identity', '--bond-key-seed', key, '--rpc', rpc,
                     '--class-id', fp['tir_class_id'], '--bond', executor,
                     '--palw-drill-genesis-salt', config['registration']['salt']]
    with (directory / 'identity.log').open('xb') as log:
        raw = subprocess.check_output(identity_args, stderr=log, timeout=60, env=environment)
    identity_row = json.loads(raw)
    require(identity_row['network_domain'] == registration['chain']['networkDomain']
            and identity_row['class_id'] == fp['tir_class_id']
            and f"{identity_row['bond_txid']}:{identity_row['bond_index']}" == executor,
            'native rail identity differs from the registered chain, class or executor')
    write_new(identity, identity_row)
    gateway = [fp['gateway_path'], '--listen', listen, '--worker', fp['worker_path'], '--outbox', str(outbox),
               '--identity', str(identity), '--rpc', rpc, '--evidence-provider', fp['evidence_provider'],
               '--evidence-min-copies', '1', '--privacy', 'public-da', '--protected-original',
               '--claim-budget-permille', str(fp['claim_budget_permille']),
               '--max-decode-default', str(studio['maxTokens']), '--max-decode-cap', str(studio['maxTokens'])]
    daemon = [studio['executable'], '--host', '127.0.0.1', '--port', str(studio['port']),
              '--settings', str(settings_path), '--models-dir', studio['models'], '--data-dir', str(directory)]
    http = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    queue_url = f"http://127.0.0.1:{studio['port']}/api/v1/network/mining-queue"

    def request(url, data=None):
        req = urllib.request.Request(url, data=None if data is None else json.dumps(data).encode(),
                                     headers={'Content-Type': 'application/json'})
        with http.open(req, timeout=10) as response:
            return json.load(response)

    with ExitStack() as stack:
        children = []
        for name, argv in [('gateway', gateway), ('studio', daemon)]:
            log = stack.enter_context((directory / f'{name}.log').open('xb'))
            child = subprocess.Popen(argv, env=environment, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
            stack.callback(stop_child, child)
            children.append(child)

        def ready():
            require(all(p.poll() is None for p in children), 'Studio or gateway exited before readiness')
            try:
                health = request(gateway_url + '/health')
                queue = request(queue_url)
            except urllib.error.HTTPError:
                raise
            except urllib.error.URLError:
                return None
            require(queue['gateway_url'] == gateway_url and not queue['jobs'], 'Studio queue identity differs')
            require(health['class_id'] == fp['tir_class_id'] and health['bond'] == executor
                    and health['can_submit'] and health['chain']['registered'] and health['chain']['bond_active'],
                    f"owned gateway refused protected mining: {health.get('commit_refusal')}")
            return health

        health = wait_until(time.monotonic() + config['startupTimeoutSeconds'], ready)
        write_new(directory / 'health.json', health)
        write_new(directory / 'request.json', dict(prompt=prompt))
        queued = request(queue_url, dict(prompt=prompt))
        write_new(directory / 'enqueued.json', queued)
        job = read_committed_queue_row(studio['port'], queued['id'], time.monotonic() + studio['timeoutSeconds'])
        require(job['gateway_url'] == gateway_url and job['prompt'] == prompt, 'Studio committed another request')
        write_new(directory / 'committed.json', job)
    return submit_committed(config, output, registration, clients, step, logs, executor)


MAX_QUOTE_ATTEMPTS = 3
QUOTE_MOVED = 'not submitted yet — protected original quote refused: protected quote selected view changed; retry'


def can_resume_committed(directory):
    if not (directory / 'committed.json').is_file():
        return False
    job = json.loads((directory / 'committed.json').read_bytes())
    stem = directory / 'outbox' / ('fp-job-' + hash64(job['fp_job_id'])[:16])
    logs = sorted(directory.glob('rail-attempt-*.log'))
    log = logs[-1] if logs else directory / 'rail.log'
    return (job['status'] == 'committed' and stem.with_suffix('.commitment-unsigned.borsh').is_file()
            and len(logs) + 1 < MAX_QUOTE_ATTEMPTS and not stem.with_suffix('.rail.json').exists()
            and not stem.with_suffix('.json.submit-failed').exists() and not (directory / 'submission.json').exists()
            and log.is_file() and log.read_text(errors='replace').rstrip().endswith(QUOTE_MOVED))


def resume_committed(config, output, previous, registration, clients, step, logs, executor):
    source = previous / 'studio-queue'
    require(can_resume_committed(source), 'saved Studio job has no pre-sign quote refusal')
    shutil.copytree(source, output / 'studio-queue')
    return submit_committed(config, output, registration, clients, step, logs, executor)


def submit_committed(config, output, registration, clients, step, logs, executor):
    directory = output / 'studio-queue'
    job = json.loads((directory / 'committed.json').read_bytes())
    settings = json.loads((directory / 'settings.json').read_bytes())['node']
    fp = settings['free_prompt']
    outbox = directory / 'outbox'
    stem = outbox / ('fp-job-' + hash64(job['fp_job_id'])[:16])
    require(list(outbox.glob('fp-job-*.commitment-unsigned.borsh')) == [stem.with_suffix('.commitment-unsigned.borsh')],
            'expected exactly the committed Studio job in the outbox')
    require(job['claim_id'] == json.loads(stem.with_suffix('.json').read_bytes())['fp_claim_id'], 'saved Studio claim differs')
    producer = config['studio']['producerPeer']
    boot = json.loads(Path(config['registration']['bootstrap']).read_bytes())
    bond = boot['seats'][config['peers'][producer]['seat']]['bond']
    require(executor == bond['bondOutpoint'] == fp['bond'], 'saved Studio executor differs')
    environment = rail_environment(fp)
    report = stem.with_suffix('.rail.json')
    bundle = directory / 'submission.json'
    existing = int((directory / 'rail.log').exists()) + len(list(directory.glob('rail-attempt-*.log')))
    require(existing < MAX_QUOTE_ATTEMPTS, 'protected quote attempt limit reached')
    for attempt in range(existing, MAX_QUOTE_ATTEMPTS):
        funding = require_independent_funding(clients[producer], bond, 0)
        anchor = chain_identity(clients[producer], registration['chain'])[0]['sink']
        args = [fp['rail_path'], '--watch', str(outbox), '--once', '--max-attempts', '1', '--bond-key-seed',
                settings['producer_key_path'], '--rpc', settings['misaka_rpc'], '--funding-outpoint', funding['outpoint'],
                '--funding-amount', str(funding['amountSompi']), '--tfp1', 'require', '--retention-dir', str(outbox / 'retention'),
                '--protected-publisher-config', fp['private_protected']['publisher_config']]
        path = directory / 'rail.log'
        if path.exists():
            path = directory / f'rail-attempt-{attempt:03}.log'
        with path.open('xb') as log:
            subprocess.run(args, env=environment, check=True, stdout=log, stderr=subprocess.STDOUT,
                           timeout=config['studio']['timeoutSeconds'])
        if report.is_file():
            write_new(bundle, dict(studioRun=job, outbox=str(outbox), rail=json.loads(report.read_bytes()), scanFromBlock=anchor))
            break
        require(can_resume_committed(directory),
                f'protected rail did not produce a submission; inspect {path}')
        step()
    return follow_studio_queue_submission(config, output, registration, clients, step, logs, executor, bundle)
