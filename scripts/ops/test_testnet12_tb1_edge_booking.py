import unittest
from hashlib import blake2b
from struct import pack

from testnet12_tb1_edge_booking import draft, digest, service_commitment, consistency


def fixture():
    genesis, owner, paid, payer = (f'{i:02x}'*64 for i in range(1,5))
    net = blake2b(pack('<Q',8)+b'devnet-1'+bytes.fromhex(genesis),
                  key=b'misaka-palw/attempt-v2/network-domain/v1').hexdigest()
    installed = dict(network='devnet-1', build=dict(privateIntegrationConfig=True), bondCount=8, shortCourtProfile=False,
                     genesis=genesis, consensusParamsId='05'*32, consensusScheduleId='06'*32)
    roots = [dict(transactionId='07'*64, index=i) for i in range(3)]
    policy = dict(genesis=genesis, network=net, consensus_params='05'*32, consensus_schedule='06'*32, payer=payer,
                  change_recipient=payer, authorized_sources=roots, maximum_actions=3, maximum_fee_per_action_sompi=20,
                  maximum_total_fees_sompi=60, maximum_reserved_input_sompi=300)
    coins = [dict(outpoint=p, utxoEntry=dict(amount=100, scriptPublicKey='000076c440'+payer+'88a6')) for p in roots]
    lane = dict(start_edges=2, phase_edges=[12,4,4,4], rates=[4]*4, first_freeze=28, max_edges=32, freeze_lead_daa=1)
    return dict(installed=installed, policy=policy, coins=coins, occupied=[], role=lane, total_cap=40,
                funding=(owner,[('duty-key-1.packet',b'role')],[[5,6,[1]*9]]),
                paid=(lane,lane,(paid,[('paid.packet',b'paid')],[[6,7,[2]*9]])))


class NativeQuotation(unittest.TestCase):
    def test_private_node_commitments(self):
        # misaka-rfc12-private-node d6eb328e6d, ordinary eight-bond devnet.
        phases = [
            [0, 12399, 23109, 49596, 49596, 128, 1048576, 65536, 0],
            [0, 12531, 23241, 50124, 50124, 128, 1048576, 65536, 0],
            [0, 12263, 22973, 49052, 49052, 128, 1048576, 65536, 0],
            [0, 12330, 23040, 49320, 49320, 128, 1048576, 65536, 0],
        ]
        vectors = [
            (1, 112, 122, [1, 7563, 18273, 30252, 30252, 8192, 67108864, 65536, 0],
             "db280ca3c0b2f4b154f63412620ef6725beb628f4fc33ddb7a1e14e2d0eb43b24687e63be8a5f9b539fa92958278c4ef144743f0eb68ab17bd370e34cbc82620"),
            (4, 150, 160, [1, 0, 0, 0, 0, 128, 1048576, 65536, 0],
             "2b90e2ab8cf7267e942feaf936845e3562ed7ef5a91e30074004952f9c0cdf171dfeab9ebaee6bc3c08320037eea07870cc73e507c4e5ef90feafc1df807db05"),
            (170, 280, 310, [1, 7727, 18437, 30908, 30908, 4096, 33554432, 65536, 0],
             "90a380b329a263733422252a1054ca6cab630ad0aa5ffcfaaf7b7a215c717517d97537014ce118adff751bc1150949f115cb0601f6c0a4e3db2e4fccc6543a80"),
        ]
        for index, (start, freeze, limit, last, expected) in enumerate(vectors):
            lane = dict(start_edges=start, phase_edges=[48, 16, 16, 16], rates=[1]*4,
                        first_freeze=freeze, max_edges=limit, freeze_lead_daa=4)
            self.assertEqual(service_commitment(index, lane, phases + [last]), expected)


class Booking(unittest.TestCase):
    def test_unsigned(self):
        args = fixture()
        files, plan, fee_id = draft(**args)
        self.assertEqual([name for _,name in files], [e['packet'] for e in plan['entries']])
        self.assertEqual(plan['entries'][0]['packet'], 'edge-booking-'+digest(next(iter(files.values())))+'.packet')
        self.assertEqual(fee_id, '51577f4db7c8d8687b6da75599a010affa119c8ca08e1b56b6653ee10db1aacd3bd8d6722b9370e658ffe9c560a456433ef7e7d80ec1ebbac33e8d47aacc2e7b')
        self.assertNotIn('fee_plan', args['policy'])

    def test_consistency_mandate(self):
        args = fixture()
        role = args['funding'][1]
        paid = args['paid'][2][1]
        role[0] = consistency(2, 1, 3)
        with self.assertRaises(ValueError):
            draft(**args)
        paid[0] = consistency(0, 3, 1)
        files, plan, _ = draft(**args)
        self.assertEqual(list(files.values())[1:], [b'TB1CFQ01\x02\x01\x03', b'TB1CFQ01\x00\x03\x01'])
        self.assertEqual(plan['entries'][1]['packet'], 'edge-consistent-2-1-3.packet')
        for invalid in (consistency(2, 0, 1), (paid[0][0], role[0][1]), ('edge-consistent-0-3-1.packet', b'bad')):
            paid[0] = invalid
            with self.assertRaises(ValueError):
                draft(**args)
        for spec in ((3, 1, 2), (0, 4, 1), (0, 0, True), (-1, 0, 2)):
            with self.assertRaises(ValueError):
                consistency(*spec)

    def test_denied(self):
        for change in (lambda a:a['occupied'].append(a['coins'][2]['outpoint']),
                       lambda a:a['coins'].__setitem__(2,a['coins'][0]),
                       lambda a:a['coins'][1]['utxoEntry'].update(scriptPublicKey='bad'),
                       lambda a:a['policy'].update(maximum_total_fees_sompi=59),
                       lambda a:a['policy'].update(maximum_reserved_input_sompi=299),
                       lambda a:a['installed'].update(network='testnet-12'),
                       lambda a:a['funding'][1].append(('../a.packet',b'x')),
                       lambda a:a['role'].update(rates=[1]*4),
                       lambda a:a['funding'][2].clear()):
            args=fixture()
            change(args)
            with self.assertRaises(ValueError):
                draft(**args)


