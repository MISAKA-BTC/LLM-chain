//! GC2CRT03 lifecycle originals. Only the dedicated activated profile can
//! nominate these records. A signed EXEC, a C1 and a material response do
//! not by themselves open a filing period or debit any UTXO.
use super::{
    settlement::Quote,
    upload::{Approval, Case, Start},
    *,
};
use crate::{
    mldsa87_primitives::{MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_payload},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{ScriptPublicKey, Transaction, TransactionOutpoint, ValidatedTransaction},
};

use crate::palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1, native_enum, native_struct};

native_struct!(Position; block,group,order,ms);
native_struct!(Booking; id,start,end,remaining);
native_struct!(upload::Violation; genesis,profile,version,claim,original,kind,position,layer,node,lane,commitment);
native_struct!(Case; violation,digest);
native_struct!(settlement::Provider; recipient,bytes);
native_struct!(Quote; minimum,delivery,verification,storage,providers);
native_struct!(Start; case,claimant,payer,source,refund,prover,slot,generation,bytes,policy,digests,quote,booked,economic);
native_struct!(Approval; actor,signature);
native_struct!(Lease; manifest,until_ms,retained_until_ms,currency,burn,providers,quotes);
native_struct!(Announcement; claim,original,g14,lease,economic);
native_enum!(Record; Publish(announcement,signatures), First(start,signatures,data), Next{case,generation,index,origin,data});
native_struct!(Carrier; profile,source_daa,at,source_block,tx,actor,ordinary,receiver,locked,record,authenticated_input);

mod lease;
pub(crate) use lease::opening_widths;
mod retained;
mod storage;
pub use storage::StorageOriginals;
mod ordinary;
pub use ordinary::{OrdinaryBasis, OrdinaryFees, OrdinaryMeter};
mod scan;
pub(crate) use scan::{authorization_count, authorization_shape};

/// The GC2CRT03 full split codec meters exactly the elements and terms
/// evaluated for a single judgment. Reconstruct V from the same two
/// independent limits before an announcement can bind a payer's quote.
pub fn split_verification_units() -> io::Result<u64> {
    let limit = crate::palw_qf1::hex64_history::LIMITS;
    limit.max_elements.checked_add(limit.max_terms).filter(|&n| n != 0).ok_or_else(invalid)
}

fn check_verification(units: u64) -> io::Result<()> {
    if units != split_verification_units()? {
        return Err(invalid());
    }
    Ok(())
}

/// Preimage of the supplier commitment signed in the original registration.
/// No fee schedule is interpolated. Every supported witness length names its
/// exact original codec quote and signed storage allocation.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Lease {
    pub manifest: Hash64,
    pub until_ms: u64,
    pub retained_until_ms: u64,
    pub currency: Hash64,
    pub burn: Hash64,
    pub providers: Vec<Hash64>,
    pub quotes: Vec<(u32, Quote)>,
}

impl Lease {
    pub fn commitment(&self) -> io::Result<Hash64> {
        // Stream the same canonical bytes when reopening long price tables.
        let mut digest = Sha3_512::new().chain_update(TAG);
        borsh::to_writer(&mut digest, self)?;
        Ok(Hash64::from_bytes(digest.finalize().into()))
    }

    pub(crate) fn check(&self, c: &registration::Contract, authority: &registration::Release) -> io::Result<()> {
        // A grant signature alone does not bind an actor to an input
        // address. Keep only payers that can authenticate a native First.
        let payers: BTreeSet<_> =
            authority.signer_keys.iter().filter_map(|&(actor, pk)| native_payer(actor, pk).then_some(actor)).collect();
        self.check_terms(c, authority.context_limit, |actor| payers.contains(&actor))
    }

