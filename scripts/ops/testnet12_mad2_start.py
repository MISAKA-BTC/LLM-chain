"""Start one installed unit only after a fresh four-host check and explicit controller request."""
import subprocess
import sys
from zipfile import ZipFile

import testnet12_mad2_install as local
from testnet12_mad2_payments import canonical, document, require


def start(plan, expected, checked):
    unit = plan["unit"]
    require(unit in local.service.PINS and local.frozen.capture.digest(plan) == expected
            and local.same(checked, dict(unit=unit, installed=True, planSha256=expected,
                       launcherSha256=plan["launcher"], effectiveSha256=checked["effectiveSha256"],
                       started=False, activationAllowed=False, signingAuthorized=False, rechecked=True)),
            "missing checked installation")
    local.frozen.check_pair(unit, plan["pair"], plan["barrier"]["pairPins"][unit])
    state = local.service.observe(unit, integrated=True)
    require(state["pid"] == 0 and state["effectiveSha256"] == checked["effectiveSha256"]
            and state["effectiveSha256"] != local.service.PINS[unit][0], "wrong installed unit")
    local.bundle.check_release(plan["release"])
    local.launch.check_file(local.service.START, plan["launcher"])
    prior = plan["prior"]
    local.launch.check_file(local.launch.NEW / f"mad2-{prior['profile']}.json", prior["profile"])
    require(local.service.observe(unit, integrated=True) == state, "changed unit")
    local.stopped(unit, plan["pair"])
    subprocess.run(["systemctl", "start", unit], check=True, timeout=300, stdin=subprocess.DEVNULL)
    live = local.service.observe(unit, integrated=True)
    require(live["pid"] > 0 and live["generation"] and live["restarts"] == 0
            and live["effectiveSha256"] == state["effectiveSha256"], "unconfirmed startup")
    return dict(unit=unit, planSha256=expected, started=True, generation=live["generation"],
                pid=live["pid"], signingAuthorized=False)


if __name__ == "__main__":
    with ZipFile(sys.argv[0]) as archive:
        request = document(archive.read("policy.json"))
    print(canonical(start(**request)).decode())
