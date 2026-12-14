use super::*;
use crate::{
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_kernel_route_v1::palw_kernel_route_policy_v1,
    pq_accounts::{TABLE, encode, key},
    tx::{PopulatedTransaction, ScriptPublicKey, Transaction, TransactionInput, TransactionOutput},
};
use misaka_pq_auth::account::AccountPolicy;

// Synthetic payload identity supplied only by the test's selected-state fixture.
const PAYLOAD: &[u8] = b"fee fixture";
const TERMS: Terms = Terms { operation: Operation::AuthRecover, nonce: 2, expires_daa: 85, fee_limit: 5 };

fn h(value: u64) -> Hash64 {
    Hash64::from_u64_word(value)
}

struct Parent {
    registry: PalwKernelRouteStateV1,
    ctx: Context,
    entries: Vec<UtxoEntry>,
    locked: Option<u32>,
    payload: &'static [u8],
}

impl SelectedParent for Parent {
    fn registry(&self) -> &PalwKernelRouteStateV1 {
        &self.registry
    }

    fn ordinary_funds(&self, point: &TransactionOutpoint, daa: u64) -> io::Result<Option<UtxoEntry>> {
        if point.transaction_id != h(19) || daa != 85 {
            return Err(io::Error::other("missing selected view"));
        }
        if self.locked == Some(point.index) {
            return Ok(None);
        }
        Ok(self.entries.get(point.index as usize).cloned())
    }

    fn authorized_recovery(&self, payload: &[u8], payer: Hash64, daa: u64) -> io::Result<Context> {
        if payload != self.payload || payer != self.ctx.account.owner || daa != 85 {
            return Err(io::Error::other("no approved recovery for those bytes"));
        }
        Ok(self.ctx)
    }
}

fn fixture(account: AccountPolicy) -> (Parent, Transaction) {
    let network = h(1);
    let mut registry = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(network, h(2)), None, Default::default());
    let address = internal_address(network, account.owner);
    registry.aux.insert((TABLE, key(address)), encode(account).unwrap());
    let ctx = Context {
        network,
        genesis: h(3),
        plan: h(4),
        crypto_generation: 6,
        account,
        pre_enrolled: account,
        allowed: Operation::AuthRecover,
        next_nonce: 2,
        max_fee: 7,
        max_inputs: 2,
        max_outputs: 1,
    };
    let script = p2pkh_mldsa87_spk(&account.owner.as_bytes());
    let entries = vec![UtxoEntry::new(10, script.clone(), 1, false), UtxoEntry::new(20, script.clone(), 2, false)];
    let inputs = (0..2).map(|i| TransactionInput::new(TransactionOutpoint::new(h(19), i), vec![], 7, 1)).collect();
    let outputs = vec![TransactionOutput::new(26, script)];
    let tx = Transaction::new(TX_VERSION, inputs, outputs, 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, PAYLOAD.to_vec());
    (Parent { registry, ctx, entries, locked: None, payload: PAYLOAD }, tx)
}

fn digest(parent: &Parent, tx: &Transaction) -> Result<Hash64, Error> {
    TERMS.digest(parent, &PopulatedTransaction::new(tx, parent.entries.clone()), 85)
}

#[test]
fn detached_fee_covers_actual_transaction_including_payload_and_mass() {
    use fips205::{
        slh_dsa_shake_256s::KG,
        traits::{KeyGen, SerDes, Signer},
    };
    use libcrux_ml_dsa::ml_dsa_87::generate_key_pair;
    use rand::{SeedableRng, rngs::StdRng};
    let ml = generate_key_pair([1; 32]);
    let (pk, sk) = KG::keygen_from_seed(&[2; 32], &[3; 32], &[4; 32]);
    let keys = [ml.verification_key.as_slice(), &pk.into_bytes()].concat();
    let owner = kaspa_hashes::blake2b_512_address_payload(ml.verification_key.as_slice());
    let (payer, _) = AccountPolicy::prepare(h(1), owner, None, &keys, false).unwrap();
    let (mut parent, tx) = fixture(payer);
    let message = digest(&parent, &tx).unwrap();
    let mut rng = StdRng::from_seed([5; 32]);
    let signature =
        sk.try_sign_with_rng(&mut rng, message.as_byte_slice(), misaka_pq_auth::account::recovery_fee::DOMAIN, false).unwrap();
    let verify =
        |p: &Parent, t: &Transaction| TERMS.verify(p, &PopulatedTransaction::new(t, p.entries.clone()), 85, &keys, &signature);
    assert_eq!(verify(&parent, &tx), Ok(4));
    for mutate in [
        (|t: &mut Transaction| t.lock_time += 1) as fn(&mut Transaction),
        |t| t.inputs[0].sig_op_count += 1,
        |t| t.inputs[1].sequence += 1,
        |t| t.outputs[0].value -= 1,
        |t| t.set_mass(123),
    ] {
        let mut changed = tx.clone();
        mutate(&mut changed);
        // Even a stale cached ID must not let the original signature pass.
        assert_eq!(changed.id(), tx.id());
        assert_ne!(digest(&parent, &changed).unwrap(), message);
    }
    let mut changed = tx.clone();
    changed.payload.push(0);
    assert_eq!(verify(&parent, &changed), Err(Error::UnauthorizedPayload));
    parent.payload = b"fee fixture\0";
    assert_eq!(verify(&parent, &changed), Err(Error::Fee(Rejection::InvalidSignature)));
}

#[test]
fn checks_parent_funds_registry_and_standard_change_without_legacy_witnesses() {
    let (mut parent, tx) = fixture(AccountPolicy { owner: h(31), generation: 1, key_commitment: h(33), require_both_for_spend: true });
    assert!(digest(&parent, &tx).is_ok());
    parent.locked = Some(1);
    assert_eq!(digest(&parent, &tx), Err(Error::MissingOrLockedInput));
    parent.locked = None;
    let mut spoof = parent.entries.clone();
    spoof[1].amount += 1;
    assert_eq!(TERMS.digest(&parent, &PopulatedTransaction::new(&tx, spoof), 85), Err(Error::MissingOrLockedInput));

    let mut changed = tx.clone();
    changed.inputs[1].previous_outpoint.transaction_id = h(55);
    assert_eq!(digest(&parent, &changed), Err(Error::MissingOrLockedInput));
    let mut changed = tx.clone();
    changed.inputs[1].signature_script = super::super::MAGIC.to_vec();
    assert_eq!(digest(&parent, &changed), Err(Error::MixedWitness));
    let mut changed = tx.clone();
    changed.subnetwork_id = crate::subnets::SUBNETWORK_ID_NATIVE;
    assert_eq!(digest(&parent, &changed), Err(Error::InvalidCarrier));
    let mut changed = tx.clone();
    changed.outputs[0].script_public_key = ScriptPublicKey::default();
    assert_eq!(digest(&parent, &changed), Err(Error::NonstandardScript));
    changed.outputs[0].script_public_key = p2pkh_mldsa87_spk(&h(99).as_bytes());
    assert_eq!(digest(&parent, &changed), Err(Error::Fee(Rejection::InvalidChange)));
    parent.entries[1].script_public_key = ScriptPublicKey::default();
    assert_eq!(digest(&parent, &tx), Err(Error::NonstandardScript));
    parent.entries[1].script_public_key = p2pkh_mldsa87_spk(&h(99).as_bytes());
    assert_eq!(digest(&parent, &tx), Err(Error::Fee(Rejection::InvalidInput)));
    parent.registry.aux.clear();
    assert_eq!(digest(&parent, &tx), Err(Error::RegistryMismatch));
}
