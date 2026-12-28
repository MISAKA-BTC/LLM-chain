//! Isolated native transfers after a *finalized* two-stage recovery.
//! Neither the frozen registry entry nor a recovery fee grants this right.
use super::*;
use crate::{hashing::sighash::Mldsa87SigHashReusedValuesUnsync, pq_accounts::native};

const TAG: &[u8; 8] = b"PQWSPN01";
pub const DOMAIN: &[u8] = b"MISAKA/isolated/native/finalized-owner-spend/v1";
const KEY: usize = 64;
const WIDTH: usize = TAG.len() + KEY + SIGNATURE_BYTES;

/// Retrieved from the selected account, not a field of the submitted witness.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize)]
pub struct Active {
    pub history: Hash64,
    pub finalized: Hash64,
    pub generation: u64,
    pub key_commitment: Hash64,
}

pub fn witness(key: &[u8; KEY], signature: &[u8]) -> io::Result<Vec<u8>> {
    if signature.len() != SIGNATURE_BYTES || *key == [0; KEY] {
        return Err(invalid());
    }
    Ok([TAG.as_slice(), key.as_slice(), signature].concat())
}

pub fn is_frame(tx: &Transaction) -> bool {
    tx.version == TX_VERSION
        && tx.subnetwork_id.is_native()
        && tx.gas == 0
        && tx.payload.is_empty()
        && !tx.inputs.is_empty()
        && !tx.outputs.is_empty()
        && tx.inputs.iter().all(|i| i.sig_op_count == 1 && i.signature_script.len() == WIDTH && i.signature_script.starts_with(TAG))
        && tx.outputs.iter().all(|o| o.value > 0 && p2pkh_mldsa87_payload(&o.script_public_key).is_some())
}

impl Ledger {
    pub fn finalized(&self) -> Option<Active> {
        let (generation, key_commitment) = self.owner.successor()?;
        Some(Active { history: self.history?, finalized: self.transport.last_block?, generation, key_commitment })
    }

    fn spend_binding(
        &self,
        params: &Params,
        policy: &Policy<'_>,
        block: &Block<'_>,
        enrollment: &Enrollment,
        key: &[u8; KEY],
    ) -> io::Result<Hash64> {
        self.check_counters()?;
        check_decisions(params, policy, block, &self.transport, enrollment)?;
        let active = self.finalized().ok_or_else(invalid)?;
        let original = self.owner.original();
        let activation = self.transport.successor().ok_or_else(invalid)?;
        let (generation, position) = self.owner.finalized_key(key).ok_or_else(invalid)?;
        let window::Status::Finalized { request, at, .. } = self.owner.status_at(block.containing_daa).map_err(|_| invalid())? else {
            return Err(invalid());
        };
        if self.genesis != params.genesis.hash
            || self.grant.consent != enrollment.id()
            || at != position
            || !block.selected.contains(request.accepted.block)?
            || self.grant.payment != payment_id(policy, enrollment.id())?
            || enrollment.terms().account != original
            || generation != active.generation
            || original.generation.checked_add(1) != Some(generation)
            || position.block != active.finalized
            || position.daa > block.containing_daa
            || active.finalized == block.block
            || !block.selected.contains(active.finalized)?
            || block.selected.active_successor(original.owner)? != Some(active)
        {
            return Err(invalid());
        }
        let terms = enrollment.terms();
        let bytes = borsh::to_vec(&(
            terms.network,
            terms.genesis,
            terms.plan,
            original.owner,
            original.key_commitment,
            self.grant,
            self.owner.rules().binding,
            activation.policy,
            activation.generation,
            active,
        ))?;
        Ok(blake2b_512_keyed(b"MISAKA/isolated/native/finalized-account/v1", &bytes))
    }

    /// The signing and checking paths use the native populated SIGHASH_ALL
    /// with a new domain and the same independently reconstructed account.
    pub fn spend_digests(
        &self,
        params: &Params,
        policy: &Policy<'_>,
        block: &Block<'_>,
        enrollment: &Enrollment,
        tx: &PopulatedTransaction<'_>,
    ) -> io::Result<Vec<Hash64>> {
        let raw = tx.tx();
        if !is_frame(raw)
            || !raw.id_is_current()
            || raw.inputs.len() > params.max_tx_inputs
            || raw.outputs.len() > params.max_tx_outputs
            || raw.outputs.iter().any(|o| o.script_public_key.script().len() > params.max_script_public_key_len)
        {
            return Err(invalid());
        }
        let key = public_key(&raw.inputs[0].signature_script)?;
        let binding = self.spend_binding(params, policy, block, enrollment, key)?;
        let cache = Mldsa87SigHashReusedValuesUnsync::new();
        let mut digests = Vec::with_capacity(raw.inputs.len());
        let mut seen = std::collections::HashSet::with_capacity(raw.inputs.len());
        for (index, input) in raw.inputs.iter().enumerate() {
            let entry = tx.utxo(index).ok_or_else(invalid)?;
            if !seen.insert(input.previous_outpoint)
                || public_key(&input.signature_script)? != key
                || p2pkh_mldsa87_payload(&entry.script_public_key) != Some(self.owner.original().owner)
                || entry.amount > MAX_SOMPI
                || entry.block_daa_score > block.accepting_daa
                || (entry.is_coinbase && block.accepting_daa - entry.block_daa_score < params.coinbase_maturity())
                || block.selected.ordinary_funds(&input.previous_outpoint, block.accepting_daa)?.as_ref() != Some(entry)
            {
                return Err(invalid());
            }
            let native = native::digest(enrollment.terms().network, tx, index, &cache);
            let preimage = [binding.as_byte_slice().as_slice(), native.as_byte_slice()].concat();
            digests.push(blake2b_512_keyed(DOMAIN, &preimage));
        }
        if block.selected.parent() != block.window.parent
            || block.selected.active_successor(self.owner.original().owner)? != self.finalized()
        {
            return Err(invalid());
        }
        Ok(digests)
    }

    /// The native validator must also check shape, header, fees, locks and
    /// maturity. This check returns no capability to mutate the ledger.
    pub fn check_spend(
        &self,
        params: &Params,
        policy: &Policy<'_>,
        block: &Block<'_>,
        enrollment: &Enrollment,
        tx: &PopulatedTransaction<'_>,
    ) -> io::Result<Resources> {
        let digests = self.spend_digests(params, policy, block, enrollment, tx)?;
        let required = check_capacity(params, policy, block, tx, digests.len() as u64)?;
        for (input, digest) in tx.tx().inputs.iter().zip(digests) {
            let script = &input.signature_script;
            if !verify(
                SignaturePolicy::SlhDsaShake256s,
                public_key(script)?,
                &script[TAG.len() + KEY..],
                digest.as_byte_slice(),
                DOMAIN,
            ) {
                return Err(invalid());
            }
        }
        Ok(required)
    }
}

fn public_key(script: &[u8]) -> io::Result<&[u8; KEY]> {
    script.strip_prefix(TAG).and_then(|b| b.first_chunk::<KEY>()).ok_or_else(invalid)
}
