"""Preconnect the ten single-use callbacks of one T12 enroll() attempt."""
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
    def __init__(self, channels, expected):
        require(set(channels) == ROUTES, "missing prepared route")
        self.channels = channels
        self.expected = {u: canonical(row) for u, row in expected.items()}
        self.done = set()
        self.lock = Lock()
        self.tip = None
        self.failed = False

    def invoke(self, host, expected, action, raw):
        with self.lock:
            require(not self.failed, "interrupted attempt, inspect original records")
            try:
                req = document(raw)
                require(isinstance(req, dict) and raw == canonical(req)
                        and self.expected[UNITS[host]] == canonical(expected), "different request or service")
                slot = req.get("slot")
                require(type(slot) is int if action == "owner" else "slot" not in req, "unexpected slot")
                key = host, action, slot
                require(key in self.channels, "unavailable or consumed route")
                tip = req["point"]["block"] if key == INSTALL else req["tip"]
                require(gate.digest64(tip) and self.tip in (None, tip), "changed enrollment tip")
                self.tip = tip
                if key in OWNERS:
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
        except BaseException:
            with self.lock:
                self.failed = True
            raise
        with self.lock:
            self.done.add(key)
        return reply

    def install(self, host, expected, raw):
        return self.invoke(host, expected, "install", raw)


@contextmanager
def connect(commit, sessions, policies, expected):
    """Host-indexed SSH and pins, unit-indexed verified serviceObservations."""
    require(set(sessions) == set(policies) == set(HOSTS) and set(expected) == set(UNITS.values())
            and all(sessions.values()) and len({s[-1] for s in sessions.values()}) == 4, "need four destinations")
    sessions = {h: tuple(s) for h, s in sessions.items()}
    expected = document(canonical(expected))
    routes = {}
    for key in sorted(ROUTES):
        host, action, slot = key
        cfg = dict(host=host, action=action, slot=slot, pins=policies[host], expected=expected[UNITS[host]])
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
        yield Attempt({k: ch for group in opened.values() for k, ch in group.items()}, expected)
    finally:
        with ThreadPoolExecutor(4) as pool:
            list(pool.map(lambda ch: ch.close(), [ch for group in opened.values() for ch in group.values()]))
