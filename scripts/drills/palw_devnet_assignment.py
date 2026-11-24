"""Establish the Studio executor's first P200 model allocation on the owned chain."""
import json
from pathlib import Path
import subprocess

from palw_devnet_live import native_view
from palw_devnet_quote import price_probe, quote_status
from protected_claim_observation import hash64, require
from protected_private_registration_run import require_independent_funding, write_receipt_checkpoint
from protected_registration_workflow import chain_identity, write_new


def assignment_phase(view, model):
    def amount(rows):
        return sum(int(a['amountSompi']) for a in rows or [] if a['model'] == model)

    if view['fence']['status'] != 'active':
        raise ValueError('model allocation fence is inactive')
    if amount(view.get('effective')) > 0:
        return 'effective'
    if amount(view.get('pending')) > 0:
        return 'pending'
    require(not view['assigned'] and view.get('sequence') is None,
            'executor already has another assignment; existing allocation preserved')
    return 'unassigned'


def ensure_assignment(cfg, out, clients, step):
    bootstrap_path = Path(cfg['registration']['bootstrap'])
    boot = json.loads(bootstrap_path.read_bytes())
    expected = dict(genesisHash=boot['profile']['genesis'], consensusParamsId=boot['profile']['consensusParamsId'])
    owner = cfg['studio']['producerPeer']
    bond = boot['seats'][cfg['peers'][owner]['seat']]['bond']
    model = json.loads(Path(cfg['studio']['settings']).read_bytes())['node']['free_prompt']['tir_class_id']
    executor = bond['bondOutpoint']
    # All resumes refer to the same immutable carrier at the environment root.
    signed_file = bootstrap_path.parent.parent / 'first-assignment.json'
    submitted = False
    while True:
        before = [chain_identity(c, expected)[0]['sink'] for c in clients]
        if cfg['registration'].get('genesisClassId') == model:
            quotes = [price_probe(c, model, executor) for c in clients]
            if len(set(before)) != 1 or any(chain_identity(c, expected)[0]['sink'] != before[0] for c in clients):
                step()
                continue
            require(quotes[1:] == quotes[:-1], 'genesis workload quote differs on the same selected parent')
            quote = quotes[0]
            if quote['available']:
                require(quote['chainPoint'] == before[0] and quote['networkDomain'] == boot['networkDomain'],
                        'genesis workload quote identifies another parent or network')
            status = quote_status(quote)
            if status != 'waiting-for-model-block-opportunity':
                write_new(out / 'genesis-mining-quote.json', dict(status=status, sink=before[0], model=model, peers=quotes))
                require(status == 'priced', f"native genesis workload price {status}: {quote.get('refusal')}")
                return
        views = [native_view(c, 'capital-assignment', executor) for c in clients]
        after = [chain_identity(c, expected)[0]['sink'] for c in clients]
        if before != after or len(set(before)) != 1:
            step()
            continue
        require(views[1:] == views[:-1], 'capital assignments differ at a common selected tip')
        phase = assignment_phase(views[0], model)
        if phase == 'effective':
            write_new(out / 'effective-assignment.json', dict(sink=before[0], model=model, peers=views))
            return
        if phase == 'unassigned' and not submitted:
            if signed_file.is_file():
                record = json.loads(signed_file.read_bytes())
                require(record['genesis'] == expected['genesisHash'] and record['bond'] == executor
                        and record['model'] == model, 'saved assignment belongs to another job')
                signed = record['signed']
            else:
                funds = require_independent_funding(clients[owner], bond, 0)
                request = dict(genesis=expected['genesisHash'], manifest=str(bootstrap_path), bond=executor,
                               funding=funds, amountSompi=10_000_000_000, **{'class':model})
                signer = cfg['studio']['capitalAssignmentSigner']
                result = subprocess.run([signer], input=json.dumps(request), capture_output=True, text=True, timeout=60)
                require(result.returncode == 0, f'private capital assignment signing failed: {result.stderr.strip()}')
                signed = json.loads(result.stdout)
                hash64(signed['id'])
                write_receipt_checkpoint(signed_file, dict(genesis=expected['genesisHash'], bond=executor, model=model, signed=signed))
            txid = hash64(signed['id'])
            # Submit to the heartbeat builder, including on resume. Accept a duplicate
            # only if its exact transaction is already present in that builder's pool.
            miner = clients[0]
            try:
                reply = miner.call('submitTransaction', dict(transaction=signed['transaction'], allowOrphan=False))
                require(reply['transactionId'] == txid, 'assignment transaction id changed')
            except RuntimeError:
                entry = miner.call('getMempoolEntry', dict(transactionId=txid, includeOrphanPool=False,
                                                            filterTransactionPool=False))['mempoolEntry']
                require(entry['transaction']['verboseData']['transactionId'] == txid and not entry['is_orphan'],
                        'signed assignment is unavailable at the heartbeat builder')
            submitted = True
        step()
