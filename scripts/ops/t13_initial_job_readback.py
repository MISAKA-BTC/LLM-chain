"""Reconcile the isolated first Job with its own selected EXEC and original G1 evidence."""
import argparse
from hashlib import sha256
from pathlib import Path

from t13_initial_readback import snapshot
from testnet12_public_fence_preflight import require
from testnet12_tb1_first_checkpoint import recheck
from testnet12_tb1_edge_paid_inputs import pin
from testnet12_tb1_paired_inputs import FIRST_REPORT
from testnet12_tb1_trial_progress import canonical, decode, read


def fee_inputs(grants, wallet, owner, requirements):
    """Bind the twenty fee purposes to the selected subset of the 49 split payments."""
    sizes = dict(award=3, final=3, original=3, panelPayeeDirections=3, registrationAndProgram=2,
                 selectedReplayAndResponsibility=3, supplierPublication=1, supplierResponse=2)
    require({k: len(v) for k, v in grants.items()} == sizes, 'unexpected G1 fee groups')
    selected = wallet['confirmed']
    receipts = {row['transactionId']: row for row in wallet['receipts']}
    outputs = {row['transactionId']: row for row in selected['outputs']}
    terms = {row['label']: row for row in requirements}
    require(wallet['status'] == 'CONFIRMED' and selected['block'] == wallet['block']
            and len(receipts) == len(wallet['receipts']) == len(terms) == len(requirements) == 49
            and len(outputs) == len(selected['outputs']) == 49 and outputs.keys() == receipts.keys()
            and len(set(selected['nodes'])) == len(selected['nodes']) == len(wallet['views']) == 4,
            'incomplete initial funding')
    views = []
    for rows in wallet['views']:
        by_tx = {row['outpoint']['transactionId']: row for row in rows}
        require(len(rows) == len(by_tx) == 49 and by_tx.keys() == outputs.keys(), 'different wallet view')
        views.append(by_tx)
    points = set()
    for group, entries in grants.items():
        for i, entry in enumerate(entries):
            point = entry['outpoint' if group == 'supplierResponse' else 'point']
            tx = point['transactionId']
            label = f'owner{owner}.{group}.{i}'
            require(type(point['index']) is int and point['index'] == 0 and tx in receipts and tx not in points
                    and label in terms, 'foreign or reused G1 fee input')
            output, receipt, term = outputs[tx], receipts[tx], terms[label]
            row = views[0][tx]
            coin = row['utxoEntry']
            amount, daa = term['allocationTargetSompi'], receipt['acceptingDaa']
            require(all(pin(view[tx]) == pin(row) for view in views[1:])
                    and pin(row['outpoint']) == pin(point) and coin['isCoinbase'] is False
                    and label == output['sourceLabel'] == output['label'] == receipt['label']
                    and group == output['purpose'] == term['stage']
                    and row['address'] == output['address'] == term['address']
                    and type(output['index']) is int and output['index'] == 0
                    and all(type(x) is int and x > 0 for x in
                            (amount, output['amountSompi'], coin['amount'], daa, coin['blockDaaScore']))
                    and amount == output['amountSompi'] == coin['amount'] and daa == coin['blockDaaScore'],
                    'changed fee purpose or selected payment')
            if group == 'supplierResponse':
                require(pin(entry) == pin(row), 'changed supplier response payment')
            else:
                require(type(entry['accepting_daa']) is int and entry['accepting_daa'] == daa
                        and type(entry['fee_cap']) is int and 0 < entry['fee_cap'] == term['feeCapSompi'] < amount
                        and pin(entry['output']) == pin(dict(value=amount, scriptPublicKey=coin['scriptPublicKey'])),
                        'changed fee grant')
            points.add(tx)
    return len(points)


