"""Synthetic public inputs for the offline incident review. No node or keys."""
from hashlib import sha256, sha3_512
import unittest

from testnet12_tb1_replacement_routes import PURPOSES, SEATS, channel, review


def key(i):
    return bytes([i]) * 2592


class Routes(unittest.TestCase):
    def setUp(self):
        roster = bytearray()
        self.hosts = [dict(host=h) for h in range(4)]
        routes = {}
        self.old = [channel(key(i)) for i in range(1, 33)]
        self.owners = [key(i).hex() for i in range(33, 41)]
        self.partial = bytes([1])*64 + bytes(192) + bytes([1, 0, 0, 0, 2]) + key(41) + bytes(192)
        self.partial_pin = sha256(self.partial).hexdigest()
        self.rows, self.prior = [], []
        for i, (bond, host, _) in enumerate(SEATS):
            for j, field in enumerate(('primary', 'standby')):
                addr = f'8.8.8.{host+1}:{28446+j}'
                routes[self.old[i*8+4*j]] = addr
                self.hosts[host][field] = dict(listen=addr, endpoints=routes)
            old = bytes([1])*128 + bytes([i+1])*128 + bond.to_bytes(4,'little') + bytes([i])
            self.prior.append(old + key(1+i*8) + bytes.fromhex(''.join(self.old[i*8+1:i*8+4])))
            raw = [key(51+i*4+j) for j in range(4)]
            channels = [dict(purpose=p, publicKeyHex=k.hex(), commitment=channel(k))
                        for p,k in zip(PURPOSES, raw[1:])]
            keys = dict(algorithm='ML-DSA-87', endpointKey=channel(raw[0]),
                        signingKeyHex=raw[0].hex(), channels=channels)
            self.rows.append(dict(seat=i, bond=bond, host=host, keys=keys))
            body = old[:64] + old[260:] + old[128:260] + raw[0]
            roster += sha3_512(b'MISAKA/TB1/successor-duty-keys/v1' + body
                               + b''.join(bytes.fromhex(channel(k)) for k in raw[1:])).digest()
            roster += b''.join(raw)
        self.raw = bytes(roster)
        self.pin = sha256(roster).hexdigest()

    def run_review(self):
        return review(self.raw, self.pin, self.rows, self.prior, self.old,
                      self.owners, self.partial, self.hosts, partial_sha256=self.partial_pin)

    def test_workers_not_owners_or_seat_order(self):
        result = self.run_review()
        for row, host in zip(self.rows, [1,0,2,3]):
            directory = result[host]
            self.assertEqual(directory['listen'], self.hosts[host]['primary']['listen'])
            self.assertEqual(directory['endpoints'][row['keys']['endpointKey']], directory['listen'])
            self.assertEqual(len(directory['endpoints']), 4)
            self.assertTrue(set(self.old).isdisjoint(directory['endpoints']))
            self.assertEqual(directory['endpoints'], result[0]['endpoints'])
        result[0]['endpoints'].clear()
        self.assertEqual(len(result[1]['endpoints']), 4)
        self.assertEqual(len(self.hosts[0]['primary']['endpoints']), 8)

    def test_old_ownership_and_partial_are_excluded(self):
        for i in (1, 5, 33, 41):
            self.rows[0]['keys'].update(endpointKey=channel(key(i)), signingKeyHex=key(i).hex())
            with self.assertRaisesRegex(ValueError, 'reused'):
                self.run_review()

    def test_expired_bond_body_changed(self):
        self.partial = self.partial[:-1] + b'X'
        with self.assertRaisesRegex(ValueError, 'expired registration'):
            self.run_review()

    def test_wrong_host(self):
        self.rows[3]['host'] = 1
        with self.assertRaisesRegex(ValueError, 'seat routing'):
            self.run_review()

    def test_wrong_roster(self):
        self.raw = self.raw[:-1] + b'X'
        with self.assertRaisesRegex(ValueError, 'roster'):
            self.run_review()
        self.pin = sha256(self.raw).hexdigest()
        with self.assertRaisesRegex(ValueError, 'reviewed seat'):
            self.run_review()

    def test_role_cannot_replace_panel(self):
        self.rows[2]['keys']['channels'].reverse()
        with self.assertRaisesRegex(ValueError, 'order'):
            self.run_review()

    def test_old_directory_change(self):
        self.hosts[3]['standby']['endpoints'] = {}
        with self.assertRaisesRegex(ValueError, 'route conflict'):
            self.run_review()

    def test_listener_in_use_by_other_host(self):
        for kind in ('primary', 'standby'):
            self.hosts[1][kind]['listen'] = self.hosts[2][kind]['listen']
        with self.assertRaisesRegex(ValueError, 'route conflict'):
            self.run_review()

    def test_old_binding_mismatch(self):
        self.prior.reverse()
        with self.assertRaisesRegex(ValueError, 'old selected'):
            self.run_review()
