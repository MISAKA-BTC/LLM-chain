"""Controller-only T12 cutover records. Restore evidence, never live eligibility.

Create one Archive per attempt. Preserve its directory and record the returned
receipt SHA256 independently. A partial directory documents an interruption.
Even a complete receipt cannot authorize a stop, activation, signature or retry.
"""
from hashlib import sha256
import os
from pathlib import Path
import re
import stat
from tempfile import mkdtemp

import testnet12_mad2_native_fleet as fleet
from testnet12_mad2_payments import canonical, document, private_directory, require, retained, sync_directory
from testnet12_mad2_stage import PORTS, bundle, same

LIMIT = 1 << 20
FLAGS = dict(version=1, network="testnet-12", source=bundle.SOURCE, diagnosticOnly=True,
             deploymentAuthorized=False, signingAuthorized=False, activationAllowed=False)


def digest(value):
    return sha256(canonical(value)).hexdigest()


def store(root, name, value):
    private_directory(root)
    raw = canonical(value)
    require(len(raw) <= LIMIT, "oversized cutover record")
    retained(root / name, raw)


def load(root, name, pin):
    private_directory(root)
    with os.fdopen(os.open(root / name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as f:
        meta = os.fstat(f.fileno())
        require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and meta.st_nlink == 1
                and meta.st_mode & 0o7777 == 0o600 and 0 < meta.st_size <= LIMIT, "unsafe cutover record")
        raw = f.read(meta.st_size + 1)
        require(len(raw) == meta.st_size and sha256(raw).hexdigest() == pin, "different cutover record")
    result = document(raw)
    require(raw == canonical(result), "noncanonical cutover record")
    return result


def _verify(inputs, comparison, final, closing):
    report = document(inputs["tip"])
    services = inputs["ordinary_after"]
    fleet.window.verify_final(final, report, services)
    fleet.check_closing(closing, report)
    fleet.validate_release(inputs["release"], {u: final[u]["peerSha256"] for u in PORTS}, comparison)
    for unit, row in comparison.items():
        service = services[unit]
        require(service["launcherSha256"] == bundle.service_unit.PINS[unit][1]
                and service["activationAllowed"] is service["deploymentAuthorized"] is False,
                "different ordinary launcher or permissions")
        require(same(row["reader"]["importEpoch"], final[unit]["importEpoch"]), "different cutover import")


class Archive:
    def __init__(self, parent):
        private_directory(parent)
        self.parent = parent
        self.path = self.receipt = None

    def begin(self, channels, readers, original, node, seeder, release, activation, observation):
        require(self.path is None and set(channels) == set(readers) == set(PORTS), "wrong or reused archive")
        commit = next(iter(channels.values())).commit
        require(re.fullmatch("[0-9a-f]{40}", commit) and int(commit, 16)
                and all(c.commit == commit for c in (*channels.values(), *readers.values())),
                "mixed operations commits")
        comparison = {u: c.comparison for u, c in channels.items()}
        fleet.validate_release(release, {u: c.peer for u, c in channels.items()}, comparison)
        require(all(same(c.epoch, comparison[u]["reader"]["importEpoch"]) for u, c in channels.items()),
                "changed CLI import")
        pending = dict(**FLAGS, operations=commit, comparison=comparison, release=release, units=list(channels),
                       activation=activation, original=original.hex(), node=node, seeder=seeder,
                       profile=observation["profile"].hex(), tip=observation["tip"].hex(), review=observation["review"])
        self.pending = digest(pending)
        self.operations = commit
        self.path = Path(mkdtemp(prefix="mad2-attempt-", dir=self.parent))
        sync_directory(self.parent)
        store(self.path, "intent.json", pending)

    def host(self, unit, result):
        require(unit in PORTS and result["unit"] == unit and self.receipt is None, "wrong archive service")
        store(self.path, unit + ".json", result)

    def rejections(self, reasons):
        require(reasons and set(reasons) <= set(PORTS) and self.receipt is None
                and all(code in fleet.FAILURES or code == "unconfirmed" for code in reasons.values()),
                "invalid rejection record")
        store(self.path, "rejections.json", reasons)

    def finish(self, final, closing, results, inputs):
        require(not (self.path / "rejections.json").exists(), "rejected attempt")
        require(self.receipt is None and set(results) == set(PORTS), "wrong or completed archive")
        receipt = dict(**FLAGS, intent=self.pending, hosts={u: digest(row) for u, row in results.items()},
                       final=final, closing=closing)
        # Check durable bytes before publishing a completion record. A failed
        # write, stale service or missing reply leaves no usable receipt.
        restored = _replay(self.path, receipt, self.operations, inputs["release"])
        require(restored == inputs, "cutover replay disagrees")
        store(self.path, "receipt.json", receipt)
        pin = digest(receipt)
        load(self.path, "receipt.json", pin)
        self.receipt = pin


def _replay(root, receipt, operations, release):
    require(set(receipt) == set(FLAGS) | {"intent", "hosts", "final", "closing"}
            and same({k: receipt[k] for k in FLAGS}, FLAGS)
            and set(receipt["hosts"]) == set(PORTS), "wrong cutover receipt")
    pending = load(root, "intent.json", receipt["intent"])
    require(same({k: pending[k] for k in FLAGS}, FLAGS) and pending["operations"] == operations
            and same(pending["release"], release) and len(pending["units"]) == 4
            and set(pending["units"]) == set(PORTS), "different cutover source or release")
    rows = {u: load(root, u + ".json", receipt["hosts"][u]) for u in pending["units"]}
    fleet.check_results(rows, pending["activation"])
    snapshot = dict(tip=bytes.fromhex(pending["tip"]), profile=bytes.fromhex(pending["profile"]),
                    review=pending["review"])
    inputs = fleet.checked_inputs(bytes.fromhex(pending["original"]), pending["node"], pending["seeder"],
                                  release, pending["activation"], snapshot, rows)
    _verify(inputs, pending["comparison"], receipt["final"], receipt["closing"])
    return inputs


def restore(root, expected, *, operations, release):
    """Rebuild running.collect keyword arguments only after checking independent pins."""
    receipt = load(root, "receipt.json", expected)
    return _replay(root, receipt, operations, release)
