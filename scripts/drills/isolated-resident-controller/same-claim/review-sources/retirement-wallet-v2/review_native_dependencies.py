import argparse
import ast
import contextlib
import copy
import hashlib
import json
from pathlib import Path
import tempfile

ROOT = Path(__file__).parent
SOURCE = ROOT / 'retirement_source_preflight_v2.py'
source = SOURCE.read_text()
fragments = json.loads((ROOT / 'change-fragments.json').read_text())
reversed_source = source.replace(fragments['helper'], '').replace(fragments['new'], fragments['old']).replace(fragments['tailNew'], fragments['tailOld'])
assert reversed_source == (ROOT / 'original/retirement_source_preflight.py').read_text()
tree = ast.parse(source)
nodes = [node for node in tree.body if isinstance(node, ast.FunctionDef)
         and node.name in ('decimal', 'common_retirement_wallet_selection', 'unsigned_quote')]
assert len(nodes) == 3

def need(ok, why):
    if not ok:
        raise RuntimeError(why)

def same(values, why):
    need(len(values) == 4 and values == [values[0]] * 4, why)
    return values[0]

namespace = dict(need=need, same=same, Path=Path, __file__=str(SOURCE))
dependency_source = ROOT / 'native-source/retained_public_identifier_guards.py'
exec(compile(dependency_source.read_text(), str(dependency_source), 'exec'), namespace)
exec(compile(ast.Module(body=nodes, type_ignores=[]), str(SOURCE), 'exec'), namespace)
select = namespace['common_retirement_wallet_selection']
observed = [json.loads((ROOT / f'fixtures/node-{number}.wallet.json').read_text()) for number in range(1, 5)]
quotes = [json.loads((ROOT / f'fixtures/node-{number}.quote.json').read_text()) for number in range(1, 5)]
quote_review = json.loads((ROOT / 'fixtures/four-quote-review.json').read_text())
owner = observed[0]['address']
expected = quote_review['selectedCoin']
assert quotes == [quotes[0]] * 4
try:
    same(observed, 'old full-view mismatch reproduced')
except RuntimeError:
    pass
else:
    raise AssertionError('the original real local-reservation difference disappeared')

def recount(view):
    result = {name: dict(count=0, sompi=0) for name in ('mature', 'immature', 'bonded', 'reserved')}
    for coin in view['recent']:
        name = 'bonded' if coin['bonded'] else 'reserved' if coin['reserved'] else 'mature' if coin['mature'] else 'immature'
        result[name]['count'] += 1
        result[name]['sompi'] += coin['sompi']
    view.update(result)
    view['total'] = len(view['recent'])

def chosen(view):
    return next(coin for coin in view['recent'] if coin['outpoint'] == expected['outpoint'])

def other(view):
    return next(coin for coin in view['recent'] if coin['outpoint'] != expected['outpoint'])

results = []

def selection_case(name, mutation=None, passes=False):
    views = copy.deepcopy(observed)
    if mutation:
        mutation(views)
    frozen = copy.deepcopy(views)
    try:
        coin, receipt = select(views, owner)
    except (RuntimeError, KeyError, ValueError, TypeError):
        assert not passes, name
    else:
        assert passes, name
        assert coin == expected
        assert receipt['selectedCoinUnreservedOnAllFour'] is True
        assert receipt['rawPerNodeReservationsPreserved'] is True
        assert receipt['selectedOutpoint'] not in receipt['reservedOutpointsUnion']
    assert views == frozen, name
    results.append(name)

def change_coin(views, field, value, selected=True, all_nodes=False):
    for view in views if all_nodes else views[:1]:
        (chosen if selected else other)(view)[field] = value
        recount(view)

selection_case('actual_four_native_views_preserve_local_reservation', passes=True)
selection_case('same_views_with_no_local_reservations', lambda vs: [coin.update(reserved=False) for v in vs for coin in v['recent']] or None)
# The previous negative intentionally leaves native totals unchanged.
selection_case('all_native_totals_recounted_after_no_local_reservations',
               lambda vs: [(coin.update(reserved=False), recount(v)) for v in vs for coin in v['recent']], passes=True)
