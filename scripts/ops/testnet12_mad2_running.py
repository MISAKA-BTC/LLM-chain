"""Read-only check of a standalone MAD2 successor after its reviewed launcher is installed."""
import argparse
from hashlib import sha256, sha3_512
import json
import re
import subprocess
import sys

import testnet12_mad2_follow as follow
from testnet12_mad2_fleet import compare
from testnet12_mad2_handoff import launch, require, reviewed_script, same
from testnet12_ordinary_service import PORTS, profile_observation


def inspect(unit, node, seeder, profile, native, launcher):
    script, identity, stage = reviewed_script(unit, node, seeder, profile, native)
    require(sha256(script.encode()).hexdigest() == launcher, "different reviewed launcher")
    path = launch.NEW / "start-mad2"
    checkpoint = (launch.previous.CHECKPOINT + identity["params"]).partition("=")[2]
    args = launch.capture(script)

    def read():
        launch.check_file(path, launcher)
        pid, live = launch._live_arguments(unit, launch.NEW, path, checkpoint)
        require(live == args, "MAD2 service arguments changed")
        return pid, profile_observation(unit, pid, live, identity)

    pid, service = read()
    launch.check_file(launch.NEW / "kaspad", node, launch.CANDIDATE)
    launch.check_file(launch.NEW / f"mad2-{profile}.json", profile)
    require(same(read(), (pid, service)), "MAD2 service changed")
    return dict(unit=unit, sourceCommit=launch.CANDIDATE, binarySha256=node, seederSha256=seeder,
                profileSha256=profile, nativeSha256=native, launcherSha256=launcher, **identity,
                activationDaa=stage["activation_daa"], service=service, diagnosticOnly=True,
                activationAllowed=False, deploymentAuthorized=False, signingAuthorized=False)


def successor_peers(ordinary, observed, launchers, release):
    """Use the authenticated per-host bundle.inspect results before opening new RPC readers."""
    from testnet12_mad2_bundle import SOURCE
    require(set(ordinary) == set(observed) == set(launchers) == set(PORTS), "incomplete restart mapping")
    old_peers = {r["service"]["peer"] for r in ordinary.values()}
    old_generations = {r["service"]["generationSha256"] for r in ordinary.values()}
    require(len(old_peers) == len(old_generations) == 4, "ambiguous original service")
    result = {}
    for unit, row in observed.items():
        old, svc = ordinary[unit]["service"], row["service"]
        require(row["unit"] == unit and row["sourceCommit"] == SOURCE
                and row["launcherSha256"] == launchers[unit]
                and row["binarySha256"] == release["kaspad"] and row["cliSha256"] == release["misaka"]
                and row["seederSha256"] == release["misaka-dnsseeder"]
                and row["diagnosticOnly"] is True and row["activationAllowed"] is False
                and row["deploymentAuthorized"] is row["signingAuthorized"] is False, "different restart unit")
        require(svc["peer"] and svc["peer"] not in old_peers and svc["generationSha256"] not in old_generations
                and re.fullmatch("[0-9a-f]{64}", svc["generationSha256"])
                and svc["appdirSha256"] == old["appdirSha256"] and svc["archivalFlag"] is old["archivalFlag"]
                and svc["jsonAndBorshOwned"] is True and svc["externalWalOverride"] is False
                and follow.uint(svc["importEpoch"]) and same(svc["importEpoch"], old["importEpoch"]),
                "different storage, import or stale process")
        result[unit] = sha256(svc["peer"].encode()).hexdigest()
    require(len(set(result.values())) == len({r["service"]["generationSha256"] for r in observed.values()}) == 4,
            "duplicate restart identity")
    return result


