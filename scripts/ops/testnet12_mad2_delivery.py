"""Move one checked Linux set over authenticated SSH. No checkout, service or DB changes."""
from hashlib import sha256
import subprocess

import testnet12_mad2_artifacts as artifacts
import testnet12_mad2_transport as t

require = t.require


class Delivery:
    def __init__(self, commit, sessions):
        require(set(sessions) == set(t.HOSTS) and len({s[-1] for s in sessions.values()}) == 4,
                "need four different authenticated hosts")
        self.sessions = {h: tuple(s) for h, s in sessions.items()}
        self.files = t.sources(commit, artifacts=True)

    def _call(self, host, action, pins, *, sizes=None, receipt=None, payload=None):
        artifacts.validate(pins)
        service = t.UNITS[host]
        policy = dict(unit=service, action=action, pins=pins, sizes=sizes, receipt=receipt)
        archive = t.pack(self.files, policy, artifacts=True)
        # Send the zip separately. Never concatenate or cache a second release on disk.
        with subprocess.Popen([*self.sessions[host], t.command(archive)], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE) as child:
            try:
                child.stdin.write(archive)
                child.stdin.flush()
                data, _ = child.communicate(payload, timeout=900)
            except BaseException:
                child.kill()
                child.wait()
                raise
            require(child.returncode == 0, f"{host} {action} unconfirmed, inspect before retry")
        if action == "export":
            return data
        row = t.document(data)
        require(row["unit"] == service and row["action"] == action and row["pins"] == pins
                and row["deploymentAuthorized"] is False and (sizes is None or row["sizes"] == sizes)
                and (action == "ordinary" or row["active"] is True), "wrong release response")
        return row

    def ordinary(self, pins):
        return {host: self._call(host, "ordinary", pins) for host in t.HOSTS}

    def deliver(self, pins, receipt, ordinary, *, existing=()):
        """Call after restoration and independent build review. Reconcile any partial fleet explicitly."""
        require(set(existing) <= set(t.HOSTS), "unknown previous destination")
        require(set(ordinary) == set(t.UNITS.values()) and all(
            row["unit"] == name and row["result"] and row["signingAllowed"] is False
            and row["result"]["unit"] == name and row["result"]["signingAuthorized"] is False
            and row["result"]["activationAllowed"] is False and row["result"]["successorCompared"] is False
            for name, row in ordinary.items()), "four running ordinary services required")
        reviews = {t.canonical({k: v for k, v in row["result"].items() if k != "unit"})
                   for row in ordinary.values()}
        require(len(reviews) == 1, "ordinary views disagree")
        sizes = self._call("seat5", "manifest", pins, receipt=receipt)["sizes"]
        require(set(sizes) == set(artifacts.NAMES) and all(type(k) is int and 0 < k <= 1 << 30
                                                        for k in sizes.values()), "invalid release sizes")
        for host in t.HOSTS:
            if host in existing:
                self._call(host, "verify", pins, sizes=sizes)
        if set(existing) != set(t.HOSTS):
            data = self._call("seat5", "export", pins, sizes=sizes, receipt=receipt)
            require(len(data) == sum(sizes.values()), "wrong export length")
            offset = 0
            for name in artifacts.NAMES:
                end = offset + sizes[name]
                require(sha256(memoryview(data)[offset:end]).hexdigest() == pins[name], "wrong export digest")
                offset = end
            for host in t.HOSTS:
                if host not in existing:
                    self._call(host, "receive", pins, sizes=sizes, payload=data)
        return {host: self._call(host, "verify", pins, sizes=sizes) for host in t.HOSTS}