selection_case('changed_recent_order_is_same_native_set', lambda vs: [v['recent'].reverse() for v in vs], passes=True)
selection_case('selected_reserved_on_one_node_changes_native_choice', lambda vs: change_coin(vs, 'reserved', True))
selection_case('selected_bonded_on_one_node', lambda vs: change_coin(vs, 'bonded', True))
selection_case('selected_immature_on_one_node', lambda vs: change_coin(vs, 'mature', False))
selection_case('one_native_amount_changed_with_honest_totals', lambda vs: change_coin(vs, 'sompi', 9999462664))
selection_case('one_native_daa_changed', lambda vs: change_coin(vs, 'blockDaaScore', 49))
selection_case('one_native_settlement_changed', lambda vs: chosen(vs[0])['settlement'].update(settled=True))
selection_case('one_native_vesting_changed', lambda vs: vs[0]['vesting'].update(halted=True))
selection_case('one_native_settlement_available_changed', lambda vs: vs[0].update(settlementAvailable=False))
selection_case('native_address_changed', lambda vs: vs[0].update(address='wrong'))
selection_case('native_response_not_ok', lambda vs: vs[0].update(ok=False))
selection_case('native_total_truncated', lambda vs: vs[0].update(total=vs[0]['total'] + 1))
selection_case('native_mature_total_wrong', lambda vs: vs[0]['mature'].update(sompi=1))
selection_case('native_reserved_total_wrong', lambda vs: vs[0]['reserved'].update(count=0))
selection_case('native_total_boolean', lambda vs: vs[0].update(total=True))
selection_case('native_category_count_boolean', lambda vs: vs[0]['reserved'].update(count=True))
selection_case('native_reserved_flag_integer', lambda vs: chosen(vs[0]).update(reserved=0))
selection_case('native_amount_boolean', lambda vs: chosen(vs[0]).update(sompi=True))
selection_case('native_amount_negative', lambda vs: change_coin(vs, 'sompi', -1))
selection_case('native_amount_over_u64', lambda vs: change_coin(vs, 'sompi', 1 << 64))
selection_case('unknown_wallet_lock_field', lambda vs: vs[0].update(extraLock=True))
selection_case('unknown_coin_lock_field', lambda vs: chosen(vs[0]).update(otherLock=True))
selection_case('malformed_outpoint', lambda vs: chosen(vs[0]).update(outpoint='0:0'))
selection_case('duplicate_outpoint', lambda vs: (vs[0]['recent'].append(copy.deepcopy(chosen(vs[0]))), recount(vs[0])))
selection_case('only_three_native_views', lambda vs: vs.pop())
selection_case('tie_for_largest_native_choice',
               lambda vs: [(other(v).update(sompi=expected['sompi'], reserved=False), recount(v)) for v in vs])

