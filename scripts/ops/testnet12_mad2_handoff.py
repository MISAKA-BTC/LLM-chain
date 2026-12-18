"""Review one T12 MAD2 launcher in memory. No installation, signing or service changes."""
import argparse
from contextlib import closing
from hashlib import sha256
import json
import re
from pathlib import Path
import subprocess
import sys

import testnet12_ordinary_launcher as launch
import testnet12_mad2_tip as tip_reader
from testnet12_ordinary_service import PORTS
from testnet12_mad2_follow import check_inputs, first, gate, require


def check_tip(report, stage):
    """Bind the proposed parent to a normal four-peer sample, never the old kernel-only view."""
    before, after = report["before"], report["after"]
    start, _, scores = gate.selected_snapshot(before)
    finish, _, _ = gate.selected_snapshot(after)
    require(start <= finish and len(set(scores.values())) == 1 and same(before["nodes"], after["nodes"])
            and same(before["checkpoint"], after["checkpoint"]) and type(report["matchingPeers"]) is int
            and report["matchingPeers"] == 4
            and report["diagnosticOnly"] is True and report["atomicSnapshot"] is False
            and report["crossingVerified"] is report["activationAllowed"] is report["signingAuthorized"] is False,
            "inconsistent_tip_observation")
    cp = before["checkpoint"]
    root = report["nativePostStateRoot"]
    require(gate.digest64(root) and stage["adoption_anchor"] == dict(
        block=cp["block"], daa_score=cp["daa"], blue_score=cp["blue"], palw_state=root),
        "wrong_selected_post_state_or_parent")
    # A later child cannot reuse this anchor once a non-crossing child is selected.
    # Recheck the actual template, even if the selected block has not moved.
    candidate = report.get("candidate")
    tip_reader.check_candidate(candidate, cp, root, next(iter(scores.values())))
    activation = stage["activation_daa"]
    require(gate.uint(activation) and gate.ORIGINAL_SERVICE_END <= cp["daa"] < activation
            and activation <= candidate["daa"] < activation + first.SERVICE_DURATION,
            "template_does_not_cross_mad2_boundary")
    rows = report["history"]
    require(rows == gate.history_counts({}) and all(type(v) is int for v in rows.values()),
            "missing_or_used_history")


def same(a, b):
    return json.dumps(a, sort_keys=True, allow_nan=False) == json.dumps(b, sort_keys=True, allow_nan=False)


def check_views(report):
    expected = {k: report[k] for k in ("nativePostStateRoot", "candidate", "history", "courtRows", "kernel")}
    nodes = report["before"]["nodes"]
    wanted = [dict(peer=n["peer"], importEpoch=n["importEpoch"], **expected) for n in nodes]
    require(same(report["peerViews"], wanted), "individual_tip_views_differ")
    return expected


class OrdinaryReview:
    """Single-worker reuse of an already reconstructed script, never a cached RPC observation."""
    def __init__(self, unit, node_sha):
        self.unit, self.node = unit, node_sha
        self.before = launch.inspect_running(unit, launch.CANDIDATE, node_sha)
        path = launch.NEW / "start-candidate"
        launch.check_file(path, self.before["launcherSha256"])
        raw = path.read_bytes()
        require(sha256(raw).hexdigest() == self.before["launcherSha256"], "changed ordinary script")
        self.script = raw.decode()
        self.args = launch.capture(self.script)
        self.verify(unit, node_sha)

    def verify(self, unit, node_sha):
        from testnet12_ordinary_service import observation
        require((unit, node_sha) == (self.unit, self.node), "different ordinary host")
        # Rehash both binaries, template, original profile and declarations.
        # Only the shell transformations of the identical inputs were done ahead of time.
        launch.source_inputs(unit, launch.CANDIDATE, node_sha)
        pin = self.before["launcherSha256"]
        require(sha256(self.script.encode()).hexdigest() == pin, "changed ordinary review")
        launch.check_file(launch.NEW / "start-candidate", pin)
        pid, args = launch.live_arguments(unit, launch.NEW)
        require(args == self.args, "changed live arguments")
        service = observation(unit, pid, args)
        require(same(service, self.before["service"]) and launch.live_arguments(unit, launch.NEW) == (pid, args)
                and same(service, observation(unit, pid, args)), "changed ordinary peer or process")
        return dict(self.before, service=service)


def check_local_sample(unit, node_sha, report, *, prepared=None, phase=None):
    """Bracket a fresh local post-state and Kernel read with process and RPC ownership checks."""
    def inspect():
        if prepared is not None:
            return prepared.verify(unit, node_sha)
        return launch.inspect_running(unit, launch.CANDIDATE, node_sha)
    if phase:
        phase("local_before")
    local = inspect()
    service = local["service"]
    expected = check_views(report)
    nodes = report["before"]["nodes"]
    matches = [n for n in nodes if n["peer"] == service["peer"] and n["importEpoch"] == service["importEpoch"]]
    require(len(matches) == 1, "unknown_peer_or_changed_import")
    with closing(tip_reader.WsRpc(port=PORTS[unit], timeout=120)) as rpc:
        opts = {"phase": phase} if phase else {}
        observed = tip_reader.sample(rpc, matches[0], report["before"]["checkpoint"], False, **opts)
    if phase:
        phase("local_after")
    require(same(observed, expected), "local_tip_view_changed")
    require(same(local, inspect()), "local_service_changed")
    return dict(peerSha256=sha256(service["peer"].encode()).hexdigest(),
                generationSha256=service["generationSha256"], importEpoch=service["importEpoch"])


