"""Mirror only the two public TB1 records between separately mounted hosts.

The operator supplies the authenticated transport and independently pins the
same scope at each endpoint. Native holders alone check selection, admission,
signatures and the intent hash. A mirror never grants signing authority.
"""
from dataclasses import dataclass
from hashlib import blake2b
import os

import testnet12_tb1_duty_relay as relay
from testnet12_tb1_duty_relay import require


@dataclass(frozen=True)
class Scope:
    policy: bytes
    network: bytes
    operator: bytes
    bond: bytes
    worker: bytes
    channels: bytes
    limit: int

    def __post_init__(self):
        for value, size in ((self.policy, 64), (self.network, 64), (self.operator, 64),
                            (self.bond, 68), (self.worker, 64), (self.channels, 192)):
            require(type(value) is bytes and len(value) == size and any(value), "invalid duty scope")
        require(type(self.limit) is int and 1 <= self.limit <= relay.MAX_ACTIONS, "invalid binding limit")

    def request(self, proof):
        relay.check_request(proof)
        key = relay.KEY_START
        require(proof[8:72] == self.network and any(proof[72:136])
                and proof[136:200] == self.operator and proof[200:key-1] == self.bond
                and blake2b(proof[key:key+relay.KEY]).digest() == self.worker
                and proof[key+relay.KEY:relay.BODY_END] == self.channels,
                "request outside signed mandate")


def validate(scope, records):
    require(type(records) is dict and len(records) <= scope.limit, "unbounded public duties")
    for action, pair in records.items():
        require(type(action) is str and relay.ID.fullmatch(action) and int(action, 16),
                "noncanonical public action")
        require(type(pair) is tuple and len(pair) == 2 and type(pair[0]) is bytes
                and (pair[1] is None or type(pair[1]) is bytes), "invalid public pair")
        scope.request(pair[0])
        if pair[1] is not None:
            relay.check_packet(*pair)


def _scan(path, root, scope):
    with relay.exchange(path) as current:
        require(os.path.samestat(os.fstat(root), os.fstat(current)), "changed exchange directory")
    require(relay.read(root, "policy-id", 64) == scope.policy, "changed policy pin")
    names = relay.actions(root)
    require(len(names) <= scope.limit, "too many binding actions")
    records = {k: (relay.read(root, k+".request", relay.REQUEST_BYTES),
                   relay.read(root, k+".packet", relay.PACKET_BYTES)) for k in sorted(names)}
    validate(scope, records)
    return records


def snapshot(path, scope):
    with relay.exchange(path) as root:
        return _scan(path, root, scope)


def _delta(worker, owner):
    # A reply must always have an identical original on both hosts. Missing
    # originals, including a stale read, must never be repaired from a reply.
    require(owner.keys() <= worker.keys(), "owner action absent from worker")
    for name, (request, returned) in worker.items():
        proof, reply = owner.get(name, (None, None))
        require(proof == request or name not in owner, "different original requests")
        require(returned is None or returned == reply, "different owner response")


def receive(path, scope, remote, *, side):
    """Receive worker requests on owner, or matching owner replies on worker."""
    require(side in ("worker", "owner"), "invalid endpoint")
    validate(scope, remote)
    with relay.exchange(path) as root:
        local = _scan(path, root, scope)
        owner = side == "owner"
        if owner:
            _delta(remote, local)
        else:
            _delta(local, remote)

        def unchanged():
            require(_scan(path, root, scope) == local, "exchange changed during publication")

        copied = 0
        for name, (request, packet) in sorted(remote.items()):
            if owner and name not in local:
                copied += relay.publish(root, name+".request", request, unchanged)
                local[name] = (request, None)
            elif not owner and packet is not None and local[name][1] is None:
                copied += relay.publish(root, name+".packet", packet, unchanged)
                local[name] = (request, packet)
        # A concurrent native reply can make this check fail after a copy.
        # A new snapshot on the next pass will see the durable record.
        unchanged()
        return copied
