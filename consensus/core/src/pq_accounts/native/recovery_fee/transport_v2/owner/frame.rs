//! Experimental owner frames for the private integration build. Distinct
//! from committee votes, activation and the one-step recovery payload.
use super::*;
use window::signed::{Proof, Signed};

const REQUEST: &[u8; 8] = b"PQWREQ01";
const CANCEL: &[u8; 8] = b"PQWCAN01";
const FINALIZE: &[u8; 8] = b"PQWFIN01";
const FEE: &[u8; 8] = b"PQWFEE01";
pub const DOMAIN: &[u8] = b"MISAKA/isolated/native/owner-window-fee/v1";

impl FeeWitness<'_> {
    pub fn encode_owner(&self) -> io::Result<Vec<u8>> {
        self.encode_tagged(FEE)
    }

    /// Only the fixed-width fee accounting preimage is shared with V2.
    /// The separate owner domain binds the complete unsigned transaction,
    /// including the purpose tag and all owner signatures.
    pub fn owner_digest(&self, context: &Context, tx: &Transaction, entry: &UtxoEntry, daa: u64) -> io::Result<Hash64> {
        decode(&tx.payload)?;
        self.digest_under(context, tx, entry, daa, DOMAIN)
    }
}

pub(super) fn witness(bytes: &[u8]) -> io::Result<FeeWitness<'_>> {
    FeeWitness::decode_tagged(bytes, FEE)
}

fn append_proof(bytes: &mut Vec<u8>, proof: Proof<'_>) -> io::Result<()> {
    if proof.authorization.len() != SIGNATURE_BYTES || proof.possession.len() != SIGNATURE_BYTES {
        return Err(invalid());
    }
    bytes.extend_from_slice(proof.successor);
    bytes.extend_from_slice(proof.authorization);
    bytes.extend_from_slice(proof.possession);
    Ok(())
}

pub fn payload(owner: Hash64, signed: Signed<'_>) -> io::Result<Vec<u8>> {
    let mut body = match signed {
        Signed::Request { .. } => REQUEST,
        Signed::Cancel { .. } => CANCEL,
        Signed::Finalize { .. } => FINALIZE,
    }
    .to_vec();
    body.extend_from_slice(owner.as_byte_slice());
    match signed {
        Signed::Request { expires, proof } => {
            body.extend_from_slice(&expires.to_be_bytes());
            append_proof(&mut body, proof)?;
        }
        Signed::Cancel { id, accepted, .. } | Signed::Finalize { id, accepted, .. } => {
            body.extend_from_slice(id.as_byte_slice());
            body.extend_from_slice(accepted.block.as_byte_slice());
            body.extend_from_slice(&accepted.index.to_be_bytes());
            body.extend_from_slice(&accepted.daa.to_be_bytes());
            match signed {
                Signed::Cancel { signature, .. } if signature.len() == SIGNATURE_BYTES => body.extend_from_slice(signature),
                Signed::Finalize { proof, .. } => append_proof(&mut body, proof)?,
                _ => return Err(invalid()),
            }
        }
    }
    Ok(body)
}

fn take<'a, const N: usize>(bytes: &mut &'a [u8]) -> io::Result<&'a [u8; N]> {
    let (field, tail) = bytes.split_first_chunk::<N>().ok_or_else(invalid)?;
    *bytes = tail;
    Ok(field)
}

fn proof<'a>(bytes: &mut &'a [u8]) -> io::Result<Proof<'a>> {
    Ok(Proof { successor: take(bytes)?, authorization: take::<SIGNATURE_BYTES>(bytes)?, possession: take::<SIGNATURE_BYTES>(bytes)? })
}

pub(super) fn decode(mut bytes: &[u8]) -> io::Result<(Hash64, Signed<'_>)> {
    let tag = take::<8>(&mut bytes)?;
    let owner = Hash64::from_bytes(*take(&mut bytes)?);
    let signed = match tag {
        REQUEST => Signed::Request { expires: u64::from_be_bytes(*take(&mut bytes)?), proof: proof(&mut bytes)? },
        CANCEL | FINALIZE => {
            let id = Hash64::from_bytes(*take(&mut bytes)?);
            let accepted = window::Position {
                block: Hash64::from_bytes(*take(&mut bytes)?),
                index: u32::from_be_bytes(*take(&mut bytes)?),
                daa: u64::from_be_bytes(*take(&mut bytes)?),
            };
            if tag == CANCEL {
                Signed::Cancel { id, accepted, signature: take::<SIGNATURE_BYTES>(&mut bytes)? }
            } else {
                Signed::Finalize { id, accepted, proof: proof(&mut bytes)? }
            }
        }
        _ => return Err(invalid()),
    };
    if !bytes.is_empty() || owner == Hash64::default() {
        return Err(invalid());
    }
    Ok((owner, signed))
}

pub fn is_frame(tx: &Transaction) -> bool {
    tx.version == TX_VERSION
        && tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
        && tx.gas == 0
        && tx.inputs.len() == 1
        && tx.inputs[0].sig_op_count == 1
        && tx.outputs.len() <= 1
        && decode(&tx.payload).is_ok()
        && witness(&tx.inputs[0].signature_script).is_ok()
}