def reconcile(root, plan, raw, digest):
    restart = snapshot(root, plan)
    cp = recheck(root, raw, digest, check_worker=True)
    accepted = cp['accepted']
    require(cp['stage'] == 'EXEC' and cp['jobCount'] == 1 and cp['source'] == restart['source']
            and accepted['genesis'] == restart['genesis'] and accepted['claim'] is None
            and accepted['blue'] > restart['blue'], 'not the first accepted EXEC')
    pins = dict(restart['inputs'])

    def retain(name):
        data = read(root/name, private=True)
        value = sha256(data).hexdigest()
        require(pins.setdefault(name, value) == value, 'different first Job input')
        return data

    for name, expected in cp['inputs'].items():
        require(pins.setdefault(name, expected) == expected, 'different restart and EXEC evidence')

    def doc(name):
        return decode(retain(name))

    folder = 'miner-worker-preparation/'
    worker = doc(folder+'miner-worker.json')
    series = doc(folder+'paid-series.json')
    require(worker['manifest'] == dict(path=str(root/folder/'paid-series.json'),
                                       sha256=pins[folder+'paid-series.json'])
            and worker['modelIds'] == [cp['model']] and worker['command'] == 'mine-paid-series',
            'different miner series')
    assignment, = series['assignments']
    paid = doc('runtime/approved-paid-plan.json')
    job, = paid['jobs']
    inputs = doc('job-inputs/'+FIRST_REPORT)
    item, = inputs['jobs']
    geometry = item['geometry']
    joint = doc('runtime/drive/generation-1-joint.json')
    generation = doc(f"runtime/drive/view-{accepted['blue']}.json")['view']['currentGeneration']
    require(generation['generation'] == 1 and assignment['shared_exec'] is False
            and generation['assignment'] == assignment['assignment'] == accepted['assignment']
            and joint['peers'] == doc('runtime/active.json')['peers']
            and joint['genesis'] == series['genesis'] == paid['genesis'] == inputs['genesis'] == restart['genesis']
            and inputs['candidate'] == cp['source'] and geometry['class'] == cp['model']
            and geometry['jobTokenIds'] == job['inputTokens'] and geometry['decodeLimit'] == job['decodeLimit']
            and item['job'] == str(root/'job-inputs/fresh-job-1.txt')
            and sha256(retain('job-inputs/fresh-job-1.txt')).hexdigest() == item['sha256'],
            'wrong generation, cohort or first input')
    owner = job['producer']
    require(type(owner) is int and 0 <= owner < 8, 'wrong producer')
    prefix = folder+f'owner{owner}/'

    def authority(key, filename):
        require(assignment[key] == str(root/prefix/filename), 'unexpected authority path')
        return doc(prefix+filename)

    reg = authority('request', 'registration-authority.json')
    mine = authority('mine_request', 'miner-authority.json')
    signers = authority('panel_signers', 'panel-signers.json')
    op = mine['operation']
    supplier = op['supplier']
    premine = doc('after.json')['premineTxid']
    panel = [signer['bond']['index'] for signer in signers]
    require(job['slot'] == reg['slot'] == mine['slot'] == 0 and op['stage'] == 'mine'
            and reg['job'] == mine['job'] == item['job']
            and all(reg[k] == mine[k] == inputs[k] for k in ('artifact', 'tokenizer'))
            and reg['decode_limit'] == geometry['decodeLimit'] and reg['max_leaves'] == geometry['maxLeaves']
            and reg['quote']['funding_bond'] == op['producer_bond'] == dict(transactionId=premine, index=owner)
            and supplier['bond'] == dict(transactionId=premine, index=job['supplier'])
            and supplier['principal'] == paid['liability']['supplierPerJob']
            and supplier['max_until_exclusive'] == job['supplierMaxUntilExclusive']
            and job['selectedPanelSeats'] == 1 and len(set(panel)) == len(panel) == 3
            and sorted(panel) == sorted(job['eligiblePanel']) and owner not in panel
            and all(s['bond']['transactionId'] == premine for s in signers), 'changed first Job roles')
    funding = doc(folder+'selected-job-funding.json')
    require(set(funding) == {str(owner)}, 'foreign producer funding')
    grants = funding[str(owner)]
    wallet = doc('runtime/setup-wallet/confirmed.json')
    require(wallet['confirmed']['genesis'] == restart['genesis'], 'different wallet genesis')
    count = fee_inputs(grants, wallet, owner, doc('runtime/setup-wallet/plan.json')['chain']['requirements'])
    require([reg['close_funding'], reg['program_funding']] == grants['registrationAndProgram']
            and op['fees'] == grants['original'] and [supplier['publication_fee']] == grants['supplierPublication']
            and supplier['response_inputs'] == [g['outpoint'] for g in grants['supplierResponse']],
            'different registration, Original or supplier funds')
    require(all(sha256(read(root/k, private=True)).hexdigest() == v for k, v in pins.items()),
            'unstable first Job inputs')
    return dict(session=restart['session'], source=cp['source'], genesis=restart['genesis'],
                checkpoint=digest, inputs=pins, blue=accepted['blue'], daa=accepted['daa'],
                feeInputs=count, generation=1, panelCandidates=len(panel), paidJobs=1,
                signingAuthorized=False, qualification=False, publicMeasurement=False)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path)
    parser.add_argument('plan', type=Path)
    parser.add_argument('checkpoint', type=Path)
    parser.add_argument('--sha256', required=True)
    args = parser.parse_args()
    print(canonical(reconcile(args.root, args.plan, read(args.checkpoint, private=True), args.sha256)).decode())