def preview(unit, ordinary, args, profile, digest, params):
    """Derive a preview only from an independently reconstructed ordinary launcher."""
    old = str(launch.OLD / "profile.json")
    require(ordinary.count(old) == 2 and ordinary.count("profile.json") == 2, "unexpected_profile_references")
    replace = launch.previous.replace_once
    script = replace(ordinary, launch.previous.PROFILE, digest).replace(old, str(profile))
    expected = list(args)
    def change_arg(prefix, prior, next_value):
        matches = [i for i, a in enumerate(expected) if a.partition(b"=")[0] == prefix]
        require(len(matches) == 1 and expected[matches[0]] == prior, "unexpected_prior_argument")
        expected[matches[0]] = next_value

    flag = b"--override-params-file"
    change_arg(flag, flag + b"=" + old.encode(), flag + b"=" + str(profile).encode())
    checkpoint = launch.previous.CHECKPOINT + params
    if unit == launch.IBM:
        prior = launch.previous.NEW_CHECKPOINT
        script = replace(script, prior, checkpoint)
        change_arg(b"--trusted-checkpoint", prior.encode(), checkpoint.encode())
    else:
        require(all(a.partition(b"=")[0] != b"--trusted-checkpoint" for a in args), "unexpected_checkpoint")
    if unit == launch.RELAY:
        # The installed unit can still supply the previous ID. Preserve the two
        # accepted inputs to the ordinary guard and change only its export.
        export = f"export {launch.ENV_CHECKPOINT}="
        script = replace(script, export + launch.CURRENT_CHECKPOINT + "\n",
                         export + checkpoint.partition("=")[2] + "\n")
    require(launch.capture(script) == expected, "unrelated_argument_changed")
    return script


def reviewed_script(unit, node_sha, seeder_sha, digest, native_sha, *, prepared=None):
    require(all(re.fullmatch("[0-9a-f]{64}", v) and int(v, 16)
                for v in (node_sha, seeder_sha, digest, native_sha)), "invalid_digest")
    if prepared is None:
        template, inputs = launch.source_inputs(unit, launch.CANDIDATE, node_sha)
        args = launch.capture(template)
        ordinary = launch.transform(unit, template, node_sha, args, inputs)
        ordinary_args = [a for a in args if a != b"--yes"]
    else:
        prepared.verify(unit, node_sha)
        ordinary, ordinary_args = prepared.script, prepared.args
    launch.check_file(launch.NEW / "start-candidate", sha256(ordinary.encode()).hexdigest())
    profile = launch.NEW / f"mad2-{digest}.json"
    seeder = launch.NEW / "misaka-dnsseeder"
    launch.check_file(seeder, seeder_sha, launch.CANDIDATE)
    launch.check_file(profile, digest)
    old = (launch.OLD / "profile.json").read_bytes()
    raw = profile.read_bytes()
    # Recompute the native IDs from the very same file the launcher would use.
    native = subprocess.run([str(seeder), "--network-id", "testnet-12", "--check-profile",
                             "--override-params-file", str(profile)], check=True, timeout=60,
                            env={"PATH": "/usr/bin:/bin"}, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout
    identity, stage = check_inputs(old, native, native_sha, raw, digest)
    script = preview(unit, ordinary, ordinary_args, profile, digest, identity["params"])
    launch.check_file(profile, digest)
    launch.check_file(seeder, seeder_sha, launch.CANDIDATE)
    return script, identity, stage


def review(unit, node_sha, seeder_sha, digest, native_sha, tip):
    script, identity, stage = reviewed_script(unit, node_sha, seeder_sha, digest, native_sha)
    check_tip(tip, stage)
    current = check_local_sample(unit, node_sha, tip)
    return dict(unit=unit, localSample=current, sourceCommit=launch.CANDIDATE, binarySha256=node_sha, seederSha256=seeder_sha,
                profileSha256=digest, nativeSha256=native_sha, **identity,
                launcherPreviewSha256=sha256(script.encode()).hexdigest(), activationDaa=stage["activation_daa"],
                diagnosticOnly=True, deploymentAuthorized=False, activationAllowed=False, crossingVerified=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--unit", required=True, choices=sorted(launch.TEMPLATES))
    for name in ("node", "seeder", "profile", "native", "tip"):
        parser.add_argument(f"--{name}-sha256", required=True)
    parser.add_argument("--tip", type=Path, required=True, help="Existing four-peer MAD2 tip observation")
    args = parser.parse_args()
    try:
        raw = args.tip.read_bytes()
        require(sha256(raw).hexdigest() == args.tip_sha256, "wrong_tip_receipt")
        result = review(args.unit, args.node_sha256, args.seeder_sha256, args.profile_sha256,
                        args.native_sha256, first.document(raw))
        print(json.dumps(dict(result, tipSha256=args.tip_sha256), sort_keys=True))
    except (OSError, ValueError, RuntimeError, KeyError, TypeError, IndexError, subprocess.SubprocessError) as exc:
        print("MAD2 launcher review refused:", type(exc).__name__, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
