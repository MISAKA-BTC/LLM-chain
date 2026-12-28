"""Read back the isolated G1 restart without RPC, signing or touching the trial.

Use PYTHONPATH=scripts/ops:scripts/drills and the original RETRY_SCOPE. Pass
the network directory and the original, still ungraded verification.json.
The output is supporting evidence only. Process shutdown, external build
pins and the opening authority must be checked separately before grading A01.
"""
import argparse
from hashlib import sha256
from pathlib import Path

from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_paid_inputs import pin
from testnet12_tb1_edge_restart import inventory
from testnet12_tb1_edge_worker.scope import FIRST_MODE, first_active
from testnet12_tb1_first_inventory import binding
from testnet12_tb1_paired_inputs import FIRST_REPORT
from testnet12_tb1_paired_readback import approvals, compare
from testnet12_tb1_trial_progress import canonical, decode, read


def accepted_transaction(record):
    ack = record['accepted']
    selected, proof, receipt = ack['selected'], ack['receipt'], record['receipt']
    require(ack['state'] == 'Accepted' and ack['matchingSyncedPeers'] == 4
            and ack['resendAuthorized'] is False and ack['privateClock'] is True
            and ack['publicMeasurement'] is False
            and proof['transactionId'] == receipt['transactionId'] == ack['transactionId']
            and proof['signedHash'] == ack['signedHash']
            and proof['parent'] == ack['includedBlock'] == receipt['inclusionBlock'] == selected['parent']
            and proof['acceptingBlock'] == selected['sink'] == record['child']['verboseData']['hash']
            and proof['acceptingDaa'] == receipt['acceptingDaa'] == selected['daa']
            and selected['parent'] != selected['sink'], 'inconsistent G1 acceptance')
    return ack['transactionId']


def selected_splits(report, expected):
    coins = report['splits']
    require(len(coins) == len(expected) == 175
            and {c['outpoint'] for c in coins} == set(expected), 'different split outpoints')
    for coin in coins:
        require(coin['present'] is True and coin['isCoinbase'] is False
                and 0 < coin['blockDaaScore'] <= report['row']['virtual']
                and expected[coin['outpoint']] == (
                    coin['amount'], format(coin['scriptVersion'], '04x') + coin['scriptHex']),
                'different selected split value or owner')


def snapshot(root, plan):
    pins = {}

    def retain(name):
        data = read(root/name, private=True)
        pins[name] = sha256(data).hexdigest()
        return data

    def doc(name):
        return decode(retain(name))

    native, start = doc('after.json'), doc('start.json')
    genesis = native['genesis']
    build = start['build']
    commit = build['commit']
    ledger = binding(plan, root, native)
    plan_data = decode(read(plan, private=True))
    require(pin(plan_data) == ledger['planSha256'], 'changed verification profile')
    profile = decode(plan_data['profile'])
    first, active = doc('first-inventory.json'), doc('runtime/active.json')
    source = 'job-inputs/' + FIRST_REPORT
    retain(source)
    require(first_active(active) and first['scope'] == FIRST_MODE
            and first['genesis'] == genesis and first['source'] == pins[source]
            and commit == profile['native'] == native['build']['sourceCommit']
            and first['verification'] == ledger == active['verification']
            and native['network'] == 'devnet-1' and native['build']['privateIntegrationClock'] is True
            and native['build']['privateIntegrationConfig'] is True
            and set(build['outputs']) == {'misaka', 'misaka-rfc12-private-node'}
            and all(profile['binaries'][k] == v for k, v in build['outputs'].items()),
            'different initial session, build or verification plan')
    retain('paid-genesis-v2.borsh')
    require(pins['paid-genesis-v2.borsh'] == native['manifestSha256'] == start['profile'][2],
            'different initial manifest')
    connected = doc('connected.json')
    before, after = (doc(f'{stage}/observer-report.json') for stage in ('readers', 'runtime'))
    compare(before, after)
    view = after['view']
    recovery = doc('initial/recovery-audited.json')['view']['initialRecovery']
    require(genesis == connected['genesis'] == after['initial']['genesis']
            and before['peers'][:4] == connected['peers'] and after['peers'] == active['peers']
            and before['epochs'] == after['epochs'] == [0]*8
            and connected['originMs'] == after['origin']
            and pins['runtime/observer-report.json'] == active['verified']
            and recovery['state'] == 'authorized' and view['network'] == 'devnet-1'
            and recovery['assignment'] == view['initialRecovery']['assignment']
            == view['currentGeneration']['assignment'], 'changed G1 restart identity')
    require(doc('stopped.json') == dict(connected=True, exits=[0]*4)
            and doc('readers/stopped.json') == dict(exits=[0]*4, issues=[]),
            'incomplete initial shutdown')
    retain('funded-plan.json')
    retain('verify/verify.json')
    funded = pins['funded-plan.json']
    records = approvals(root, genesis, funded)
    pins.update(records)
    selected_splits(after, inventory(root, funded))
    require(doc('split-verified.json')['cut']['matchingPeers'] == 4, 'incomplete split confirmation')
    names = ['recovery', *(f'bond-{i}' for i in range(4))]
    ids = {accepted_transaction(doc(f'initial/{name}-receipt.json')) for name in names}
    require(len(ids) == len(names) and len(records) == 24, 'repeated acceptance or missing delegation')
    require(ledger == binding(plan, root, native) and approvals(root, genesis, funded) == records
            and all(sha256(read(root/k, private=True)).hexdigest() == v for k, v in pins.items()),
            'unstable G1 inputs')
    return dict(session=ledger['session'], planSha256=ledger['planSha256'], source=commit, genesis=genesis,
                blue=after['row']['blue'], daa=after['row']['daa'], peers=len(after['peers']),
                keys=view['currentGeneration']['keysRegistered'], splits=len(after['splits']),
                delegations=len(records), acceptances=len(ids), inputs=pins, qualification=False,
                signingAuthorized=False, publicMeasurement=False)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path)
    parser.add_argument('plan', type=Path)
    args = parser.parse_args()
    print(canonical(snapshot(args.root, args.plan)).decode())
