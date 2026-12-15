"""One diagnostic wRPC timing round against an isolated node's loopback JSON port.

Run only on a disposable devnet with --port PORT. Class economics may refresh
the node's optional local, non-consensus ledger. Exit zero means the observations returned, without
certifying synchronization, pruning progress, selection or role readiness.
"""
import argparse
import json
import threading
import time

from misaka_wrpc_json import WsRpc


TIMEOUT = 6
CALLS = {
    'getServerInfo': {},
    'getBlockDagInfo': {},
    'getPalwNodeStatus': {},
    'getMetrics': dict(processMetrics=True, connectionMetrics=False, bandwidthMetrics=False,
                       consensusMetrics=False, storageMetrics=False, customMetrics=False),
    'getPalwClassEconomics': {},
    'getPalwFenceSchedule': dict(view='tb1-successor-ready', key='ROLE/selected'),
}


def summarize(method, reply):
    # Never emit the RPC document, identifiers, producer reason or error text.
    if not isinstance(reply, dict):
        return 'invalid_response', {}
    if reply.get('available') is False:
        return 'unavailable', {'available': False}
    if method == 'getPalwNodeStatus' and reply.get('importSessionAvailable') is False:
        return 'unavailable', {'importSessionAvailable': False}
    fields = {
        'getServerInfo': {'isSynced': bool, 'virtualDaaScore': int},
        'getBlockDagInfo': {'virtualDaaScore': int},
        'getPalwNodeStatus': {'draws': int, 'pruningImportStable': bool, 'importSessionAvailable': bool},
        'getMetrics': {'residentSetSize': int},
        'getPalwClassEconomics': {'available': bool, 'tipDaa': int, 'prefillDraw': bool},
        'getPalwFenceSchedule': {'available': bool, 'found': bool, 'nowDaa': int},
    }[method]
    if method == 'getMetrics':
        reply = reply.get('processMetrics')
    if not isinstance(reply, dict) or any(type(reply.get(k)) is not t or
                                          (t is int and not 0 <= reply[k] < 2**64) for k, t in fields.items()):
        return 'invalid_response', {}
    return 'ok', {k: reply[k] for k in fields}


def stamp():
    return time.monotonic_ns(), time.time_ns()


def phase(methods, action, *, connecting):
    """Release workers together. Socket timeouts alone restart on every partial read."""
    gate = threading.Event()
    changed = threading.Condition()
    starts, finished = {}, {}

    def worker(method):
        gate.wait()
        with changed:
            if method in finished or time.monotonic_ns() >= deadline:
                return
            starts[method] = stamp()
        value = None
        try:
            value = action(method)
            outcome = 'ok'
        except TimeoutError:
            outcome = 'timeout'
        except OSError:
            outcome = 'transport_error'
        except Exception:
            # WsRpc uses RuntimeError for both remote errors and closed frames.
            outcome = 'connection_error' if connecting else 'rpc_or_frame_error'
        end = stamp()
        with changed:
            if method not in finished and end[0] < deadline:
                finished[method] = (end, outcome, value)
                changed.notify()
                return
        if connecting and value is not None:
            value.close()

    for method in methods:
        threading.Thread(target=worker, args=(method,), daemon=True).start()
    released = stamp()
    deadline = released[0] + int(TIMEOUT * 1_000_000_000)
    gate.set()
    with changed:
        while len(finished) < len(methods):
            remaining = deadline - time.monotonic_ns()
            if remaining <= 0:
                break
            changed.wait(remaining / 1_000_000_000)
        for method in methods:
            if method not in finished:
                finished[method] = (stamp(), 'timeout', None)
    timings, values = {}, {}
    for method in methods:
        start = starts.get(method, released)
        end, outcome, value = finished[method]
        timings[method] = dict(outcome=outcome, started=method in starts, startUtcNs=start[1], endUtcNs=end[1],
                               startMonotonicNs=start[0], endMonotonicNs=end[0], elapsedNs=end[0] - start[0])
        if outcome == 'ok':
            values[method] = value
    return timings, values


def observe(port, factory=None):
    if type(port) is not int or not 1 <= port <= 65535:
        raise ValueError('invalid loopback port')
    factory = WsRpc if factory is None else factory
    connect, peers = phase(CALLS, lambda _: factory(host='127.0.0.1', port=port, timeout=TIMEOUT), connecting=True)
    try:
        rpc, replies = phase(peers, lambda m: peers[m].call(m, CALLS[m]), connecting=False)
    finally:
        for peer in peers.values():
            peer.close()
    rows = {}
    for method in CALLS:
        outcome = rpc.get(method, connect[method])['outcome']
        summary = {}
        if method in replies:
            outcome, summary = summarize(method, replies[method])
        rows[method] = dict(connect=connect[method], rpc=rpc.get(method), outcome=outcome, summary=summary)
    return dict(diagnosticOnly=True, qualification=False, port=port, phaseTimeoutSeconds=TIMEOUT,
                observationsComplete=all(row['outcome'] == 'ok' for row in rows.values()), methods=rows)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--port', required=True, type=int)
    args = parser.parse_args(argv)
    if not 1 <= args.port <= 65535:
        parser.error('port must be in 1..65535')
    report = observe(args.port)
    print(json.dumps(report, allow_nan=False))
    return 0 if report['observationsComplete'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
