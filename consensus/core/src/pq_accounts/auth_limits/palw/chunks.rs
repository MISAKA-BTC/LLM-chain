//! ObjectChunk carries an opaque, unsigned piece. Only the exact last
//! accepted prefix can tell which carrier submits a new authorization.
//! See RFC 0001 §11.7.2 and palw_validate_kernel_material_object_v1.
use super::super::{Block, Declaration, native_static};
use super::{PALW_LIFECYCLE_TX_VERSION_V2, SIG, Scheme, TX_MAX, Usage, count, invalid, take};
use crate::{
    Hash64, TransactionId,
    palw_native_resource_v1::{
        NativeCoverageV1, NativeDemandLeaseV1, NativeWireReaderV1, NativeWireScanV1, btree_node_envelope_bytes_v1,
        reserve_native_pending_requests_v1,
    },
    palw_state_v2::{
        PALW_OBJECT_CHUNK_MAX_BYTES as BYTES, PALW_OBJECT_CHUNK_MAX_COUNT as WIDTH, PALW_STATE_V2_DOMAIN_OBJECT_CHUNK_GROUP as DOMAIN,
        PalwCertificationEvidenceV1, PalwPendingChunksV2,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    io::{self, Read},
};

pub(in crate::pq_accounts::auth_limits::palw) mod court;

fn dimensions(index: u8, n: u8, len: usize) -> io::Result<()> {
    if index >= n || n > WIDTH || !(1..=BYTES).contains(&len) {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn part(mut bytes: &[u8]) -> io::Result<()> {
    take(&mut bytes, 64)?;
    let fields = take(&mut bytes, 2)?;
    let len = count(&mut bytes, u32::from_le_bytes)?;
    dimensions(fields[0], fields[1], len)?;
    if len != bytes.len() {
        return Err(invalid());
    }
    Ok(())
}

// The assembled Borsh stream may split a length or a tag anywhere.
// The only copies here are slice descriptors and the wire reader's scratch.
struct Pieces<'a, const N: usize>(std::array::IntoIter<&'a [u8], N>);
impl<const N: usize> Read for Pieces<'_, N> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while let Some(piece) = self.0.as_mut_slice().first_mut() {
            if !piece.is_empty() {
                return piece.read(out);
            }
            self.0.next();
        }
        Ok(0)
    }
}

fn signature<R: Read>(reader: &mut NativeWireReaderV1<R>) -> io::Result<()> {
    if reader.word()? as usize != SIG {
        return Err(invalid());
    }
    reader.skip(SIG as u64)?;
    if reader.remaining() != 0 {
        return Err(invalid());
    }
    Ok(())
}

fn kernel<R: Read>(reader: &mut NativeWireReaderV1<R>) -> io::Result<[u8; 7]> {
    use misaka_palw_kernel::route::{KERNEL_ROUTE_VERSION_V1, native_action_header_v1};
    let n = reader.word()? as usize;
    let mut header = [0u8; 7];
    let prefix = n.min(header.len());
    reader.read_exact(&mut header[..prefix])?;
    if n < 2 || header[0] != KERNEL_ROUTE_VERSION_V1 {
        return Err(invalid());
    }
    if native_action_header_v1(&header[..prefix], n).map_err(|_| invalid())?.is_none()
        && misaka_palw_kernel::route::max_encoded_bytes_of_tag(header[1]).is_none_or(|cap| n > cap)
    {
        return Err(invalid());
    }
    reader.skip((n - prefix) as u64 + 68)?;
    signature(reader)?;
    Ok(header)
}

pub(super) fn route(bytes: &[u8]) -> io::Result<Usage> {
    kernel(&mut NativeWireReaderV1::new(bytes, bytes.len() as u64))?;
    Ok(Scheme::MlDsa87.cost())
}

