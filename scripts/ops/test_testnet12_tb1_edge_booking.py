import unittest
from hashlib import blake2b
from struct import pack

from testnet12_tb1_edge_booking import draft, digest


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


class Booking(unittest.TestCase):
    def test_unsigned(self):
        args = fixture()
        files, plan, fee_id = draft(**args)
        self.assertEqual([name for _,name in files], [e['packet'] for e in plan['entries']])
        self.assertEqual(plan['entries'][0]['packet'], 'edge-booking-'+digest(next(iter(files.values())))+'.packet')
        self.assertEqual(fee_id, '51577f4db7c8d8687b6da75599a010affa119c8ca08e1b56b6653ee10db1aacd3bd8d6722b9370e658ffe9c560a456433ef7e7d80ec1ebbac33e8d47aacc2e7b')
        self.assertNotIn('fee_plan', args['policy'])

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


if __name__ == '__main__':
    unittest.main()
