//! Retained-byte admission for protobuf queues and their encoded HTTP frames.
//!
//! Queue admission is immediate: no caller can sleep while holding consensus locks.
//! This accounts owned protobuf capacities, not serialized length. Producers of large
//! replies must additionally reserve before building them (see the PALW snapshot lane).
use kaspa_core::memory_budget::{
    MemoryBudget, MemoryClass, MemoryLease, global_memory_budget, transport_budget_limit, transport_trace, transport_trace_id,
};
use prost::Message;
use std::{fmt::Debug, marker::PhantomData, sync::Arc};
use tonic::Status;
use tonic::codec::{Codec, EncodeBuf, Encoder, RetainedResources};

/// Heap bytes owned by a protobuf value, excluding the value's inline storage.
/// Implementations for generated messages are emitted by `build_transport.rs`.
pub trait RetainedSize {
    fn retained_heap_bytes(&self) -> u64;
}
macro_rules! scalars {
    ($($t:ty),*) => { $(impl RetainedSize for $t { fn retained_heap_bytes(&self) -> u64 { 0 } })* };
}
scalars!(bool, u8, u32, u64, i32, i64, f32, f64);
impl RetainedSize for String {
    fn retained_heap_bytes(&self) -> u64 {
        self.capacity() as u64
    }
}
impl<T: RetainedSize> RetainedSize for Vec<T> {
    fn retained_heap_bytes(&self) -> u64 {
        self.iter().fold((self.capacity() as u64).saturating_mul(std::mem::size_of::<T>() as u64), |n, item| {
            n.saturating_add(item.retained_heap_bytes())
        })
    }
}
impl<T: RetainedSize> RetainedSize for Option<T> {
    fn retained_heap_bytes(&self) -> u64 {
        self.as_ref().map_or(0, RetainedSize::retained_heap_bytes)
    }
}
impl<T: RetainedSize> RetainedSize for Box<T> {
    fn retained_heap_bytes(&self) -> u64 {
        (std::mem::size_of::<T>() as u64).saturating_add((**self).retained_heap_bytes())
    }
}

/// Each connection has its own ceiling inside the process Transport ceiling.
/// The same opt-in limit applies at both layers, while all connections still
/// share the process-wide Transport class.
pub fn connection_budget() -> Arc<MemoryBudget> {
    let limit = transport_budget_limit();
    MemoryBudget::new(limit, [limit; 4])
}

/// Convert a pre-admitted reply while keeping its original allocation alive and
/// charged. The caller's conversion ticket must bound the new owned value before
/// this function is entered. On panic/cancellation all tickets remain RAII-owned.
pub fn convert_preallocated<T, U>(
    original: T,
    retained: Option<MemoryLease>,
    conversion: Option<MemoryLease>,
    convert: impl FnOnce(&T) -> U,
) -> (U, Option<MemoryLease>) {
    // Struct field order matters during unwinding: free the source allocation
    // before its ticket can admit a competing allocation on another thread.
    struct Owners<T> {
        original: T,
        _retained: Option<MemoryLease>,
        conversion: Option<MemoryLease>,
    }
    let mut owners = Owners { original, _retained: retained, conversion };
    let converted = convert(&owners.original);
    if let Some(lease) = &owners.conversion {
        lease.materialized();
    }
    let result = (converted, owners.conversion.take());
    drop(owners);
    result
}

/// A queue item is intentionally not Clone: a deep protobuf copy needs new tickets.
#[derive(Debug)]
pub struct Outbound<T> {
    send: u64,
    message: T,
    raw: Option<MemoryLease>,
    local_raw: Option<MemoryLease>,
    resources: RetainedResources,
    scratch: Vec<MemoryLease>,
}
impl<T> Drop for Outbound<T> {
    fn drop(&mut self) {
        if self.send != 0 && self.scratch.len() == 2 {
            // Includes queue cancellation and pre-encode rejection. No receipt is implied.
            transport_trace(format_args!("event=discard_before_encode send={}", self.send));
        }
    }
}

fn codec_peak(encoded: u64) -> u64 {
    encoded.saturating_add(64 << 10).saturating_mul(3)
}