// The six inner variants are the list in palw_chunked_object_kind_admitted_v1.
// The existing admission arm still checks the fence, signer and the ledger.
fn signed<R: Read>(mut reader: NativeWireReaderV1<R>, active: impl FnOnce(u8, &[u8]) -> bool) -> io::Result<bool> {
    let tag = reader.byte()?;
    match tag {
        13 => {
            PalwCertificationEvidenceV1::scan_native_wire_v1(&mut reader)?;
            if reader.remaining() != 0 {
                return Err(invalid());
            }
            return Ok(false);
        }
        131 => {
            reader.skip(64)?;
            let n = reader.word()?;
            if !(1..=crate::palw_work_slice_v2::PALW_EXEC_ORIGIN_HEADER_MAX_BYTES_V1).contains(&(n as usize))
                || reader.remaining() != u64::from(n)
            {
                return Err(invalid());
            }
            return Ok(false);
        }
        105 => {
            reader.skip(2 * 64 + 68)?;
            crate::palw_onboarding_v1::ArtifactMismatchProofV1::scan_native_wire_v1(&mut reader)?;
        }
        109 => {
            reader.skip(64)?;
            crate::palw_conformance_evidence_v1::ConformanceEvidenceActionV1::scan_native_wire_v1(&mut reader)?;
            reader.skip(68)?;
        }
        110 => {
            let header = kernel(&mut reader)?;
            return Ok(active(tag, &header));
        }
        152 => {
            crate::palw_provider_court_v1::ProviderSubjectV1::scan_native_wire_v1(&mut reader)?;
            reader.skip(68)?;
            crate::palw_public_material_v1::PublicUnitV1::scan_native_wire_v1(&mut reader)?;
            crate::palw_public_material_v1::PublicUnitAnswerV1::scan_native_wire_v1(&mut reader)?;
        }
        _ => return Err(invalid()),
    }
    signature(&mut reader)?;
    Ok(active(tag, &[]))
}

fn completion(
    pending: Option<&PalwPendingChunksV2>,
    group: Hash64,
    index: u8,
    n: u8,
    bytes: &[u8],
    active: impl FnOnce(u8, &[u8]) -> bool,
) -> io::Result<bool> {
    dimensions(index, n, bytes.len())?;
    let mut rows: [&[u8]; WIDTH as usize] = [&[]; WIDTH as usize];
    if let Some(p) = pending {
        if p.count != n || p.parts.contains_key(&index) || p.parts.len() >= usize::from(n) {
            return Err(invalid());
        }
        if p.parts.len() + 1 != usize::from(n) {
            return Ok(false);
        }
        for (&i, row) in &p.parts {
            dimensions(i, n, row.len())?;
            rows[usize::from(i)] = row;
        }
    } else if n != 1 {
        return Ok(false);
    }
    rows[usize::from(index)] = bytes;

    inspect(group, rows, active)
}

fn inspect(group: Hash64, rows: [&[u8]; WIDTH as usize], active: impl FnOnce(u8, &[u8]) -> bool) -> io::Result<bool> {
    // palw_object_chunk_group_id_v1, streamed over the selected originals.
    let len = rows.iter().map(|row| row.len() as u64).sum::<u64>();
    let mut digest = blake2b_simd::Params::new().hash_length(64).key(DOMAIN).to_state();
    digest.update(&len.to_le_bytes());
    for row in rows {
        digest.update(row);
    }
    if digest.finalize().as_bytes() != group.as_byte_slice() {
        return Err(invalid());
    }
    signed(NativeWireReaderV1::new(Pieces(rows.into_iter()), len), active)
}

/// Per selected candidate. An observed-prefix replay revisits the same
/// carrier, while a new template, parent, or replay block starts afresh.
pub struct ChunkBudget {
    meter: RefCell<Block>,
    carriers: BTreeMap<TransactionId, (Usage, Cell<bool>, blake2b_simd::Hash)>,
    exceeded: Cell<bool>,
    _lease: Option<NativeDemandLeaseV1>,
}

impl ChunkBudget {
    pub fn new(meter: Block) -> Self {
        Self { meter: RefCell::new(meter), carriers: Default::default(), exceeded: Cell::new(false), _lease: None }
    }

