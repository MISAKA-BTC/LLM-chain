use super::super::tests::{h, terms};
use super::*;
use crate::{
    hashing::{
        sighash::{Mldsa87SigHashReusedValuesUnsync, calc_mldsa87_signature_hash},
        sighash_type::SIG_HASH_ALL,
    },
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_spk},
    palw_state_v2::{PalwDeltaEntryV2, fast_cycle::tests::lease_fixture},
    tx::{PopulatedTransaction, Transaction, TransactionInput, TransactionOutput, UtxoEntry},
};
use libcrux_ml_dsa::ml_dsa_87::portable as mldsa;

mod transfer;

fn sign_sponsor(tx: &mut Transaction, coin: &UtxoEntry) {
    let actor = mldsa::generate_key_pair([160; 32]);
    let pk: &[u8; MLDSA87_PUBKEY_LEN] = actor.verification_key.as_ref();
    let digest = calc_mldsa87_signature_hash(
        &PopulatedTransaction::new(tx, vec![coin.clone()]),
        0,
        SIG_HASH_ALL,
        &Mldsa87SigHashReusedValuesUnsync::new(),
    );
    let signature = mldsa::sign(&actor.signing_key, digest.as_byte_slice(), b"kaspa-pq-v2/tx/mldsa87", [160; 32]).unwrap();
    let script = &mut tx.inputs[0].signature_script;
    script.push(0x4d);
    script.extend_from_slice(&((MLDSA87_SIGNATURE_LEN + 1) as u16).to_le_bytes());
    script.extend_from_slice(signature.as_ref());
    script.extend_from_slice(&[SIG_HASH_ALL.to_u8(), 0x4d]);
    script.extend_from_slice(&(MLDSA87_PUBKEY_LEN as u16).to_le_bytes());
    script.extend_from_slice(pk);
    tx.finalize();
}

fn contract() -> Funding {
    Funding {
        input: TransactionOutpoint::new(h(21), 4),
        payer: h(22),
        amount: 1000,
        recipients: [h(23), h(24), h(25), h(26)],
        credits: [40, 70, 50, 30],
        native_fee: 10,
        endpoints: [h(30), h(31), h(32), h(33)],
    }
}

#[test]
fn w12_custody_sponsor_all_signature_binds_payload_amounts_change_and_fee() {
    let actor = mldsa::generate_key_pair([160; 32]);
    let pk: &[u8; MLDSA87_PUBKEY_LEN] = actor.verification_key.as_ref();
    let payer = kaspa_hashes::blake2b_512_address_payload(pk);
    let f = Funding { payer, ..contract() };
    let coin = UtxoEntry::new(f.amount, p2pkh_mldsa87_spk(payer.as_byte_slice()), 100, true);
    assert_eq!(f.change(200).unwrap(), 800);
    assert!(f.change(199).is_err());
    for bad in [
        Funding { native_fee: u64::MAX, ..f },
        Funding { credits: [0, 1, 2, 3], ..f },
        Funding { amount: 200, ..f },
        Funding { recipients: [h(24); 4], ..f },
        Funding { endpoints: [h(31); 4], ..f },
    ] {
        assert!(bad.change(u64::MAX).is_err());
    }
    for funded in [true, false] {
        let mut outputs = Vec::new();
        if funded {
            for (&recipient, &credit) in f.recipients.iter().zip(&f.credits) {
                outputs.push(TransactionOutput::new(credit, p2pkh_mldsa87_spk(recipient.as_byte_slice())));
            }
        }
        outputs.push(TransactionOutput::new(if funded { 800 } else { 990 }, coin.script_public_key.clone()));
        let mut tx = Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(f.input, vec![], MAX_TX_IN_SEQUENCE_NUM, 1)],
            outputs,
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![91; 128],
        );
        sign_sponsor(&mut tx, &coin);
        let check = |tx: &Transaction, fee, daa, funding: Option<&Funding>| {
            let v = ValidatedTransaction::new(PopulatedTransaction::new(tx, vec![coin.clone()]), fee);
            verify_spend(&v, &[91; 128], daa, 10, funding.map(|f| (f, 200)))
        };
        let proof = funded.then_some(&f);
        assert_eq!(check(&tx, 10, 110, proof).unwrap(), f.input);
        assert!(check(&tx, 10, 109, proof).is_err());
        assert!(check(&tx, 11, 110, proof).is_err());
        assert!(check(&tx, 10, 110, (!funded).then_some(&f)).is_err());
        let mut changed = tx.clone();
        changed.payload[0] ^= 1;
        changed.finalize();
        assert!(check(&changed, 10, 110, proof).is_err());
        let mut changed = tx.clone();
        changed.outputs.last_mut().unwrap().value += 1;
        changed.finalize();
        assert!(check(&changed, 10, 110, proof).is_err());
        if funded {
            let mut changed = tx.clone();
            changed.outputs.swap(0, 1);
            changed.finalize();
            assert!(check(&changed, 10, 110, proof).is_err());
        }
        tx.inputs[0].signature_script[3] ^= 1;
        tx.finalize();
        assert!(check(&tx, 10, 110, proof).is_err());
    }
}

