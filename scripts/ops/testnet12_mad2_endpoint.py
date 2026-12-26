"""Single-use local T12 endpoint. No listener, shell, arbitrary CLI or key paths."""
from hashlib import sha256
import sys
import zipfile

import testnet12_mad2_ballots as ballots
import testnet12_mad2_bundle as bundle
import testnet12_mad2_cli_compat as compat
import testnet12_mad2_dispatch as first
import testnet12_mad2_issuer as issuer
from testnet12_mad2_payments import canonical, document, require

LIMIT = 2 << 20
ORDINARY = ("ordinary", "compare")
ACTIONS = ("model-prior", "review", "owner", "issue", "ballot", "model-fees", "model-dispatch", "assignment", "assignment-submit")
IBM_ONLY = ("model-prior", "issue", "model-fees", "model-dispatch", "assignment", "assignment-submit", "install", "sealed", "native", "model-receipt")


def check_route(host, action, pins, expected):
    require(host in issuer.HOSTS and action in (*ORDINARY, *ACTIONS, "inspect", "install", "sealed", "native", "model-receipt")
            and (host == "IBM" or action not in IBM_ONLY), "wrong T12 endpoint")
    if action in ORDINARY:
        require(set(pins) == {"node", "release"} and expected is None
                and (pins["release"] is None) == (action == "ordinary"), "wrong ordinary comparison")
    else:
        require(set(pins) == {"prior", "release", "preview", "launcher"}, "missing deployment pins")
        if action in ("inspect", "native"):
            require(expected is None, "unexpected service override")
        else:
            require(isinstance(expected, dict) and expected["unit"] == issuer.UNITS[host]
                    and expected["sourceCommit"] == bundle.SOURCE and expected["launcherSha256"] == pins["launcher"]
                    and expected["binarySha256"] == pins["release"]["kaspad"]
                    and expected["cliSha256"] == pins["release"]["misaka"]
                    and expected["seederSha256"] == pins["release"]["misaka-dnsseeder"]
                    and expected["profileSha256"] == pins["prior"]["profile"]
                    and expected["nativeSha256"] == pins["prior"]["native"], "different reviewed service")


def execute(policy, raw):
    """The reviewed policy is inside the checksum-pinned archive, separate from stdin."""
    require(len(raw) <= LIMIT and sha256(raw).hexdigest() == policy["requestSha256"], "different request")
    host, action = policy["host"], policy["action"]
    pins, expected = policy["pins"], policy["expected"]
    check_route(host, action, pins, expected)
    unit = issuer.UNITS[host]
    if action in ORDINARY:
        tracked = None if raw == b"{}" else document(raw)
        if tracked is not None:
            require(compat.balances.digest(tracked) == compat.balances.QUERY, "unexpected reward query")
        require(tracked is not None or action == "ordinary", "comparison requires reward checks")
        state = bundle.service_unit.observe(unit, integrated=False)
        ballots.check_seat(host, issuer.HOSTS.index(host))
        bundle.launch.check_file(issuer.MANIFEST, issuer.carriers.SERVICE_MANIFEST)
        bundle.launch.check_file(issuer.CANDIDATE, issuer.carriers.CANDIDATE)
        require(state["pid"] > 1 or action == "ordinary", "stopped ordinary node")
        result = None
        extra = {}
        if state["pid"] > 1:
            try:
                result = compat.compare(unit, pins["node"], release=pins["release"], tracked=tracked)
            except compat.balances.Rejected as exc:
                return canonical(dict(unit=unit, rejected=str(exc), signingAllowed=False))
            if tracked is not None:
                extra["reader"] = result.pop("reader")
        require(bundle.same(state, bundle.service_unit.observe(unit, integrated=False)), "changed ordinary service")
        return canonical(dict(unit=unit, result=result, signingAllowed=False, **extra))
    if action == "inspect":
        require(raw == b"{}", "inspection takes no inputs")
        return canonical(bundle.inspect(unit, pins["prior"], pins["release"], pins["preview"], pins["launcher"]))
    if action == "native":
        return first.read_native(host, raw)
    if action == "model-receipt":
        from testnet12_mad2_model_receipt import read_install
        return read_install(host, pins, expected, raw)
    if action == "sealed":
        return first.read_signed(host, pins, expected, raw)
    if action == "install":
        return first.execute(host, pins, expected, raw)
    require(action in ACTIONS, "unsupported operation")
    return issuer.execute(host, pins, expected, action, raw)


def main():
    with zipfile.ZipFile(sys.argv[0]) as archive:
        policy = document(archive.read("policy.json"))
    answer = execute(policy, sys.stdin.buffer.read(LIMIT+1))
    require(isinstance(answer, bytes) and 0 < len(answer) <= LIMIT, "invalid endpoint answer")
    sys.stdout.buffer.write(answer)
