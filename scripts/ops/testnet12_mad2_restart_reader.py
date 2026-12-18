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
            readers = setup.submit(reads.enter_context, rpc.connect(operations, sessions, peers, identity, stage, models))
            services = setup.submit(inspections.enter_context, service.connect(operations, sessions, peers, policies))
        channels, inspect = readers.result(), services.result()

        def observe(*, submission=None):
            return running.collect(channels, models, inspect, preconnected=True, submission=submission,
                                   restart_observations=observed, **inputs)

        yield deepcopy(stage), observe
