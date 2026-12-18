"""One preconnected host. Decode a locally reconstructed profile, never start a service.

Without release pins only a disposable historical rehearsal is possible. With
pins the only persistent outputs are an inactive profile, an inert preview and
the empty IBM inbox. No override, signing request or heartbeat is installed.
"""
from contextlib import closing
from hashlib import sha256
import os
from pathlib import Path
import signal
import subprocess
import sys
from tempfile import TemporaryDirectory
import time
import zipfile

import testnet12_mad2_handoff as handoff
import testnet12_mad2_prepare as setup
from smol_admission_carriers import SERVICE_MANIFEST
from testnet12_mad2_payments import canonical, document, private_directory, require, sync_directory
from testnet12_mad2_stage import bundle, launch, same, stage, PORTS


def digest(data):
    return sha256(data).hexdigest()


def profile_file(directory, raw):
    private_directory(directory)
    target = directory / f"mad2-{digest(raw)}.json"
    try:
        setup.save(directory, raw)
        sync_directory(directory)
    except FileExistsError:
        pass
    launch.check_file(target, digest(raw))
    info = target.stat()
    require(info.st_uid == os.geteuid() and info.st_nlink == 1 and info.st_mode & 0o7777 == 0o600,
            "unsafe profile file")
    return target


def decode(path, expected):
    binary = launch.NEW / "misaka-dnsseeder"
    launch.check_file(binary, expected, launch.CANDIDATE)
    output = subprocess.run([str(binary), "--network-id", "testnet-12", "--check-profile",
                             "--override-params-file", str(path)], check=True, timeout=30,
                            env={"PATH": "/usr/bin:/bin"}, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout
    launch.check_file(binary, expected, launch.CANDIDATE)
    return output


class Native:
    def __init__(self, unit, peer, node, seeder, release):
        require(unit in PORTS, "unknown unit")
        self.used = False
        self.unit, self.node, self.seeder, self.release = unit, node, seeder, release
        self.state = bundle.service_unit.observe(unit, integrated=False)
        self.prepared = handoff.OrdinaryReview(unit, node)
        self.before = self.prepared.before
        self.peer = digest(self.before["service"]["peer"].encode())
        require(self.peer == peer and self.state["pid"] > 1 and self.state["generation"], "wrong service")
        private_directory(launch.NEW)
        self.original = (launch.OLD / "profile.json").read_bytes()
        require(digest(self.original) == setup.gate.PROFILE_SHA256, "wrong prior profile")
        launch.check_file(launch.NEW / "misaka-dnsseeder", seeder, launch.CANDIDATE)
        # The one-shot zip has no repository docs. Use the same pinned public
        # seat file as the on-host fee and owner endpoints.
        manifest = launch.NEW / f"mad2-seats-{SERVICE_MANIFEST}.json"
        launch.check_file(manifest, SERVICE_MANIFEST)
        self.manifest = manifest.read_bytes()
        require(digest(self.manifest) == SERVICE_MANIFEST, "changed public manifest")
        if release is not None:
            bundle.check_release(release)

    def evaluate(self, raw_tip, activation):
        require(not self.used, "request already consumed")
        self.used = True
        def mark(name):
            self.phase = name
        self.phase = "prepare"
        start = time.monotonic()
        profile, review = setup.prepare(self.original, raw_tip, digest(raw_tip), activation,
                                        manifest=self.manifest)
        live = self.release is not None
        if live:
            self.phase = "sample"
            # No writes until this service still sees the reviewed tip and candidate.
            report = document(raw_tip)
            svc = self.before["service"]
            matches = [n for n in report["before"]["nodes"]
                       if n["peer"] == svc["peer"] and n["importEpoch"] == svc["importEpoch"]]
            require(len(matches) == 1, "wrong local peer or epoch")
            with closing(handoff.tip_reader.WsRpc(port=PORTS[self.unit], timeout=30)) as rpc:
                view = handoff.tip_reader.sample(rpc, matches[0], report["before"]["checkpoint"], False, phase=mark)
            require(same(view, handoff.check_views(report)), "expired local candidate")
        self.phase = "profile"
        with TemporaryDirectory(dir=launch.NEW) as tmp:
            target = profile_file(launch.NEW if live else Path(tmp), profile)
            self.phase = "decode"
            native = decode(target, self.seeder)
            pins = dict(node=self.node, seeder=self.seeder, native=digest(native),
                        profile=digest(profile), tip=digest(raw_tip))
            identity, boundary = handoff.check_inputs(self.original, native, pins["native"], profile, pins["profile"])
            handoff.check_tip(document(raw_tip), boundary)
            self.phase = "preview"
            candidate = handoff.preview(self.unit, self.prepared.script, self.prepared.args, target,
                                        pins["profile"], identity["params"])
            launch.check_file(target, pins["profile"])
            elapsed = round(1000 * (time.monotonic()-start))
            staged = None
            if live:
                local = dict(peerSha256=self.peer, generationSha256=svc["generationSha256"], importEpoch=svc["importEpoch"])
                preview = dict(unit=self.unit, localSample=local, sourceCommit=launch.CANDIDATE, binarySha256=self.node,
                               seederSha256=self.seeder, profileSha256=pins["profile"], nativeSha256=pins["native"],
                               tipSha256=pins["tip"], **identity, launcherPreviewSha256=digest(candidate.encode()),
                               activationDaa=activation, diagnosticOnly=True, deploymentAuthorized=False,
                               activationAllowed=False, crossingVerified=False)
                self.phase = "stage"
                staged = stage(self.unit, pins, self.release, preview, raw_tip, prepared=self.prepared, phase=mark)
        self.phase = "service"
        after = self.prepared.verify(self.unit, self.node)
        require(same(after, self.before) and same(self.state, bundle.service_unit.observe(self.unit, integrated=False)),
                "ordinary service changed")
        return dict(unit=self.unit, pins=pins, native=native.hex(), before=self.before, after=after, staged=staged,
                    activationDaa=activation, stageId=review["stageId"], decodeAndPreviewMs=elapsed,
                    elapsedMs=round(1000 * (time.monotonic()-start)), diagnosticOnly=True,
                    activationAllowed=False, signingAuthorized=False, deploymentAuthorized=False)


CHANGES = {
    "expired local candidate": "initial_view_changed",
    "local_tip_view_changed": "final_view_changed",
    "changed_mad2_virtual_parents": "parents_changed",
    "post_state_changed": "state_changed",
}
CLOCK_CHANGES = frozenset(("sink_changed", "virtual_changed", "import_changed", "parents_changed"))
FAILURES = CLOCK_CHANGES | frozenset(CHANGES.values()) | frozenset(("prepare", "sample", "profile", "decode", "preview", "stage", "service", "moved", "unknown",
                      "local_before", "local_after", "clock", "post_root", "kernel", "candidate",
                      "post_recheck", "closing", "history"))


def evaluate_once(worker, request):
    try:
        return worker.evaluate(bytes.fromhex(request["tip"]), request["activation"])
    except Exception as exc:
        phase = getattr(worker, "phase", None)
        if isinstance(exc, ValueError):
            phase = CHANGES.get(str(exc), phase)
            if str(exc) in ("different_kernel_owner", "kernel_owner_changed") and phase not in CLOCK_CHANGES:
                phase = "moved"
        return dict(rejected=phase if phase in FAILURES else "unknown")


def main():
    signal.alarm(900)
    with zipfile.ZipFile(sys.argv[0]) as source:
        cfg = document(source.read("policy.json"))
    worker = Native(**cfg)
    print(canonical(dict(ready=worker.peer)).decode(), flush=True)
    line = sys.stdin.buffer.readline(65537)
    if not line:
        return
    require(len(line) <= 65536 and line.endswith(b"\n"), "wrong request size")
    request = document(line)
    require(set(request) == {"activation", "tip"}, "unexpected operation")
    result = evaluate_once(worker, request)
    print(canonical(result).decode(), flush=True)
