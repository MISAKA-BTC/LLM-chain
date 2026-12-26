"""Read the four restarted services against one externally pinned pre-stop receipt.

Use a new context after process replacement. This reader never issues a signature,
a transaction, a service change or a grant of voting authority.
"""
from contextlib import contextmanager, ExitStack
from concurrent.futures import ThreadPoolExecutor
from copy import deepcopy

from testnet12_mad2_cutover import restore
from testnet12_mad2_payments import require
import testnet12_mad2_recheck as rpc
import testnet12_mad2_running as running
import testnet12_mad2_service_fleet as service
import testnet12_mad2_transport as transport


@contextmanager
def connect(sessions, operations, archive, receipt, release, models):
    with connect_issuer(sessions, operations, archive, receipt, release, models) as (stage, observe, _):
        yield stage, observe


@contextmanager
def connect_issuer(sessions, operations, archive, receipt, release, models, *, submission=None, model_change=None):
    """Keep the issuer channel paired with the same four live readers.

    Before enrollment, pass this IBM channel to enroll(inputs_channel=...).
    Open a fresh context with the original submission for receipt checks.
    For proposal or vote, model_change is (fee_db, operation).
    """
    pinned = deepcopy(submission)
    registered = pinned is not None
    require(not registered or (isinstance(pinned, dict) and bool(pinned)), "missing enrollment submission")
    require(model_change is None or registered, "model inputs require submission")
    points = None if model_change is None else rpc.model_points(*model_change)
    hosts = transport.UNITS
    require(set(sessions) == set(hosts.values()) and len({s[-1] for s in sessions.values()}) == 4,
            "need four authenticated restart hosts")
    sessions = {unit: tuple(args) for unit, args in sessions.items()}
    models = sorted(models)
    running.follow.gate.validate_model_ids(models)
    require(len(set(models)) == len(models) == 7, "need complete model set")
    inputs = restore(archive, receipt, operations=operations, release=release)
    policies = service.policies(inputs)
    client = transport.Transport(operations, {k: sessions[u] for k, u in hosts.items()},
                                 {k: policies[u] for k, u in hosts.items()})
    observed = client.services("inspect")
    peers = running.successor_peers(inputs["ordinary_after"], observed, inputs["launchers"], inputs["release"])
    pins = inputs["pins"]
    identity, stage = running.follow.check_inputs(inputs["original"], inputs["native"], pins["native"],
                                                 inputs["profile"], pins["profile"])
    with ExitStack() as reads, ExitStack() as inspections:
        # Join both connection attempts before unwinding either stack.
        with ThreadPoolExecutor(2) as setup:
            readers = setup.submit(reads.enter_context, rpc.connect(
                operations, sessions, peers, identity, stage, models, registered=registered, model_points=points))
            services = setup.submit(inspections.enter_context, service.connect(operations, sessions, peers, policies))
        channels, inspect = readers.result(), services.result()

        def observe(*, submission=deepcopy(pinned)):
            require(rpc.same(submission, pinned), "different enrollment submission")
            return running.collect(channels, models, inspect, preconnected=True, submission=deepcopy(pinned),
                                   restart_observations=observed, **inputs)

        yield deepcopy(stage), observe, channels[rpc.IBM]
