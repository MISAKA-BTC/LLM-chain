import ast
import contextlib
import hashlib
import json
from pathlib import Path
import tempfile
import time
from types import SimpleNamespace

ROOT = Path(__file__).parent
SOURCE = ROOT / 'normal_replacement_batch_locks_v10.py'
OLD = ROOT.parent / 'gc2_audit/producer_template_01/normal_replacement_batch_locks_v9.py'
fragments = json.loads((ROOT / 'change-fragments.json').read_text())
text = SOURCE.read_text()
assert text.replace(fragments['helper'], '').replace(fragments['gate'], '') == OLD.read_text()
tree = ast.parse(text)
nodes = [n for n in tree.body if isinstance(n, ast.FunctionDef)
         and n.name in ('steps', 'remaining_replacement_reserve', 'execute')]
assert len(nodes) == 3

def need(value, message):
    if not value:
        raise RuntimeError(message)

ns = {'need': need, 'Path': Path, 'time': time, '__file__': str(SOURCE)}
exec(compile(ast.Module(body=nodes, type_ignores=[]), str(SOURCE), 'exec'), ns)
gate = ns['remaining_replacement_reserve']
results = []

def check(name, head, stage, ordinal, expected, before_blue=5750, before_daa=2957):
    try:
        value = gate(head, stage, ordinal, before_blue, before_daa)
        assert expected is not None, name
        assert value['remainingOperations'] == expected
        assert value['completionGuaranteed'] is False and value['nativeClockConversion'] is False
        assert value['currentStepSignaturesCreated'] == value['currentStepTransactionsSubmitted'] == 0
    except RuntimeError:
        assert expected is None, name
    results.append(name)

for name, blue, daa, stage, ordinal, expected in [
    ('remaining22_ideal5662', 5662, 2830, 'retirements', 3, 22),
    ('remaining22_last5670', 5670, 2830, 'retirements', 3, 22),
    ('remaining22_first_rejected5671', 5671, 2830, 'retirements', 3, None),
    ('registration11_normal5695', 5695, 2840, 'registrations', 1, 11),
    ('registration11_last5703', 5703, 2840, 'registrations', 1, 11),
    ('registration11_first_rejected5704', 5704, 2840, 'registrations', 1, None),
    ('last_step_last5733', 5733, 2850, 'registrations', 11, 1),
    ('last_step_rejected5734', 5734, 2850, 'registrations', 11, None),
    ('last_daa2956_is_not_guarantee', 5662, 2956, 'retirements', 3, 22),
    ('release_daa2957_rejected', 5662, 2957, 'retirements', 3, None),
    ('boolean_blue_rejected', True, 2830, 'retirements', 3, None),
    ('boolean_daa_rejected', 5662, False, 'retirements', 3, None),
    ('negative_blue_rejected', -1, 2830, 'retirements', 3, None),
    ('negative_daa_rejected', 5662, -1, 'retirements', 3, None),
    ('unknown_stage_rejected', 5662, 2830, 'unknown', 3, None),
    ('zero_ordinal_rejected', 5662, 2830, 'retirements', 0, None),
    ('boolean_ordinal_rejected', 5662, 2830, 'retirements', True, None),
    ('past_stage_ordinal_rejected', 5662, 2830, 'registrations', 12, None),
    ('last_retirement_keeps11_registrations', 5692, 2830, 'retirements', 13, 12),
]:
    check(name, {'blue': blue, 'daa': daa}, stage, ordinal, expected)
check('changed_blue_deadline_rejected', {'blue': 5662, 'daa': 2830}, 'retirements', 3, None, before_blue=5751)
check('non_integral_release_rejected', {'blue': 5662, 'daa': 2830}, 'retirements', 3, None, before_daa=2957.0)

class ProbeReached(Exception):
    pass

