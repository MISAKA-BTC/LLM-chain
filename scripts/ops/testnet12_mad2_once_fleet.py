"""Preconnect one set of single-use callbacks for T12 enrollment or one model stage."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from hashlib import sha256
import secrets
from threading import Lock

import testnet12_mad2_once as worker
import testnet12_mad2_transport as transport
from testnet12_mad2_payments import canonical, document, gate, require
from testnet12_mad2_seats import HOSTS, CUSTODY
from testnet12_mad2_window import Channel

UNITS = transport.UNITS
REVIEWS = {(host, "review", None) for host in HOSTS}
OWNERS = {(HOSTS[i], "owner", slot) for slot, i in enumerate(CUSTODY)}
ISSUE = ("IBM", "issue", None)
INSTALL = ("IBM", "install", None)
ROUTES = REVIEWS | OWNERS | {ISSUE, INSTALL}


class Once(Channel):
    command = staticmethod(transport.command)

    def __init__(self, session, files, cfg):
        self.binding = secrets.token_bytes(32)
        policy = dict(route=cfg, binding=self.binding.hex())
        super().__init__(session, transport.pack(files, policy, once=True), sha256(canonical(policy)).hexdigest())

    def send(self, raw):
        reply, _ = self.process.communicate(worker.frame(self.binding, raw), timeout=180)
        require(self.process.returncode == 0 and 0 < len(reply) <= worker.endpoint.LIMIT,
                "unconfirmed outcome, inspect original records")
        return reply


class Attempt:
    def __init__(self, channels, expected, *, model=None):
        self.model = document(canonical(model)) if model is not None else None
        routes = ROUTES if self.model is None else worker.model_routes(self.model)
        require(set(channels) == routes, "missing prepared route")
        self.ballots = {}
        self.payment = None
        self.prior_sha256 = None
        self.channels = channels
        self.expected = {u: canonical(row) for u, row in expected.items()}
        self.done = set()
        self.lock = Lock()
        self.tip = None
        self.failed = False

    def model_order(self, key, req):
        _, action, slot = key
        worker.check_model(self.model, action, slot, req)
        if key == worker.PRIOR:
            return
        require(worker.PRIOR in self.done, "missing model predecessor review")
        if key == worker.FEES:
            require(req.get("priorSha256") == self.prior_sha256, "changed model predecessor")
            if self.model["stage"] == "vote":
                votes = req["terms"]["operation"]["votes"]
                require(sorted(self.ballots) == self.model["slots"]
                        and canonical(votes) == canonical([self.ballots[i] for i in self.model["slots"]]),
                        "missing or changed ballot responses")
            self.payment = canonical({k: v for k, v in req.items() if k not in ("recoverOnly", "priorSha256")})
        elif key == worker.DISPATCH:
            require(worker.FEES in self.done and canonical(req["payment"]) == self.payment,
                    "missing or changed model payment")

    def invoke(self, host, expected, action, raw):
        with self.lock:
            require(not self.failed, "interrupted attempt, inspect original records")
            try:
                req = document(raw)
                require(isinstance(req, dict) and raw == canonical(req)
                        and self.expected[UNITS[host]] == canonical(expected), "different request or service")
                slot = req.get("slot")
                require(type(slot) is int if action in ("owner", "ballot") else "slot" not in req, "unexpected slot")
                key = host, action, slot
                require(key in self.channels, "unavailable or consumed route")
                tip = req["point"]["block"] if key == INSTALL else req["tip"]
                require(gate.digest64(tip) and self.tip in (None, tip), "changed operation tip")
                self.tip = tip
                if self.model is not None:
                    self.model_order(key, req)
                elif key in OWNERS:
                    require(REVIEWS <= self.done and (slot != 3 or ("seat7", "owner", 2) in self.done),
                            "incomplete reviews or concurrent custody")
                elif key == ISSUE:
                    require(OWNERS <= self.done, "incomplete owners")
                elif key == INSTALL:
                    require(ISSUE in self.done, "missing issuance")
                channel = self.channels.pop(key)
            except BaseException:
                self.failed = True
                raise
        try:
            reply = channel.send(raw)
            if key == worker.PRIOR:
                from testnet12_mad2_model_dispatch import prior_reply
                require(reply == canonical(prior_reply(req)), "invalid model predecessor response")
            if action == "ballot":
                row = document(reply)
                worker.endpoint.ballots.signature(row, slot)
        except BaseException:
            with self.lock:
                self.failed = True
            raise
        with self.lock:
            if key == worker.PRIOR:
                self.prior_sha256 = sha256(raw).hexdigest()
            if action == "ballot":
                self.ballots[slot] = row
            self.done.add(key)
        return reply

    def install(self, host, expected, raw):
        return self.invoke(host, expected, "install", raw)


@contextmanager
def connect(commit, sessions, policies, expected, *, model=None):
    """Host-indexed SSH and pins, unit-indexed verified serviceObservations."""
    require(set(sessions) == set(policies) == set(HOSTS) and set(expected) == set(UNITS.values())
            and all(sessions.values()) and len({s[-1] for s in sessions.values()}) == 4, "need four destinations")
    sessions = {h: tuple(s) for h, s in sessions.items()}
    expected = document(canonical(expected))
    routes = {}
    if model is not None:
        model = document(canonical(model))
    for key in sorted(ROUTES if model is None else worker.model_routes(model)):
        host, action, slot = key
        cfg = dict(host=host, action=action, slot=slot, pins=policies[host], expected=expected[UNITS[host]])
        if model is not None:
            cfg["model"] = model
        worker.route(**cfg)
        routes[key] = document(canonical(cfg))
    files = transport.sources(commit, once=True)
    opened = {h: {} for h in HOSTS}

    def start(host):
        for key, cfg in routes.items():
            if key[0] == host:
                opened[host][key] = Once(sessions[host], files, cfg)

    try:
        with ThreadPoolExecutor(4) as pool:
            list(pool.map(start, HOSTS))
        yield Attempt({k: ch for group in opened.values() for k, ch in group.items()}, expected, model=model)
    finally:
        with ThreadPoolExecutor(4) as pool:
            list(pool.map(lambda ch: ch.close(), [ch for group in opened.values() for ch in group.values()]))
