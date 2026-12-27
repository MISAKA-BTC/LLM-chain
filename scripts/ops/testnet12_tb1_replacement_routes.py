"""Read-only T12 incident review. No transport, listener, grants or key creation.

Inputs are independently observed public custody exports, the native-reviewed
unsigned roster and a pinned copy of the four hosts' two live directories.
The return value is an offline comparison for a possible primary port handoff.
It is NOT a dual-holder configuration or permission to replace either service.
"""
from hashlib import sha256, sha3_512
from ipaddress import IPv4Address

# (bond, worker host, owner host) in original seat order for this fleet only.
SEATS = ((7, 1, 1), (0, 0, 0), (5, 2, 2), (6, 3, 1))
PURPOSES = ('EXEC', 'PANEL', 'ROLE')


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def binary(value, size):
    require(type(value) is str and len(value) == size * 2, 'field length')
    raw = bytes.fromhex(value)
    require(raw.hex() == value and any(raw), 'noncanonical or empty field')
    return raw


def channel(raw):
    return sha3_512(b'MISAKA/TB1/common-role/channel-key/v2' + raw).hexdigest()


def export(keys):
    require(set(keys) == {'algorithm', 'signingKeyHex', 'endpointKey', 'channels'}
            and keys['algorithm'] == 'ML-DSA-87', 'unexpected key format')
    channels = keys['channels']
    require(tuple(c['purpose'] for c in channels) == PURPOSES
            and all(set(c) == {'purpose', 'publicKeyHex', 'commitment'} for c in channels),
            'incorrect channel order')
    raw = [binary(k, 2592) for k in [keys['signingKeyHex'], *(c['publicKeyHex'] for c in channels)]]
    ids = [channel(k) for k in raw]
    require(ids == [keys['endpointKey'], *(c['commitment'] for c in channels)], 'key commitment')
    return raw, ids


def review(roster, pinned_sha256, candidates, prior, existing, owners, partial, hosts, *, partial_sha256):
    """Never derive pinned_sha256 from the supplied custody export."""
    require(len(roster) == 41728 and sha256(roster).hexdigest() == pinned_sha256, 'roster mismatch')
    require(len(candidates) == len(prior) == len(hosts) == 4
            and len(existing) == 32 and len(owners) == 8, 'incomplete public inventory')
    require(len(partial) == 3045 and sha256(partial).hexdigest() == partial_sha256
            and partial[:64] == prior[0][:64] and partial[64:128] != prior[0][64:128]
            and partial[256:261] == bytes((1, 0, 0, 0, 2)), 'wrong expired registration')
    used = {channel(binary(pub, 2592)) for pub in owners}
    used.update(binary(key, 64).hex() for key in existing)
    require(len(used) == 40, 'old key collision')
    used.add(channel(partial[261:2853]))
    used.update(partial[j:j+64].hex() for j in range(2853, 3045, 64))
    incumbent, proposed = {}, {}
    for i, (bond, worker, _) in enumerate(SEATS):
        row, old = candidates[i], prior[i]
        require(all(type(row[k]) is int for k in ('seat', 'bond', 'host'))
                and (row['seat'], row['bond'], row['host']) == (i, bond, worker), 'seat routing')
        require(len(old) == 3045 and old[:128] == prior[0][:128]
                and old[260] == i and int.from_bytes(old[256:260], 'little') == bond
                and existing[8*i:8*i+4] == [channel(old[261:2853]),
                                          *(old[j:j+64].hex() for j in range(2853, 3045, 64))],
                'old selected binding')
        raw, ids = export(row['keys'])
        require(len(set(ids)) == 4 and used.isdisjoint(ids), 'reused key')
        used.update(ids)
        digest = sha3_512(b'MISAKA/TB1/successor-duty-keys/v1' + old[:64] + old[260:261]
                          + old[128:260] + raw[0] + bytes.fromhex(''.join(ids[1:]))).digest()
        require(roster[10432*i:10432*(i+1)] == digest + b''.join(raw), 'different reviewed seat')
        h = hosts[worker]
        require(type(h['host']) is int and h['host'] == worker, 'worker inventory')
        ip = h['primary']['listen'].split(':')[0]
        require(IPv4Address(ip).is_global and not IPv4Address(ip).is_multicast, 'public IPv4 required')
        for offset, kind, port in ((0, 'primary', 28446), (4, 'standby', 28447)):
            directory = h[kind]
            require(set(directory) == {'listen', 'endpoints'} and directory['listen'] == f'{ip}:{port}',
                    'unexpected listener')
            incumbent[existing[8*i+offset]] = directory['listen']
        proposed[ids[0]] = h['primary']['listen']
    require(len(set(incumbent.values())) == 8 and all(h[k]['endpoints'] == incumbent
            for h in hosts for k in ('primary', 'standby')), 'incumbent route conflict')
    return {worker: dict(listen=hosts[worker]['primary']['listen'], endpoints=proposed.copy())
            for _, worker, _ in SEATS}
