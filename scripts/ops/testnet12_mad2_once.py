"""Prepare one authenticated request for one fixed enrollment, model proposal or vote action."""
from hashlib import sha256
import hmac
import signal
import sys
import zipfile

import testnet12_mad2_endpoint as endpoint
from testnet12_mad2_service_reader import IntegratedReview, same
from testnet12_mad2_payments import canonical, document, gate, require


PRIOR = ("IBM", "model-prior", None)
FEES = ("IBM", "model-fees", None)
DISPATCH = ("IBM", "model-dispatch", None)


def model_routes(model):
    """Preapprove one stage. Seat custody for a ballot differs from bond ownership."""
    common = {"stage", "registration", "deadline"}
    require(isinstance(model, dict) and common <= set(model) and gate.digest64(model["registration"])
            and gate.uint(model["deadline"]) and model["deadline"] > 0, "wrong registered term")
    routes = {PRIOR, FEES, DISPATCH}
    if model["stage"] == "proposal":
        require(set(model) == common | {"proposalId"} and gate.digest64(model["proposalId"]),
                "wrong model proposal")
    else:
        require(model["stage"] == "vote" and set(model) == common | {"anchor", "commitment", "generation", "yes", "slots"}
                and gate.digest64(model["anchor"]) and gate.digest64(model["commitment"])
                and gate.uint(model["generation"]) and type(model["yes"]) is bool, "wrong ballot decision")
        slots = model["slots"]
        require(type(slots) is list and len(slots) == 3 and all(type(i) is int and 0 <= i < 4 for i in slots)
                and slots == sorted(set(slots)), "wrong prepared quorum")
        routes.update((endpoint.issuer.HOSTS[i], "ballot", i) for i in slots)
    return routes


def check_model(model, action, slot, req):
    """Check the agreed operation on both ends, even before entering the issuer."""
    require(gate.digest64(req["tip"]), "invalid model tip")
    if action == "model-prior":
        require(all(same(req[k], model[k]) for k in ("stage", "registration", "deadline"))
                and req["acceptedChild"] == model.get("anchor", model["registration"]),
                "different prepared predecessor")
        return
    if action == "ballot":
        expected = {k: model[k] for k in ("anchor", "commitment", "generation", "deadline", "registration", "yes")}
        require(same(req, dict(expected, slot=slot, tip=req["tip"])), "different prepared ballot")
        return
    payment = req["payment"] if action == "model-dispatch" else req
    require(req["tip"] == payment["tip"] and all(same(model[k], payment[k])
            for k in ("stage", "registration", "deadline")), "different model stage or term")
    terms = payment["terms"]
    if model["stage"] == "proposal":
        require(same(terms, dict(proposalId=model["proposalId"], deadlineExclusive=model["deadline"])),
                "different prepared proposal")
    else:
        require(terms["anchor"] == model["anchor"] and terms["expectedCommitment"] == model["commitment"]
                and terms["yes"] is model["yes"] and terms["operation"]["action"] == "assemble"
                and same([row["slot"] for row in terms["operation"]["votes"]], model["slots"]),
                "different prepared quorum or decision")


def route(host, pins, expected, action, slot, model=None):
    if model is not None:
        require((type(slot) is int if action == "ballot" else slot is None)
                and (host, action, slot) in model_routes(model), "unapproved model route")
        endpoint.check_route(host, action, pins, expected)
        return
    if action in ("assignment", "assignment-submit"):
        require(host == "IBM" and slot is None, "wrong assignment route")
        endpoint.check_route(host, action, pins, expected)
        return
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
    if cfg.get("model") is not None:
        check_model(cfg["model"], action, cfg["slot"], req)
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
