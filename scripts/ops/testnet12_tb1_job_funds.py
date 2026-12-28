"""Check one isolated Job's original allotment. No live balance or reservation authority."""
from testnet12_tb1_edge_worker import worker_connection as c

f, w, require = c.funding, c.w, c.require


def purposes(job):
    """The private MSKPDV09 trial maps each slot to separate fee and PANEL outputs."""
    slot = w.integer(job['slot'], 'slot')
    require(slot in (0, 1) and c.same(
        [job[k] for k in ('producer', 'supplier', 'eligiblePanel', 'selectedPanelSeats', 'maximumSourceParentRequests')],
        [6+slot, 4+slot, [1, 2, 3], 1, 3]), 'unrecognized isolated assignment')
    close = c.provider.CLOSE[slot]
    return {**{f'owner{job["producer"]}.{stage}.{i}': stage
               for stage, count in w.STAGES.items() for i in range(count)}, 'model.'+close: close}


def inspect(job, *, terms, outputs, views, protected, daa):
    """Caller supplies a single disjoint slice of the pinned original allocation.
    No second Job, secret, template, successor, current RPC or request counter.
    """
    expected = purposes(job)
    rows = w.unique(terms, 'label')
    paid = w.unique(outputs, 'label')
    require(len(expected) == 21 and rows.keys() == paid.keys() == expected.keys()
            and len(views) == 4, 'incomplete or mixed Job allocation')
    coins = {}
    for label, stage in expected.items():
        term, output = rows[label], paid[label]
        key = f.point(output)
        require(key not in coins and key not in protected and key[1] == 0 and c.digest64(key[0]),
                'reused or protected Job input')
        amount = w.integer(term['allocationTargetSompi'], 'allocation', 1)
        cap = w.integer(term['feeCapSompi'], 'fee cap', 1)
        require(term['stage'] == stage == output['purpose'] and output['sourceLabel'] == label
                and term['address'] == output['address']
                and cap < amount == w.integer(output['amountSompi'], 'confirmed', 1),
                'mismatched Job funding terms')
        coins[key] = (amount, term['address'])
    first = None
    for view in views:
        table = {f.point(row['outpoint']): row for row in view}
        require(len(table) == len(view) and table.keys() == coins.keys(), 'missing or mixed fee observation')
        for key, (amount, address) in coins.items():
            utxo = table[key]
            accepted = w.integer(utxo['utxoEntry']['blockDaaScore'], 'acceptance', 1)
            require(accepted <= w.integer(daa, 'selection') and c.same(utxo, f.coin(*key, amount, address, accepted))
                    and (first is None or c.same(first[key], utxo)), 'different Job funding observation')
        if first is None:
            first = table
    return dict(slot=job['slot'], originalInputs=len(coins), views=len(views),
                historicalOnly=True, reserved=False, signingAuthorized=False, qualification=False)


def retained_inputs(job, plan, report, daa):
    """Extract historical views only after validating the session checkpoint."""
    labels = purposes(job)
    terms = [x for x in plan['chain']['requirements'] if x['label'] in labels]
    outputs = [x for x in report['confirmed']['outputs'] if x['label'] in labels]
    keys = {f.point(x) for x in outputs}
    # Ownership ambiguity is shared, even when the unrelated allocation
    # is never used. No sibling descriptor or sibling balance is needed.
    require(not any(f.point(x) in keys for x in report['confirmed']['outputs'] if x['label'] not in labels),
            'shared funding ownership')
    require(len(report['views']) == 4 and len(set(report['confirmed']['nodes'])) == 4
            and report['confirmed']['nodes'] == plan['peers'][:4], 'wrong funding observers')
    views = [[x for x in entries if f.point(x['outpoint']) in keys] for entries in report['views']]
    return dict(terms=terms, outputs=outputs, views=views, daa=daa, protected=set(map(tuple,plan['protected'])))


def _retained_source(root):
    """Bind read-only checkpoints to the reviewed session, independent of the reader argv."""
    from pathlib import Path
    import testnet12_tb1_trial_limits as limits

    base = Path(limits.__file__).resolve().parents[3]
    driver = base / 'driver' / root.parent.name / 'trial.py'
    if (root == base / root.parent.name / 'isolated-316-2e6e'
            and root.resolve() == root and driver.resolve() == driver
            and limits.first_edge316(driver, limits.SINGLE)):
        return limits.source_commit(driver, limits.SINGLE)
    return c.provider.COMMIT


def first_at_checkpoint(root, path, digest):
    from testnet12_tb1_first_checkpoint import progress, recheck, sha
    checkpoint = recheck(root, progress.read(path, private=True), digest)

    def read(name):
        key = 'runtime/' + name
        file = root/key
        require(file.resolve(strict=True) == file, 'indirect funding file')
        raw = progress.read(file, private=True)
        require(sha(raw) == checkpoint['inputs'][key], 'changed funding file')
        return progress.decode(raw)

    job = read('approved-paid-plan.json')['jobs'][0]
    require(c.same(job['slot'], 0), 'missing first Job')
    plan = read('setup-wallet/plan.json')
    report = read('setup-wallet/confirmed.json')
    require(plan['identity']['sourceCommit'] == checkpoint['source'] == _retained_source(root)
            and report['status'] == 'CONFIRMED' and all(report[k] is False for k in f.SAFE)
            and report['confirmed']['genesis'] == checkpoint['accepted']['genesis']
            and report['confirmed']['block'] == report['block'] and c.digest64(report['block']),
            'foreign or incomplete original funding')
    inputs = retained_inputs(job, plan, report, checkpoint['accepted']['daa'])
    inputs['protected'].update(f.point(x['outpoint']) for x in (plan['root'], report['remaining']))
    return dict(inspect(job, **inputs), selected=checkpoint['selected'], checkpoint=digest)


if __name__ == '__main__':
    import argparse
    import json
    from pathlib import Path
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('session', type=Path)
    parser.add_argument('--recheck', type=Path, required=True)
    parser.add_argument('--sha256', required=True)
    args = parser.parse_args()
    print(json.dumps(first_at_checkpoint(args.session, args.recheck, args.sha256), sort_keys=True))
