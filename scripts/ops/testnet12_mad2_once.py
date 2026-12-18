"""Prepare one authenticated request for one fixed first-enrollment action."""
from hashlib import sha256
import hmac
import signal
import sys
import zipfile

import testnet12_mad2_endpoint as endpoint
from testnet12_mad2_service_reader import IntegratedReview, same
from testnet12_mad2_payments import canonical, document, require


def route(host, pins, expected, action, slot):
    require(action in ("review", "owner", "issue", "install"), "not a first enrollment action")
    endpoint.check_route(host, action, pins, expected)
    if action == "owner":
        endpoint.issuer.owner_path(host, slot)
    else:
        require(slot is None, "unexpected owner slot")


def frame(key, raw):
    # One fresh 32-byte binding per SSH command, never a wallet or committee key.
    require(len(key) == 32 and isinstance(raw, bytes) and 0 < len(raw) <= endpoint.LIMIT,
            "invalid one-shot input")
    return hmac.digest(key, raw, "sha256") + raw


def serve(policy, stream, out):
    cfg = policy["route"]
    route(**cfg)
    host, action = cfg["host"], cfg["action"]
    pins, expected = cfg["pins"], cfg["expected"]
    prepared = IntegratedReview(endpoint.issuer.UNITS[host], **pins)
    require(same(prepared.first, expected), "changed initial service")
    out.write(canonical(dict(ready=sha256(canonical(policy)).hexdigest())) + b"\n")
    out.flush()
    data = stream.read(32 + endpoint.LIMIT + 1)
    if not data:
        return
    raw = data[32:]
    require(hmac.compare_digest(data, frame(bytes.fromhex(policy["binding"]), raw)), "request binding changed")
    req = document(raw)
    require(isinstance(req, dict) and canonical(req) == raw, "invalid one-shot request")
    if action == "owner":
        require(type(req["slot"]) is int and req["slot"] == cfg["slot"], "wrong prepared owner")
    if action == "install":
        answer = endpoint.first.execute(host, pins, expected, raw, prepared=prepared)
    else:
        answer = endpoint.issuer.execute(host, pins, expected, action, raw, prepared=prepared)
    require(isinstance(answer, bytes) and 0 < len(answer) <= endpoint.LIMIT, "invalid one-shot answer")
    out.write(answer)


def main():
    signal.alarm(900)
    with zipfile.ZipFile(sys.argv[0]) as archive:
        serve(document(archive.read("policy.json")), sys.stdin.buffer, sys.stdout.buffer)