def collect(peers, models, services, previews, *, ordinary_before, ordinary_after, tip, pins, original, profile, native,
            release=None, launchers=None, submission=None, preconnected=False, restart_observations=None):
    """Bracket the live follow reader with local inspections using the pre-reviewed four previews."""
    compare(ordinary_before, previews, ordinary_after, pins=pins, original=original, profile=profile,
            native=native, tip=tip)
    identity, stage = follow.check_inputs(original, native, pins["native"], profile, pins["profile"])
    common = dict(sourceCommit=launch.CANDIDATE, binarySha256=pins["node"], seederSha256=pins["seeder"],
                  profileSha256=pins["profile"], nativeSha256=pins["native"], **identity,
                  activationDaa=stage["activation_daa"], diagnosticOnly=True, activationAllowed=False,
                  deploymentAuthorized=False)
    require((release is None) == (launchers is None), "partial integration pins")
    if release is not None:
        from testnet12_mad2_bundle import SOURCE
        require(set(release) == {"kaspad", "misaka", "misaka-dnsseeder"} and set(launchers) == set(PORTS)
                and len(set(release.values()) | set(launchers.values())) == 7
                and all(re.fullmatch("[0-9a-f]{64}", h) and int(h, 16)
                        for h in [*release.values(), *launchers.values()]), "wrong integrated release or launcher set")
        common.update(sourceCommit=SOURCE, binarySha256=release["kaspad"], cliSha256=release["misaka"],
                      seederSha256=release["misaka-dnsseeder"])
    restarted = None
    if restart_observations is not None:
        require(release is not None and preconnected is True, "need authenticated integrated readers")
        restarted = successor_peers(ordinary_after, restart_observations, launchers, release)
    before = services()
    if restarted is not None:
        require(same(before, restart_observations), "changed since restart inspection")
    require(set(before) == set(PORTS), "missing successor service")
    observations = {}
    for row in previews:
        unit = row["unit"]
        svc = before[unit]["service"]
        prior = row["localSample"]
        old = ordinary_before[unit]["service"]
        require(svc["appdirSha256"] == old["appdirSha256"] and svc["archivalFlag"] is old["archivalFlag"],
                "changed storage configuration")
        launcher = launchers[unit] if launchers is not None else row["launcherPreviewSha256"]
        require(same(before[unit], dict(common, unit=unit, launcherSha256=launcher,
                                        service=svc, signingAuthorized=False)), "different successor")
        require(svc["jsonAndBorshOwned"] is True and svc["externalWalOverride"] is False
                and follow.uint(svc["importEpoch"]) and svc["importEpoch"] == prior["importEpoch"]
                and sha256(svc["peer"].encode()).hexdigest() == (prior["peerSha256"] if restarted is None else restarted[unit])
                and re.fullmatch("[0-9a-f]{64}", svc["generationSha256"])
                and svc["generationSha256"] != prior["generationSha256"], "wrong successor service")
        observations[svc["peer"]] = svc["importEpoch"]
    require(len(observations) == 4 and len({r["service"]["generationSha256"] for r in before.values()}) == 4,
            "duplicate successor service")
    # check_inputs matched the exact successor bytes to the predeployment
    # profile pin. Bind the owner audit to that descriptor, not an RPC claim.
    stage_id = sha3_512(follow.DOMAIN + follow.encoded(stage)).hexdigest()
    if submission is not None:
        require(release is not None and follow.uint(submission["importEpoch"])
                and submission["importEpoch"] == before[launch.IBM]["service"]["importEpoch"],
                "first submission requires the original integrated issuer epoch")
    if preconnected:
        import testnet12_mad2_recheck as recheck
        require(preconnected is True and release is not None, "need integrated services")
        report = recheck.collect(peers, identity, stage, models, before, submission=submission)
        require(report["history"]["stageId"] == stage_id, "wrong committed stage")
    else:
        report = follow.collect(peers, identity, stage, models, owner_stage_id=stage_id, submission=submission)
    require(same(before, services()), "successor changed during RPC reads")
    for side in ("before", "after"):
        nodes = report[side]["nodes"]
        require(len(nodes) == 4 and same({n["peer"]: n["importEpoch"] for n in nodes}, observations),
                "different successor RPC peers")
    return dict(report, matchedServices=4, serviceObservations=before, deploymentAuthorized=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--unit", required=True, choices=sorted(PORTS))
    for name in ("node", "seeder", "profile", "native", "launcher"):
        parser.add_argument(f"--{name}-sha256", required=True, dest=name)
    try:
        print(json.dumps(inspect(**vars(parser.parse_args())), sort_keys=True))
    except (OSError, ValueError, RuntimeError, KeyError, TypeError, IndexError, subprocess.SubprocessError) as exc:
        print("MAD2 service inspection refused", type(exc).__name__, file=sys.stderr)
        sys.exit(1)