    fn check_terms(&self, c: &registration::Contract, cap: u32, payer: impl Fn(Hash64) -> bool) -> io::Result<()> {
        let p = c.limits.parts;
        if self.commitment()? != c.scope.suppliers
            || self.manifest != c.scope.manifest
            || self.until_ms != c.limits.lease_until_ms
            || self.retained_until_ms != c.limits.retained_until_ms
            || !nonzero(&[self.currency, self.burn])
            || !nonzero(&self.providers)
            || self.providers.is_empty()
            || self.providers.windows(2).any(|p| p[0] >= p[1])
            || self.quotes.is_empty()
            || self.quotes.windows(2).any(|p| p[0].0 >= p[1].0)
        {
            return Err(invalid());
        }
        c.limits.check()?;
        let room = lease::FilingRoom::from_grant(c, self, payer)?;
        for (n, q) in &self.quotes {
            check_verification(q.verification)?;
            if !(20..=p.witness_bytes).contains(n)
                || q.minimum != p.min_fee_per_part
                || q.delivery.len() != n.div_ceil(p.chunk_bytes) as usize
                || q.storage < u64::from(*n)
                || q.providers.iter().map(|p| p.recipient).ne(self.providers.iter().copied())
                || !room.permits(*n, q)?
                || lease::part_widths(*n, p, q, 1)?.into_iter().any(|size| size > cap as usize)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

pub(crate) fn native_payer(actor: Hash64, key: &[u8]) -> bool {
    actor != Hash64::default()
        && key.len() == crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN
        && kaspa_hashes::blake2b_512_address_payload(key) == actor
}

/// A supply start commits to the actual accepted Original and G14. The
/// subsequent economic receipt additionally signs the selected C1 and
/// first supply position. Signers never predict their accepting block.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Announcement {
    pub claim: Hash64,
    pub original: Hash64,
    pub g14: Hash64,
    pub lease: Lease,
    pub economic: Option<(Hash64, Position)>,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Record {
    Publish(Announcement, Vec<Approval>),
    First(Start, Vec<Approval>, Vec<u8>),
    Next { case: Case, generation: u64, index: u32, origin: Position, data: Vec<u8> },
}
impl Record {
    /// Check the complete layout before allocating vectors for a local
    /// fee envelope. This does not authenticate statements or UTXOs.
    pub fn for_pricing(payload: &[u8]) -> io::Result<Self> {
        authorization_count(payload)?;
        borsh::from_slice(&payload[TAG.len()..]).map_err(|_| invalid())
    }

    pub fn payload(&self) -> io::Result<Vec<u8>> {
        let mut body = TAG.to_vec();
        borsh::to_writer(&mut body, self)?;
        Ok(body)
    }
    pub fn claim(&self) -> Hash64 {
        match self {
            Self::Publish(a, _) => a.claim,
            Self::First(s, _, _) => s.case.violation.claim,
            Self::Next { case, .. } => case.violation.claim,
        }
    }
    // Every Court carrier persists exactly one ordinary source. A second
    // input is representable only as the dedicated deposit on First.
    // A different native transaction cannot confer a Court receipt.
    fn fee_input(&self, tx: &Transaction) -> Option<TransactionOutpoint> {
        match (self, tx.inputs.as_slice()) {
            (Self::First(..), [deposit, fee]) if deposit.previous_outpoint != fee.previous_outpoint => Some(fee.previous_outpoint),
            (Self::Publish(..) | Self::Next { .. }, [fee]) => Some(fee.previous_outpoint),
            _ => None,
        }
    }

    pub(crate) fn approvals(&self) -> &[Approval] {
        match self {
            Self::Publish(_, a) | Self::First(_, a, _) => a,
            Self::Next { .. } => &[],
        }
    }
}

pub fn matches(tx: &Transaction) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(TAG)
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Carrier {
    pub(crate) profile: Hash64,
    pub(crate) source_daa: u64,
    pub(crate) at: Position,
    pub(crate) source_block: Hash64,
    pub(crate) tx: Hash64,
    pub(crate) actor: Hash64,
    pub(crate) ordinary: Hash64,
    pub(crate) receiver: Hash64,
    pub(crate) locked: Option<(Hash64, u64)>,
    pub(crate) record: Record,
    // Only present in the populated UTXO pass. A successful judgment
    // retains the exact preimage in the native first-refutation row.
    // The accepted journal already commits to it via locked or ordinary.
    #[borsh(skip)]
    pub(crate) authenticated_input: Option<TransactionOutpoint>,
}

/// Prospective native inputs. These are never serialized as Court
/// evidence. Only the UTXO validator resolves the actual amounts.
#[derive(Clone, Copy)]
pub struct FilingInputs<'a> {
    pub deposit: Option<(TransactionOutpoint, &'a crate::tx::UtxoEntry)>,
    pub ordinary: (TransactionOutpoint, &'a crate::tx::UtxoEntry),
    pub fee: u64,
}

pub fn source(point: TransactionOutpoint) -> io::Result<Hash64> {
    // Same canonical outpoint as hash(TAG, &point), also used when
    // rebuilding the in-memory fee index. Avoid an allocation per row.
    let mut encoded = [0u8; 68];
    let mut tail = encoded.as_mut_slice();
    BorshSerialize::serialize(&point, &mut tail)?;
    if !tail.is_empty() {
        return Err(invalid());
    }
    Ok(Hash64::from_bytes(Sha3_512::new().chain_update(TAG).chain_update(encoded).finalize().into()))
}

#[test]
fn funding_source_keeps_the_canonical_outpoint_hash_at_every_index_width() {
    for index in [0, 1, 255, 256, 65535, 65536, u32::MAX] {
        let point = TransactionOutpoint::new(Hash64::from_bytes([0x91; 64]), index);
        assert_eq!(source(point).unwrap(), hash(TAG, &point).unwrap());
    }
}

impl Carrier {
    pub(crate) fn same_retained(&self, other: &Self) -> bool {
        self.profile == other.profile && self.source_daa == other.source_daa && self.at == other.at
            && self.source_block == other.source_block && self.tx == other.tx && self.actor == other.actor
            && self.ordinary == other.ordinary && self.receiver == other.receiver && self.locked == other.locked
            && self.record == other.record
    }

    /// The real payload may require two distinct approvals even when the
    /// minimum admissible First has room for just one. Reopen the original
    /// limit and address rule on attach and after restoring a journal.
    pub(crate) fn check_native_envelope(&self, authority: &registration::Release) -> io::Result<()> {
        let size = borsh::object_length(&self.record)?.checked_add(TAG.len()).ok_or_else(invalid)?;
        if size > authority.context_limit as usize
            || !matches!(self.record, Record::Publish(..))
                && !authority.signer_keys.iter().any(|(id, pk)| *id == self.actor && native_payer(*id, pk))
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn claim(&self) -> Hash64 {
        self.record.claim()
    }
    // Output zero of an accepted First is created and consumed in
    // the same fold. Its absence from the net diff is not evidence of
    // availability. A different output of that transaction can be change.
    pub(crate) fn retired_deposit_source(&self) -> io::Result<Option<Hash64>> {
        match (&self.record, self.locked) {
            (Record::First(s, ..), Some((id, _))) if s.source == id => source(TransactionOutpoint::new(self.tx, 0)).map(Some),
            (Record::Publish(..) | Record::Next { .. }, None) => Ok(None),
            _ => Err(invalid()),
        }
    }

    pub fn deposit(&self) -> Option<(TransactionOutpoint, u64, ScriptPublicKey)> {
        let (_, n) = self.locked?;
        Some((TransactionOutpoint::new(self.tx, 0), n, crate::mldsa87_primitives::p2pkh_mldsa87_spk(&self.actor.as_bytes())))
    }

    /// An unaccepted opening leaves the whole first output spendable by
    /// its owner. Never subtract a deposit from the ordinary fee input.
    pub fn from_selected(
        tx: &ValidatedTransaction<'_>,
        parent: &crate::palw_state_v2::PalwChainStateV2,
        at: Position,
        source_block: Hash64,
        receiver: &ScriptPublicKey,
        profile: crate::palw_gc2::profile::Gc2Profile,
        daa: u64,
        source_daa: u64,
    ) -> io::Result<Option<Self>> {
        if !matches(tx.tx) {
            return Ok(None);
        }
        let Some(r) = registration::release(profile, daa)? else { return Ok(None) };
        if source_daa < r.activation.from_daa
            || tx.tx.payload.len() > r.context_limit as usize
            || authorization_count(&tx.tx.payload).is_err()
            || tx.calculated_fee == 0
            || tx.entries.len() != tx.tx.inputs.len()
        {
            return Ok(None);
        }
        let Some(receiver) = p2pkh_mldsa87_payload(receiver) else { return Ok(None) };
        let _resources = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(tx.tx.payload.len() as u64)
            .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?;
        let Some((actor, payer_key)) = crate::mldsa87_primitives::authenticated_first_payer_key(tx) else { return Ok(None) };
        if matches!(tx.tx.payload.get(TAG.len()), Some(1 | 2))
            && !r.signer_keys.iter().any(|(id, key)| *id == actor && *key == payer_key.as_slice())
        {
            return Ok(None);
        }
        let Ok(record) = borsh::from_slice::<Record>(&tx.tx.payload[TAG.len()..]) else { return Ok(None) };
        let Some(fee_input) = record.fee_input(tx.tx) else { return Ok(None) };
        if tx.tx.inputs.iter().any(|i| parent.gc2_court_reserved_input_v3(i.previous_outpoint))
            || record.approvals().len() > r.signer_keys.len()
            || record.approvals().iter().any(|a| a.signature.len() != MLDSA87_SIGNATURE_LEN)
            || record.payload()? != tx.tx.payload
        {
            return Ok(None);
        }
        // fee_input established the exact arity. The shared debit
        // check below must verify the dedicated source, quote and
        // output before this candidate can become an accepted carrier.
        let locked = match &record {
            Record::First(start, ..) => Some((start.source, tx.entries[0].amount)),
            _ => None,
        };
        let ordinary = source(fee_input)?;
        let carrier = Self {
            profile: profile.id(),
            source_daa,
            at,
            source_block,
            tx: tx.tx.id(),
            actor,
            ordinary,
            receiver,
            locked,
            authenticated_input: Some(tx.tx.inputs.first().ok_or_else(invalid)?.previous_outpoint),
            record,
        };
        if carrier.ordinary_charge(tx.tx, &tx.entries, daa).ok() != Some(tx.calculated_fee) {
            return Ok(None);
        }
        Ok(Some(carrier))
    }
}