def execute_graph(blue, daa, should_reach_quote):
    """Execute the real new batch loop with transport/authority fixtures.
    No native method, signing implementation or external process is available.
    """
    with tempfile.TemporaryDirectory(prefix='rdc-batch-reserve-review-') as directory:
        ev = Path(directory)
        runtime = {'path': str(ev / 'runtime'), 'sha256': 'a' * 64}
        plan_path = ev / 'fixed-plan'
        source = {'blue': blue, 'daa': daa, 'block': 'fixture-only'}
        deps = [ev / name for name in ('lifecycle', 'preflight', 'scope', 'pacer', 'pacing-plan')]
        reference = lambda p: {'path': str(p), 'sha256': 'b' * 64}
        sequence = ns['steps']('retirements')
        prefix = [{'path': str(ev / f'accepted-{i}'), 'sha256': 'c' * 64} for i in range(2)]
        batch = dict(schema='same-claim-bounded-replacement-batch-v1', plan=reference(plan_path),
            config=reference(ev / 'config'), runtimeContext=runtime, stage='retirements',
            completedPrefix=prefix, firstStep=3, steps=sequence[2:3], beforeBlue=5750,
            maximumAttempts=16, maximumWallSeconds=7200, normalMinimumChildrenPerCarrier=3,
            maximumChildrenPerCarrierIncludingWorkers=16, automaticRetry=False, automaticResigning=False,
            keyGeneration=False, withdrawals=False, dependencies=[reference(p) for p in deps],
            runDirectory=str(ev / 'new-run'), initialSource=source,
            initialCalendar={'rounds': [{}, {}, {'releaseFromDaa': 2957}]})
        values = {str(ev / 'batch'): batch}
        values.update({r['path']: s for r, s in zip(prefix, sequence)})
        writes = []
        probes = []
        def put(p, value):
            writes.append((Path(p).name, value))
            return p
        def intercepted(*args, **kwargs):
            probes.append(args[0])
            raise ProbeReached('No native command executed by this source test')
        class Context:
            path = ev / 'config'
            c = {'runtimeContext': runtime}
            def __init__(self, *args): pass
            def peers(self): return contextlib.nullcontext(['fixture-only'])
        ns.update(EV=ev, PLAN=plan_path, DEPENDENCIES=deps, LIFECYCLE=deps[0], PREFLIGHT=deps[1],
            SCOPE=deps[2], PACER=deps[3], PACING_PLAN=deps[4], PY='intercepted-only',
            read=lambda p: values[str(p)], check_ref=lambda r: Path(r['path']), ref=reference, put=put,
            plan_file=lambda p: {'finiteSeries': {'maximumAttempts': 16}},
            CohortContext=Context, receipt_identity=lambda v: v,
            current=lambda *args: (source, {}), subprocess=SimpleNamespace(run=intercepted, DEVNULL=-3),
            os=SimpleNamespace(environ={}))
        try:
            ns['execute'](SimpleNamespace(batch=str(ev / 'batch'), batch_sha256='b' * 64, execute=True))
            raise AssertionError('finite probe or guard should stop this fixture')
        except ProbeReached:
            assert should_reach_quote and len(probes) == 1
            assert probes[0][3] == '--cohort-config' and 'quote-transfer' in probes[0]
            assert any(name == 'step-03-remaining-reserve.json' for name, _ in writes)
        except RuntimeError:
            assert not should_reach_quote and not probes
            assert [name for name, _ in writes] == ['binding.json', 'step-03-before-signature-hold.json']
            hold = writes[-1][1]
            assert hold['currentStepSignaturesCreated'] == hold['currentStepTransactionsSubmitted'] == 0
        return {'writes': [name for name, _ in writes], 'interceptedQuoteCalls': len(probes),
                'actualNativeCalls': 0, 'actualSignatures': 0, 'actualSubmissions': 0}

graph = {'lateBlue': execute_graph(5671, 2830, False),
         'lateDaa': execute_graph(5662, 2957, False),
         'lastNecessaryBoundary': execute_graph(5670, 2830, True)}
results.extend(['actual_execute_before_quote_late_blue', 'actual_execute_before_quote_late_daa',
                'actual_execute_reaches_only_intercepted_quote_at_boundary'])
result = {'schema': 'batch-before-signature-reserve-source-review-v1', 'status': 'PASS',
          'cases': len(results), 'caseNames': results, 'graph': graph,
          'source': {'path': str(SOURCE), 'sha256': hashlib.sha256(SOURCE.read_bytes()).hexdigest()},
          'exactReverseToV9': True, 'transportAndAuthorityAreFixtures': True,
          'nativeAcceptanceClaimed': False, 'nativeActions': 0}
path = ROOT / 'author-review.json'
with path.open('x') as f:
    json.dump(result, f, indent=2); f.write('\n')
print(json.dumps({'status': result['status'], 'cases': result['cases'], 'source': result['source']}))