def quote_graph(name, *, protected=False, held=False, coinbase=False, stale=False, fee=False, changed_after=False):
    with tempfile.TemporaryDirectory(prefix='rdc-retire-wallet-v2-review-') as directory:
        base = Path(directory)
        head = copy.deepcopy(quote_review['source'])
        views = copy.deepcopy(observed)
        if held or coinbase:
            for v in views:
                chosen(v).update(**({'heldByVesting': True} if held else {'coinbase': True}))
        inventory = dict(schema='same-claim-retirement-source-inventory-v1', planSha256='fixture-plan',
            allCurrentAuxAuthenticated=True, allLegacyLeasesAbsent=True,
            allPendingRoleFreezeAndSelectionAbsent=True, allLegacyLifecycleLocksAbsent=True,
            source=copy.deepcopy(head), protectedOutpoints=[expected['outpoint']] if protected else [],
            entries=[dict(identity=dict(order=8, ownerAddress=owner, ownerPublicKeySha256='fixture-public-key-only',
                nativeCommandSuffix=['bond', 'retire', '--key-stdin'], ownerSeedFile='/never-read-private-fixture'),
                currentDetail=dict(status='active', bond='fixture-bond'))])
        if stale:
            inventory['source']['blue'] -= 1
        stored = {str(base / 'inventory'): inventory}
        native_quotes = []
        snapshots = []
        class Peer:
            def call(self, method, params):
                assert method == 'getMempoolEntries'
                return dict(mempoolEntries=[])
        class Context:
            path = base / 'config'
            def __init__(self, path): pass
            def peers(self): return contextlib.nullcontext([Peer() for _ in range(4)])
            def snapshot(self, peers):
                snapshots.append(1)
                actual = copy.deepcopy(head)
                if changed_after and len(snapshots) == 2:
                    actual['blue'] += 1
                return dict(fleet=dict(checkpoint=actual))
            def query(self, n, *args):
                if args[:3] == ('wallet', 'utxo', 'list'):
                    return copy.deepcopy(views[n - 1])
                assert args[:2] == ('wallet', 'quote-send')
                assert args[args.index('--from') + 1] == args[args.index('--to') + 1] == owner
                assert args[args.index('--maximum-fee-sompi') + 1] == 5000000
                path = Path(args[args.index('--out') + 1])
                q = copy.deepcopy(quotes[n - 1])
                if fee:
                    q['feeSompi'] = 5000001
                stored[str(path)] = q
                native_quotes.append((n, list(map(str, args))))
                return dict(unsigned=True, withinLimits=True, privateKeysRead=0,
                            signaturesCreated=0, transactionsSubmitted=0)
        def reference(path):
            return dict(path=str(path), sha256='transport-fixture-only')
        def save(path, value):
            stored[str(path)] = copy.deepcopy(value)
            return path
        namespace.update(CohortContext=Context, PLAN_SHA='fixture-plan', read=lambda p: stored[str(p)],
                         ref=reference, put=save)
        should_fail = protected or held or coinbase or stale or fee or changed_after
        try:
            path = namespace['unsigned_quote'](base / 'config', base / 'inventory', 8, base / 'out')
        except RuntimeError:
            assert should_fail, name
            if protected or held or coinbase or stale:
                assert not native_quotes, name
        else:
            assert not should_fail, name
            result = stored[str(path)]
            canonical = copy.deepcopy(views)
            for v in canonical:
                v['recent'].sort(key=lambda row: row['outpoint'])
            assert result['walletViews'] == canonical
            assert len(native_quotes) == 4
            assert result['feeInput'] == expected['outpoint']
            assert result['feeSompi'] == 250000
            assert result['walletSelection']['reservedOutpointsUnion']
            assert result['walletPreflightProducer'] == reference(SOURCE)
            assert result['privateKeysRead'] == result['signaturesCreated'] == result['transactionsSubmitted'] == 0
        results.append(name)
        return dict(transportQuoteCalls=len(native_quotes), actualNativeCalls=0, privateKeysRead=0,
                    signaturesCreated=0, submissions=0)

graph = {}
for name, options in [
    ('real_unsigned_quote_graph_with_native_saved_views', {}),
    ('protected_selected_coin_rejected_before_quote', dict(protected=True)),
    ('vesting_selected_coin_rejected_before_quote', dict(held=True)),
    ('coinbase_selected_coin_rejected_before_quote', dict(coinbase=True)),
    ('stale_inventory_rejected_before_quote', dict(stale=True)),
    ('native_fee_over_cap_rejected', dict(fee=True)),
    ('source_moved_after_four_quotes_rejected', dict(changed_after=True)),
]:
    graph[name] = quote_graph(name, **options)

parser = argparse.ArgumentParser()
parser.add_argument('--out', default=str(ROOT / 'author-native-dependencies-review.json'))
args = parser.parse_args()
result = dict(schema='retirement-local-reservation-preflight-source-review-v1', status='PASS',
    cases=len(results), names=results, graph=graph, exactReverseToOriginal=True,
    originalRealFullViewFailureReproduced=True,
    source=dict(path=str(SOURCE), sha256=hashlib.sha256(SOURCE.read_bytes()).hexdigest()),
    actualNativeCalls=0, actualPrivateKeysRead=0, actualSignatures=0, actualSubmissions=0,
    transportAndAuthorityFixturesExplicit=True, nativeAcceptanceClaimed=False)
with Path(args.out).open('x') as file:
    json.dump(result, file, indent=2)
    file.write('\n')
print(json.dumps({key: result[key] for key in ('status', 'cases', 'source', 'actualNativeCalls')}))
