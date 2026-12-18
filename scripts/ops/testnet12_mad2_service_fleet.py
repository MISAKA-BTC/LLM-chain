"""Preconnect the T12 read-only service inspections around running.collect.

Use the same unit-indexed sessions and peer pins as recheck.connect.
Consent commands and signed transactions still use separate one-shot endpoints.
"""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from hashlib import sha256

import testnet12_mad2_transport as transport
from testnet12_mad2_payments import canonical, require
from testnet12_mad2_window import Channel, PORTS


class ServiceChannel(Channel):
    @staticmethod
    def command(blob):
        # systemctl and /proc require host access. Limit the temporary process
        # to local sockets, a private scratch area and read-only host files.
        runner = """systemd-run --quiet --wait --pipe --collect -p ProtectSystem=strict -p PrivateTmp=yes \
 -p NoNewPrivileges=yes -p RuntimeMaxSec=900 -p Nice=12 -p TasksMax=64 \
 -p "RestrictAddressFamilies=AF_UNIX AF_INET" -p IPAddressDeny=any -p IPAddressAllow=localhost \
 /usr/bin/python3 -I -B -S "$p" """
        original = 'python3 -I -B -S "$p"'
        cmd = transport.command(blob)
        require(cmd.count(original) == 1, "unexpected transport command")
        return cmd.replace(original, runner.strip())


def policies(inputs):
    require(set(inputs["launchers"]) == set(PORTS) and len(inputs["previews"]) == 4
            and {r["unit"] for r in inputs["previews"]} == set(PORTS), "wrong integrated set")
    return {r["unit"]: dict(prior=inputs["pins"], release=inputs["release"],
                            preview=r["launcherPreviewSha256"], launcher=inputs["launchers"][r["unit"]])
            for r in inputs["previews"]}


@contextmanager
def connect(commit, sessions, peers, pins):
    require(sessions and set(sessions) == set(peers) == set(pins) and set(peers) <= set(PORTS)
            and len({s[-1] for s in sessions.values()}) == len(set(peers.values())) == len(peers),
            "wrong service destinations")
    ordinary = all(set(p) == {"node"} for p in pins.values())
    require(ordinary or (set(sessions) == set(PORTS) and all(
        set(p) == {"prior", "release", "preview", "launcher"} for p in pins.values())),
        "need four integrated services")
    files = transport.sources(commit, services=True)

    def start(unit):
        cfg = dict(unit=unit, peer=peers[unit], pins=pins[unit])
        return ServiceChannel(sessions[unit], transport.pack(files, cfg, services=True),
                              sha256(canonical(cfg)).hexdigest())

    with ThreadPoolExecutor(4) as pool:
        jobs = {u: pool.submit(start, u) for u in peers}
        try:
            channels = {u: job.result() for u, job in jobs.items()}
            previous = None

            def services():
                nonlocal previous
                results = pool.map(lambda ch: ch.read("inspect"), channels.values())
                rows = dict(zip(channels, results, strict=True))
                for unit, row in rows.items():
                    require(row["unit"] == unit and sha256(row["service"]["peer"].encode()).hexdigest() == peers[unit]
                            and row["deploymentAuthorized"] is row["activationAllowed"] is False,
                            "different service response")
                    if not ordinary:
                        host = next(h for h in transport.HOSTS if transport.UNITS[h] == unit)
                        transport.endpoint.check_route(host, "review", pins[unit], row)
                        require(row["signingAuthorized"] is False, "unexpected signing authority")
                require(previous is None or previous == canonical(rows), "changed service since first read")
                previous = canonical(rows)
                return rows

            yield services
        finally:
            for job in jobs.values():
                if not job.exception():
                    pool.submit(job.result().close)
