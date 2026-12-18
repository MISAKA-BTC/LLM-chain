"""Bounded T12 service checks, fixed at SSH startup. No requests with arguments or signing routes."""
from hashlib import sha256
import signal
import sys
import zipfile

import testnet12_mad2_bundle as bundle
from testnet12_mad2_handoff import OrdinaryReview, launch, same
from testnet12_mad2_payments import canonical, document, require


class IntegratedReview:
    """Keep only the reconstruction of fixed scripts and decoder results across reads."""
    def __init__(self, unit, prior, release, preview, launcher):
        script, identity, stage = bundle.prepare(unit, prior, release, preview)
        require(sha256(script.encode()).hexdigest() == launcher, "different integrated launcher")
        self.config = canonical(dict(prior=prior, release=release, preview=preview, launcher=launcher))
        self.unit, self.prior = unit, prior
        self.args = (unit, prior, release, launcher, identity, stage, launch.capture(script),
                     (launch.previous.CHECKPOINT + identity["params"]).partition("=")[2],
                     bundle.ROOT / "start-mad2")
        self.first = self._read()

    def _read(self):
        # All files behind both decoders and both launchers remain pinned. The
        # actual service, process environment, argv and RPC sockets are re-read.
        launch.source_inputs(self.unit, launch.CANDIDATE, self.prior["node"])
        launch.check_file(launch.NEW / "start-candidate", bundle.service_unit.PINS[self.unit][1])
        launch.check_file(launch.NEW / "misaka-dnsseeder", self.prior["seeder"], launch.CANDIDATE)
        return bundle._observe(*self.args)

    def verify(self):
        row = self._read()
        require(same(row, self.first), "integrated generation changed")
        return row


def inspect_service(unit, pins, expected, prepared):
    if prepared is None:
        return bundle.inspect(unit, pins["prior"], pins["release"], pins["preview"], pins["launcher"])
    require(type(prepared) is IntegratedReview and prepared.unit == unit
            and canonical(pins) == prepared.config and same(prepared.first, expected),
            "different prepared service")
    return prepared.verify()


def initialize(unit, peer, pins):
    require(unit in bundle.service_unit.PINS, "unknown reader unit")
    if set(pins) == {"node"}:
        # Benchmark only. Never returns the successor fields.
        state = bundle.service_unit.observe(unit, integrated=False)
        review = OrdinaryReview(unit, pins["node"])
        initial = review.before

        def read():
            require(same(state, bundle.service_unit.observe(unit, integrated=False)), "ordinary unit changed")
            row = review.verify(unit, pins["node"])
            require(same(state, bundle.service_unit.observe(unit, integrated=False)), "ordinary unit changed")
            return row
    else:
        require(set(pins) == {"prior", "release", "preview", "launcher"}, "incomplete integrated pins")
        review = IntegratedReview(unit, **pins)
        initial, read = review.first, review.verify
    require(sha256(initial["service"]["peer"].encode()).hexdigest() == peer, "wrong local RPC peer")
    return read


def serve(policy, stream, output):
    read = initialize(**policy)
    print(canonical(dict(ready=sha256(canonical(policy)).hexdigest())).decode(), file=output, flush=True)
    for seq in range(128):
        raw = stream.readline(129)
        if not raw:
            return
        require(raw == canonical(dict(seq=seq, action="inspect", block=None))+b"\n", "unexpected service command")
        row = read()
        print(canonical(dict(seq=seq, result=row)).decode(), file=output, flush=True)


def main():
    signal.alarm(900)
    with zipfile.ZipFile(sys.argv[0]) as archive:
        serve(document(archive.read("policy.json")), sys.stdin.buffer, sys.stdout)