#[test]
fn w12_custody_payment_reopens_the_same_obligation_receipt_and_routes() {
    let actors: [_; 4] = std::array::from_fn(|i| mldsa::generate_key_pair([i as u8 + 161; 32]));
    let keys: Keys = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
    let (_, mut s, lease, _) = lease_fixture(keys, CycleLeaseV1::RESIDENT);
    let duty = s.fast_cycle_lease(lease).unwrap().unwrap();
    let f = Funding { recipients: duty.seats.map(|(owner, _)| owner), ..contract() };
    let mut c = Capacity {
        parent: s.last_point().unwrap().block,
        root: s.state_root(),
        assignment: duty.lease.role_assignment,
        network: duty.lease.network,
        owners: f.recipients,
        lease: Some(lease),
        funding: f.id(),
        fee_sompi: 200,
        until_ms: duty.lease.coverage_until_ms,
        ..terms()
    };
    c.routes = f.routes(&s, &c).unwrap();
    struct View(Vec<TransactionOutpoint>, Option<Funding>);
    impl UtxoView for View {
        fn get(&self, input: &TransactionOutpoint) -> Option<UtxoEntry> {
            if let Some(f) = self.1.filter(|f| f.input == *input) {
                return Some(UtxoEntry::new(f.amount, p2pkh_mldsa87_spk(f.payer.as_byte_slice()), 10, false));
            }
            self.0.contains(input).then(|| UtxoEntry::new(1_000_000, p2pkh_mldsa87_spk(&[20; 64]), 10, false))
        }
    }
    let mut view = View(duty.seats.map(|(_, bond)| bond.0).to_vec(), None);
    assert!(f.check_parent(&s, &c, 122, 10, &view).is_err());
    view.1 = Some(Funding { amount: f.amount + 1, ..f });
    assert!(f.check_parent(&s, &c, 122, 10, &view).is_err());
    view.1 = Some(f);
    f.check_parent(&s, &c, 122, 10, &view).unwrap();
    assert!(f.check_parent(&s, &Capacity { root: h(88), ..c }, 122, 10, &view).is_err());
    assert!(f.check_parent(&s, &Capacity { obligation: h(88), ..c }, 122, 10, &view).is_err());
    view.0.pop();
    assert!(f.check_parent(&s, &c, 122, 10, &view).is_err());
    let signatures: Signatures = std::array::from_fn(|i| {
        mldsa::sign(&actors[i].signing_key, c.id().as_byte_slice(), CAPACITY_CONTEXT, [0; 32]).unwrap().as_slice().try_into().unwrap()
    });
    let grant = SignedCapacity { terms: c, signatures };
    s.kernel_route.as_mut().unwrap().aux.insert((TABLE, c.key()), borsh::to_vec(&grant).unwrap());
    let read_supply = |s: &PalwChainStateV2| selected_capacity(s, c.rules, c.model, c.opening, c.lane, c.lease, c.max_bytes);
    assert!(read_supply(&s).is_err());
    let receipt = Receipt {
        funding: f,
        grant: c.id(),
        transaction: f.transaction_id(&s, &c).unwrap(),
        model: c.model,
        opening: c.opening,
        lane: c.lane,
        lease: c.lease,
        accepted: fast_vss::PhaseCutV1 { block: h(98), daa_score: 122, blue_score: 122, clock_ms: duty.accepted_clock_ms },
    };
    s.last_point = Some(PalwBlockContextV2 { block: h(98), daa_score: 122, blue_score: 122, subsidy: 0 });
    let raw = borsh::to_vec(&receipt).unwrap();
    let k = key(&c);
    let mut reader = NativeWireReaderV1::new(raw.as_slice(), raw.len() as u64);
    scan(&k, &mut reader).unwrap().unwrap();
    assert_eq!(reader.remaining(), 0);
    s.kernel_route.as_mut().unwrap().aux.insert((TABLE, k.clone()), raw.clone());
    assert_eq!(read_supply(&s).unwrap(), c.max_bytes);
    let changes = [
        PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: c.key(), old: None, new: Some(borsh::to_vec(&grant).unwrap()) },
        PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k.clone(), old: None, new: Some(raw) },
    ];
    assert!(check_replay(&s, &changes[1..]).is_err());
    check_replay(&s, &changes).unwrap();
    let expected = Some((c.network, c.genesis, c.book));
    check_snapshot(&s, expected).unwrap();
    s.last_point.as_mut().unwrap().block = h(97);
    assert!(check_replay(&s, &changes).is_err());
    let other = Receipt { transaction: h(96), ..receipt };
    s.kernel_route.as_mut().unwrap().aux.insert((TABLE, k.clone()), borsh::to_vec(&other).unwrap());
    assert!(check_snapshot(&s, expected).is_err());
    assert!(read_supply(&s).is_err());
    let mut damaged = receipt;
    damaged.funding.endpoints.swap(0, 1);
    s.kernel_route.as_mut().unwrap().aux.insert((TABLE, k), borsh::to_vec(&damaged).unwrap());
    assert!(read_supply(&s).is_err());
    assert!(check_snapshot(&s, expected).is_err());
}
