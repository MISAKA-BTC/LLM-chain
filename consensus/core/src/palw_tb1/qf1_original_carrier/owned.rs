//! Construction ownership for a verified Original. Arc clones retain the
//! existing allocation tickets; they never duplicate the large source bodies.
use super::*;
use crate::palw_native_resource_v1::{
    NativeCoverageV1, NativeDecodeErrorV1, NativeHeapV1, NativeRetainedV1, reserve_native_pending_requests_v1,
};
use std::{io, sync::Arc};
pub(crate) type OwnedSourcesV1 = Arc<NativeRetainedV1<[(Hash64, Vec<u8>); 2]>>;

pub(super) enum PreparationError {
    Invalid(&'static str),
    Capacity(NativeCoverageV1),
}
impl From<&'static str> for PreparationError {
    fn from(s: &'static str) -> Self {
        Self::Invalid(s)
    }
}
impl PreparationError {
    pub(super) fn native(self) -> NativeDecodeErrorV1<&'static str> {
        match self {
            Self::Invalid(s) => NativeDecodeErrorV1::Decode(s),
            Self::Capacity(e) => NativeDecodeErrorV1::Resource(e),
        }
    }
    pub(super) fn compatibility(self) -> &'static str {
        match self {
            Self::Invalid(s) => s,
            Self::Capacity(_) => "local Original typed allocation capacity unavailable",
        }
    }
    pub(super) fn from_io(error: io::Error, semantic: &'static str) -> Self {
        match error.get_ref().and_then(|e| e.downcast_ref::<NativeCoverageV1>()) {
            Some(capacity) => Self::Capacity(capacity.clone()),
            None => Self::Invalid(semantic),
        }
    }
}
fn add(a: u64, b: u64) -> Result<u64, PreparationError> {
    a.checked_add(b)
        .ok_or_else(|| PreparationError::Capacity(NativeCoverageV1::overflow::<OwnedSourcesV1>("Original source ownership")))
}
fn source_len(block: &Block) -> Result<usize, PreparationError> {
    let header = borsh::object_length(block.header.as_ref()).map_err(|_| PreparationError::Invalid("invalid Court source header"))?;
    block.transactions.iter().try_fold(header.checked_add(4).ok_or("source header length overflow")?, |n, tx| {
        let size = borsh::object_length(tx).map_err(|_| PreparationError::Invalid("invalid Court source transaction"))?;
        n.checked_add(size).ok_or_else(|| PreparationError::Invalid("source transaction length overflow"))
    })
}
pub(super) fn pack_sources(block: &Block, close: &Block, cap: u64) -> Result<OwnedSourcesV1, PreparationError> {
    let lengths = [source_len(block)?, source_len(close)?];
    if lengths.iter().any(|n| *n as u64 > cap) {
        return Err(PreparationError::Invalid("Court source exceeds its signed retention budget"));
    }
    let mut requests = add(lengths[0] as u64, lengths[1] as u64)?;
    requests =
        add(requests, (std::mem::size_of::<NativeRetainedV1<[(Hash64, Vec<u8>); 2]>>() + 2 * std::mem::size_of::<usize>()) as u64)?;
    // A finalized transaction clone coexists with both retained byte buffers.
    // Its actual typed heap, not its encoded length, determines the workspace.
    let mut clone_peak = 0;
    for tx in block.transactions.iter().chain(close.transactions.iter()) {
        let heap = tx.native_heap_v1("Original source finalized transaction");
        let heap = heap.bytes().ok_or_else(|| PreparationError::Capacity(heap))?;
        clone_peak = clone_peak.max(add(heap, std::mem::size_of::<crate::tx::Transaction>() as u64)?);
    }
    requests = add(requests, clone_peak)?;
    let lease = reserve_native_pending_requests_v1(requests).map_err(PreparationError::Capacity)?;
    let pack = |b: &Block, n: usize| -> Result<(Hash64, Vec<u8>), PreparationError> {
        let mut bytes = Vec::with_capacity(n);
        borsh::BorshSerialize::serialize(b.header.as_ref(), &mut bytes).map_err(|_| "invalid Court source header")?;
        bytes.extend(u32::try_from(b.transactions.len()).map_err(|_| "too many source transactions")?.to_le_bytes());
        for tx in b.transactions.iter() {
            let mut tx = tx.clone();
            tx.finalize();
            borsh::BorshSerialize::serialize(&tx, &mut bytes).map_err(|_| "invalid Court source transaction")?;
        }
        if bytes.len() != n {
            return Err(PreparationError::Invalid("source canonical length changed during finalized encoding"));
        }
        Ok((b.hash(), bytes))
    };
    let bodies = [pack(block, lengths[0])?, pack(close, lengths[1])?];
    Ok(Arc::new(NativeRetainedV1::from_owner_reserved_v1(bodies, lease)))
}

// Every field is enumerated. Copy is a compile-time prohibition on introducing
// an unvisited owned collection into the fixed portion of this sealed token.
impl NativeHeapV1 for Qf1OriginalAdmission {
    fn native_heap_v1(&self, path: &str) -> NativeCoverageV1 {
        let Self {
            fast_final,
            fast_court,
            fast_court_consents,
            gc2,
            source_bodies,
            supplier,
            supplier_funding,
            post_final,
            deferred_award,
            split_filing_policy,
            signed_local_registration,
            local_evidence,
            service_policy,
            clocks,
            public_final,
            class,
            original,
            block,
            deadline,
            panel_intake,
            producer,
        } = self;
        fn fixed<T: Copy>(_: &T) {}
        fixed(fast_final);
        fixed(fast_court);
        fixed(fast_court_consents);
        fixed(supplier);
        fixed(supplier_funding);
        fixed(post_final);
        fixed(deferred_award);
        fixed(split_filing_policy);
        fixed(signed_local_registration);
        fixed(local_evidence);
        fixed(service_policy);
        fixed(clocks);
        fixed(public_final);
        fixed(class);
        fixed(original);
        fixed(block);
        fixed(deadline);
        fixed(panel_intake);
        fixed(producer);
        source_bodies.native_heap_v1(path).add::<Self>(gc2.native_heap_v1(path), path)
    }
}
