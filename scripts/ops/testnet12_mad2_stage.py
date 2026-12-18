"""Prepare inert MAD2 launchers on the ordinary hosts. No unit edits, starts or signatures.

Use authenticated local invocations. After staging, collect fresh ordinary
service observations for match(). A match is not a cutover authorization.
"""
from hashlib import sha256
import os
import re
from tempfile import NamedTemporaryFile

import testnet12_mad2_bundle as bundle
import testnet12_mad2_dispatch as dispatch
from testnet12_mad2_fleet import compare, PORTS
from testnet12_mad2_handoff import check_local_sample, check_tip, first, launch, require, same
from testnet12_mad2_payments import private_directory, sync_directory


def _record(preview, release, digest):
    return dict(review=preview, release=release, source=bundle.SOURCE, launcherSha256=digest,
                deploymentAuthorized=False, activationAllowed=False, signingAuthorized=False)


def stage(unit, prior, release, preview, tip, *, prepared=None, phase=None):
    """Keep a content-addressed, non-executable copy, never the active start path."""
    require(unit in PORTS and preview["unit"] == unit and sha256(tip).hexdigest() == prior["tip"]
            and prior["tip"] == preview["tipSha256"], "wrong unit or tip receipt")
    report = first.document(tip)
    state = bundle.service_unit.observe(unit, integrated=False)
    require(state["pid"] > 1 and state["generation"], "ordinary service unavailable")
    private_directory(bundle.ROOT)
    require(not os.path.lexists(bundle.ROOT / "start-mad2"), "prior integrated launcher; reconcile")
    script, identity, boundary = bundle.prepare(unit, prior, release, preview["launcherPreviewSha256"],
                                                 prepared=prepared)
    check_tip(report, boundary)
    if unit == launch.IBM:
        dispatch.prepare_empty()
    data = script.encode()
    digest = sha256(data).hexdigest()
    path = bundle.ROOT / ("preview-" + digest)
    with NamedTemporaryFile(dir=bundle.ROOT) as tmp:
        tmp.write(data)
        tmp.flush()
        os.fsync(tmp.fileno())
        try:
            os.link(tmp.name, path)
        except FileExistsError:
            pass
    sync_directory(bundle.ROOT)
    launch.check_file(path, digest)
    meta = path.stat()
    require(meta.st_uid == os.geteuid() and meta.st_nlink == 1 and meta.st_mode & 0o7777 == 0o600,
            "unsafe staged script")
    # Read the actual parent and template last. Any earlier preview can become stale
    # during the two decodes or while copying the script.
    sample = check_local_sample(unit, prior["node"], report, prepared=prepared, phase=phase)
    expected = dict(unit=unit, sourceCommit=launch.CANDIDATE, binarySha256=prior["node"],
                    seederSha256=prior["seeder"], profileSha256=prior["profile"], nativeSha256=prior["native"],
                    tipSha256=prior["tip"], localSample=sample, launcherPreviewSha256=preview["launcherPreviewSha256"],
                    activationDaa=boundary["activation_daa"], **identity, diagnosticOnly=True,
                    deploymentAuthorized=False, activationAllowed=False, crossingVerified=False)
    require(same(preview, expected) and same(state, bundle.service_unit.observe(unit, integrated=False)),
            "changed ordinary preview or service")
    if unit == launch.IBM:
        dispatch.empty_inbox()
    return _record(expected, release, digest)


def match(rows, before, previews, after, *, release, **inputs):
    """Return only the launcher pins, indexed by host for running.collect."""
    compare(before, previews, after, **inputs)
    require(set(rows) == set(PORTS) and set(release) == {"kaspad", "misaka", "misaka-dnsseeder"},
            "incomplete release or service set")
    scripts = {}
    for preview in previews:
        unit = preview["unit"]
        row = rows[unit]
        digest = row["launcherSha256"]
        require(same(row, _record(preview, release, digest)), "different staged host or release")
        scripts[unit] = digest
    pins = list(scripts.values()) + list(release.values())
    require(len(set(pins)) == 7 and all(re.fullmatch("[0-9a-f]{64}", pin) and int(pin, 16) for pin in pins),
            "duplicate or invalid integration pin")
    return scripts