    pub fn capture(&mut self, txs: &[Transaction]) -> Result<(), NativeCoverageV1> {
        if !self.carriers.is_empty() {
            return Err(Self::missing());
        }
        let matches = |tx: &&Transaction| {
            tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
                && tx
                    .payload
                    .strip_prefix(&PALW_LIFECYCLE_TX_VERSION_V2.to_le_bytes())
                    .is_some_and(|b| matches!(b.first(), Some(15 | 113 | 161 | 163 | 167)) || b.starts_with(&[178, 3]))
        };
        let n = txs.iter().filter(matches).count();
        if n == 0 {
            return Ok(());
        }
        let bytes = n
            .checked_mul(btree_node_envelope_bytes_v1::<TransactionId, (Usage, Cell<bool>, blake2b_simd::Hash)>())
            .ok_or_else(|| NativeCoverageV1::overflow::<Self>("chunk carrier authorizations"))?;
        self._lease = reserve_native_pending_requests_v1(bytes as u64)?;
        for tx in txs.iter().filter(matches) {
            let price = native_static(tx).map_err(|_| Self::missing())?;
            if self.carriers.insert(tx.id(), (price, Cell::new(false), blake2b_simd::blake2b(&tx.payload))).is_some() {
                return Err(Self::missing());
            }
        }
        if let Some(lease) = &self._lease {
            lease.materialized_v1();
        }
        Ok(())
    }

    fn missing() -> NativeCoverageV1 {
        NativeCoverageV1::unsupported::<Self>("ObjectChunk authorization", "accepted carrier absent or ambiguous")
    }

    /// False drops an inadmissible object. Overflow also sticks to the
    /// whole candidate, including when the actual signature later fails.
    pub fn admit(
        &self,
        carrier: Option<TransactionId>,
        pending: Option<&PalwPendingChunksV2>,
        group: Hash64,
        index: u8,
        n: u8,
        bytes: &[u8],
        active: impl FnOnce(u8, &[u8]) -> bool,
    ) -> Result<bool, NativeCoverageV1> {
        if self.exceeded() {
            return Ok(false);
        }
        self.bind(carrier, 15, &(group, index, n, bytes))?;
        self.charge(carrier, completion(pending, group, index, n, bytes, active))
    }

    // Local identity of the exact accepted payload, including the opener,
    // target and signature for 113. No new wire, state or signing digest.
    fn bind(&self, carrier: Option<TransactionId>, tag: u8, body: &impl borsh::BorshSerialize) -> Result<(), NativeCoverageV1> {
        let (_, _, expected) = self.carriers.get(&carrier.ok_or_else(Self::missing)?).ok_or_else(Self::missing)?;
        let mut digest = blake2b_simd::Params::new().hash_length(64).to_state();
        borsh::to_writer(&mut digest, &(PALW_LIFECYCLE_TX_VERSION_V2, tag, body)).map_err(|_| Self::missing())?;
        if &digest.finalize() != expected {
            return Err(Self::missing());
        }
        Ok(())
    }

    fn charge(&self, carrier: Option<TransactionId>, needs: io::Result<bool>) -> Result<bool, NativeCoverageV1> {
        let (inputs, charged, _) = self.carriers.get(&carrier.ok_or_else(Self::missing)?).ok_or_else(Self::missing)?;
        match needs {
            Err(_) => return Ok(false),
            Ok(false) => return Ok(true),
            Ok(true) => {}
        }
        if charged.get() {
            return Ok(true);
        }
        let extra = Scheme::MlDsa87.cost();
        if !inputs.add_checked(extra).is_ok_and(|total| total.fits(TX_MAX))
            || self.meter.borrow_mut().reserve(extra, Declaration::default()).and_then(|ticket| ticket.finish()).is_err()
        {
            self.exceeded.set(true);
            return Ok(false);
        }
        charged.set(true);
        Ok(true)
    }

    pub fn reserve_assignment_strict_v2(&mut self) -> io::Result<()> {
        self.meter.get_mut().reserve_assignment_strict_v2()
    }

    pub fn exceeded(&self) -> bool {
        self.exceeded.get()
    }

    pub fn source_preparation<T>(&self, prepare: impl FnOnce() -> T) -> io::Result<T> {
        super::super::with_source_preparation(Some(&mut *self.meter.borrow_mut()), prepare)
    }

    pub fn schedule_control_preparation<T>(&self, tx: &Transaction, admit: impl FnOnce() -> T) -> io::Result<T> {
        super::super::rechecks::with_paid_control(&mut self.meter.borrow_mut(), tx, admit)
    }

    pub fn into_meter(self) -> Block {
        self.meter.into_inner()
    }
}

pub(super) mod bonded;

#[cfg(test)]
mod tests;