impl<T: Message + RetainedSize> Outbound<T> {
    pub fn try_new(message: T, connection: &Arc<MemoryBudget>) -> Result<Self, Status> {
        Self::with_resources(message, connection, Vec::new())
    }
    pub fn with_resources(message: T, connection: &Arc<MemoryBudget>, mut resources: RetainedResources) -> Result<Self, Status> {
        Self::with_admission(message, connection, None, &mut resources, |_, _| {})
    }
    /// Attach payload-free shape diagnostics to the send ID, including rejected attempts.
    /// The callback only runs while the transport debug target is enabled.
    pub fn with_traced_resources(
        message: T,
        connection: &Arc<MemoryBudget>,
        mut resources: RetainedResources,
        trace: impl FnOnce(u64, &T),
    ) -> Result<Self, Status> {
        Self::with_admission(message, connection, None, &mut resources, trace)
    }
    /// Move an existing generation ticket without charging the same raw payload
    /// twice. Its purpose class stays Snapshot until its final transport owner drops.
    pub fn with_preallocated(
        message: T,
        connection: &Arc<MemoryBudget>,
        lease: MemoryLease,
        mut resources: RetainedResources,
    ) -> Result<Self, Status> {
        Self::with_admission(message, connection, Some(lease), &mut resources, |_, _| {})
    }
    fn with_admission(
        message: T,
        connection: &Arc<MemoryBudget>,
        preallocated: Option<MemoryLease>,
        resources: &mut RetainedResources,
        trace: impl FnOnce(u64, &T),
    ) -> Result<Self, Status> {
        let send = transport_trace_id();
        if send != 0 {
            transport_trace(format_args!(
                "event=start send={send} connection={} message={} preallocated={}",
                connection.trace_id(),
                std::any::type_name::<T>(),
                preallocated.is_some()
            ));
        }
        let assigned = |scope: &str, phase: &str, lease: &MemoryLease| {
            if send != 0 {
                transport_trace(format_args!(
                    "event=assign send={send} scope={scope} phase={phase} lease={} bytes={}",
                    lease.trace_id(),
                    lease.bytes()
                ));
            }
        };
        // Keep the RPC status unchanged. The local trace identifies which
        // reservation failed without logging payloads or peer data.
        let refused = |scope: &str, phase: &str, error: kaspa_core::memory_budget::MemoryBudgetError| {
            if send != 0 {
                transport_trace(format_args!(
                    "event=refused send={send} scope={scope} phase={phase} requested={} available={} external={}",
                    error.requested_bytes,
                    error.available_bytes,
                    error.external_reason.is_some()
                ));
            }
            log::debug!("outbound admission scope={scope} phase={phase} {error}");
            Status::resource_exhausted(error.to_string())
        };
        // Adopt every existing generation owner before any fallible admission.
        // Field declaration order frees message before tickets, including errors.
        let mut item =
            Self { send, message, raw: preallocated, local_raw: None, resources: std::mem::take(resources), scratch: Vec::new() };
        let owned = (std::mem::size_of::<T>() as u64).saturating_add(item.message.retained_heap_bytes()).saturating_add(128);
        // Trace size even if the first raw admission fails. Keep the normal fast
        // refusal path free of the extra encoded_len traversal when tracing is off.
        let traced_peak = (send != 0).then(|| {
            let encoded = item.message.encoded_len() as u64;
            let peak = codec_peak(encoded);
            transport_trace(format_args!("event=estimate send={send} encoded={encoded} retained={owned} codec={peak}"));
            trace(send, &item.message);
            peak
        });
        if let Some(lease) = item.raw.as_mut() {
            if lease.bytes() < owned {
                if send != 0 {
                    transport_trace(format_args!(
                        "event=refused send={send} scope=process phase=preallocated requested={owned} available={}",
                        lease.bytes()
                    ));
                }
                return Err(Status::resource_exhausted("preallocated envelope is smaller than retained payload"));
            }
            let actual = lease.split(owned).map_err(|e| refused("process", "split", e))?;
            // Actual stays charged continuously; return only unused headroom.
            item.raw = Some(actual);
        } else {
            item.raw = Some(
                global_memory_budget()
                    .try_reserve_retained(MemoryClass::Transport, owned)
                    .map_err(|e| refused("process", "retained", e))?,
            );
        }
        assigned("process", "retained", item.raw.as_ref().unwrap());
        item.local_raw =
            Some(connection.try_reserve_retained(MemoryClass::Transport, owned).map_err(|e| refused("connection", "retained", e))?);
        assigned("connection", "retained", item.local_raw.as_ref().unwrap());
        let peak = traced_peak.unwrap_or_else(|| codec_peak(item.message.encoded_len() as u64));
        item.scratch
            .push(global_memory_budget().try_reserve(MemoryClass::Transport, peak).map_err(|e| refused("process", "codec", e))?);
        assigned("process", "codec", &item.scratch[0]);
        item.scratch.push(connection.try_reserve(MemoryClass::Transport, peak).map_err(|e| refused("connection", "codec", e))?);
        assigned("connection", "codec", &item.scratch[1]);
        item.raw.as_ref().unwrap().materialized();
        item.local_raw.as_ref().unwrap().materialized();
        Ok(item)
    }
}