class Sponsor(unittest.TestCase):
    def test_separate_signed_scope(self):
        from testnet12_tb1_edge_booking import sponsor_plan
        args = fixture()
        args['funding'][1][0] = consistency(2, 1, 3)
        args['paid'][2][1][0] = consistency(1, 0, 3)
        resident = dict(genesis=args['installed']['genesis'], payer='09'*64,
                        authorized_sources=[dict(transactionId='08'*64, index=0)])
        files, fees, terms = sponsor_plan(3, resident, **args)
        self.assertEqual(terms['fee_plan'], draft(**args)[-1])
        self.assertEqual(len(files), len(fees['entries']))
        for change in (dict(payer=terms['payer']), dict(genesis='11'*64),
                       dict(authorized_sources=terms['authorized_sources'][:1])):
            with self.assertRaises(ValueError):
                sponsor_plan(3, dict(resident, **change), **args)
        for change in (dict(fee_plan='00'*64), dict(confirmed_change={}),
                       dict(authorized_sources=terms['authorized_sources']+resident['authorized_sources'])):
            with self.assertRaises(ValueError):
                sponsor_plan(3, resident, **dict(args, policy=dict(terms, **change)))
        args['paid'][2][1][0] = consistency(0, 3, 1)
        with self.assertRaises(ValueError):
            sponsor_plan(3, resident, **args)

    def test_staging_rechecks_signed_terms_and_preserves_resident(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory
        from unittest.mock import Mock, patch
        import testnet12_tb1_edge_booking as booking
        from testnet12_mad2_payments import retained, canonical
        from testnet12_tb1_continuous_setup import POLICY, FILES
        args = fixture()
        args['funding'][1][0] = consistency(2, 1, 3)
        args['paid'][2][1][0] = consistency(0, 2, 3)
        resident = dict(genesis=args['installed']['genesis'], payer='09'*64, authorized_sources=[])
        bundle = booking.sponsor_plan(3, resident, **args)
        files, plan, policy = bundle
        args['edge_review'] = object()
        signed = canonical(dict(terms=policy))
        auth = Mock()
        def inspect(action, kind, terms, raw):
            self.assertEqual(action, 'inspect')
            return dict(signaturesVerified=kind == POLICY,
                        authorityId=policy['fee_plan'] if kind != POLICY else 'aa'*64), raw
        auth.call.side_effect = inspect
        with TemporaryDirectory() as td, patch.object(booking, 'sponsor_plan', return_value=bundle):
            holder = Path(td).resolve()
            original = canonical(dict(terms=resident))
            retained(holder / FILES[POLICY], original)
            root = holder / ('edge-sponsor-' + args['funding'][0])
            root.mkdir(mode=0o700)
            seed = root / 'ready-fee.seed'
            seed.symlink_to(holder / FILES[POLICY])
            with self.assertRaises(ValueError):
                booking.stage_sponsor(holder, auth, 3, signed, **args)
            seed.unlink()
            retained(seed, bytes(32))
            with self.assertRaises(ValueError):
                booking.stage_sponsor(holder, auth, 3, original, **args)
            auth.call.side_effect = lambda *a: (dict(authorityId=policy['fee_plan'], signaturesVerified=False), b'')
            with self.assertRaises(ValueError):
                booking.stage_sponsor(holder, auth, 3, signed, **args)
            self.assertFalse((root/'common-fees.json').exists())
            auth.call.side_effect = inspect
            for _ in range(2):
                report = booking.stage_sponsor(holder, auth, 3, signed, **args)
                self.assertFalse(report['nativeAdmissionConfirmed'])
                self.assertEqual((holder / FILES[POLICY]).read_bytes(), original)
                self.assertEqual((root/'common-fees.json').read_bytes(), canonical(plan))
                for (owner, name), packet in files.items():
                    self.assertEqual((root/('approved-'+owner)/name).read_bytes(), packet)


if __name__ == '__main__':
    unittest.main()