/// Encoder admits its simultaneous scratch/output allocations before prost writes.
/// tonic moves both these and the original queue resources into the actual Bytes
/// owner. Bytes clones/slices made by h2 therefore retain every ticket.
pub struct BudgetedProstCodec<T, U>(PhantomData<fn() -> (T, U)>);
impl<T, U> Default for BudgetedProstCodec<T, U> {
    fn default() -> Self {
        Self(PhantomData)
    }
}
pub struct BudgetedEncoder<T> {
    resources: RetainedResources,
    scratch: Vec<MemoryLease>,
    marker: PhantomData<fn() -> T>,
}
impl<T, U> Codec for BudgetedProstCodec<T, U>
where
    T: Message + Send + 'static,
    U: Message + Default + Send + 'static,
{
    type Encode = Outbound<T>;
    type Decode = U;
    type Encoder = BudgetedEncoder<T>;
    type Decoder = <tonic_prost::ProstCodec<T, U> as Codec>::Decoder;
    fn encoder(&mut self) -> Self::Encoder {
        BudgetedEncoder { resources: Vec::new(), scratch: Vec::new(), marker: PhantomData }
    }
    fn decoder(&mut self) -> Self::Decoder {
        tonic_prost::ProstCodec::<T, U>::default().decoder()
    }
}
impl<T: Message> Encoder for BudgetedEncoder<T> {
    type Item = Outbound<T>;
    type Error = Status;
    fn encoded_len(&self, item: &Self::Item) -> Option<usize> {
        Some(item.message.encoded_len())
    }
    fn encode(&mut self, mut item: Self::Item, dst: &mut EncodeBuf<'_>) -> Result<(), Status> {
        // Transfer before writing: partial-buffer errors retain their tickets
        // until tonic has freed the actual scratch allocations.
        if item.send != 0 {
            transport_trace(format_args!("event=encode send={}", item.send));
        }
        self.scratch.append(&mut item.scratch);
        self.resources.append(&mut item.resources);
        self.resources.push(Box::new(item.raw.take().unwrap()));
        self.resources.push(Box::new(item.local_raw.take().unwrap()));
        let result = item.message.encode(dst).map_err(|e| Status::internal(e.to_string()));
        if item.send != 0 {
            transport_trace(format_args!("event=encode_result send={} success={}", item.send, result.is_ok()));
        }
        result
    }
    fn take_resources(&mut self) -> RetainedResources {
        for lease in self.scratch.drain(..) {
            lease.materialized();
            if lease.trace_id() != 0 {
                // Tonic also takes resources to discard them on encode failure.
                transport_trace(format_args!("event=to_tonic lease={}", lease.trace_id()));
            }
            self.resources.push(Box::new(lease));
        }
        std::mem::take(&mut self.resources)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transport23_codec_boundaries_use_fixed_available_bytes() {
        // The eight observed headrooms are arithmetic inputs only. No payload allocation.
        for (available, max_encoded) in [
            (517_616_508, 172_473_300),
            (576_853_071, 192_218_821),
            (2_118_788_169, 706_197_187),
            (2_145_955_410, 715_252_934),
            (2_129_899_150, 709_900_847),
            (2_099_794_365, 699_865_919),
            (2_145_955_410, 715_252_934),
            (2_129_899_150, 709_900_847),
        ] {
            assert_eq!(codec_peak(max_encoded), available - available % 3);
            assert!(codec_peak(max_encoded + 1) > available);
        }
        assert_eq!(codec_peak(u64::MAX / 2), u64::MAX);
        assert_eq!(codec_peak(u64::MAX), u64::MAX);
    }

    #[test]
    fn window50_single_and_paired_reservations_hold_the_limit() {
        // Logical bytes only. Neither the phase nor the owner can be
        // reconstructed from the old process-wide available byte counts.
        let limit = 3_u64 << 30;
        let held = 1_091_326_322;
        let shared = MemoryBudget::new(limit, [limit; 4]);
        let reserve = |n| shared.try_reserve(MemoryClass::Transport, n);
        let first = reserve(held).unwrap();
        let second = reserve(held).unwrap();
        for (owners, lease) in [(2, second), (1, first)] {
            for (encoded, request) in [(1_046_319_755, 3_139_155_873), (1_046_319_750, 3_139_155_858)] {
                assert_eq!(codec_peak(encoded), request);
                let Err(refusal) = reserve(request) else { panic!("oversubscribed transport") };
                assert_eq!(refusal.available_bytes, limit - owners * held);
                assert_eq!(shared.snapshot().reserved_bytes, owners * held);
            }
            drop(lease);
        }
        assert_eq!(shared.snapshot().reserved_bytes, 0);
        assert!(reserve(codec_peak(1_046_319_755)).is_ok());
        assert_eq!(shared.snapshot().reserved_bytes, 0);
    }

    #[test]
    fn counts_unused_capacity_and_nested_empty_values() {
        let mut values: Vec<Vec<u8>> = Vec::with_capacity(10);
        values.push(Vec::with_capacity(4096));
        assert_eq!(values.retained_heap_bytes(), 10 * std::mem::size_of::<Vec<u8>>() as u64 + 4096);
        values.clear();
        assert_eq!(values.retained_heap_bytes(), 10 * std::mem::size_of::<Vec<u8>>() as u64);
    }
}
