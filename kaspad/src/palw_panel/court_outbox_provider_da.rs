//! Local provenance for an ordinary DA answer built from a provider response.
//! The packet stays owned by the normal outbox. Only fixed-size metadata and
//! its reservation are retained here.
use super::{CourtMoveKeyV1, CourtMoveV1, Hash64, PalwConsensusObjectV2};
use kaspa_consensus_core::{
    palw_da_rcore_v1::{PalwDaAnswerV1, PalwDaUnitV1},
    palw_legacy_answer_chunks_v2::PalwLegacyAnswerManifestPinV2,
    palw_native_resource_v1::NativeHeapV1,
    palw_producer_v2::PalwDisclosureDutyV1,
    palw_step_refute::PalwTraceEventDisclosureV1,
};
use kaspa_core::memory_budget::{MemoryClass, MemoryLease, global_memory_budget};
use misaka_palw_remote::evidence::ClaimRoots;

const MAX_PROVIDER_DA_ANSWERS: usize = 64;

pub(in crate::palw_panel) struct ProviderDaBuiltAnswerV1 {
    pub object: PalwConsensusObjectV2,
    pub manifest: Option<PalwLegacyAnswerManifestPinV2>,
}

#[derive(Clone)]
pub(in crate::palw_panel) struct ProviderDaStampV1 {
    pub duty: PalwDisclosureDutyV1,
    pub roots: ClaimRoots,
    pub manifest: Option<PalwLegacyAnswerManifestPinV2>,
}

impl ProviderDaStampV1 {
    pub(in crate::palw_panel) fn is_flat(object: &PalwConsensusObjectV2) -> bool {
        matches!(
            object,
            PalwConsensusObjectV2::MaterialDisclosedV2 { answer: PalwDaAnswerV1::Event(PalwTraceEventDisclosureV1::Flat { .. }), .. }
        )
    }

    fn matches_packet(&self, object: &PalwConsensusObjectV2) -> bool {
        use PalwConsensusObjectV2 as O;
        let (claim, unit, discloser) = match object {
            O::MaterialDisclosedV2 { claim, unit, discloser, .. } => (*claim, *unit, *discloser),
            O::LegacyHeldAnsweredV2 { answer } => (answer.claim, PalwDaUnitV1::LegacyHeldV2(answer.unit), answer.discloser),
            O::LegacyHeldAnswerDeclaredV2 { declaration } => {
                (declaration.claim, PalwDaUnitV1::LegacyHeldV2(declaration.unit), declaration.discloser)
            }
            O::LegacyHeldAnswerChunkV2 { chunk } => (chunk.claim, PalwDaUnitV1::LegacyHeldV2(chunk.unit), chunk.discloser),
            _ => return false,
        };
        (claim, unit, discloser) == (self.duty.claim_id, self.duty.unit, self.duty.discloser)
            && self.manifest.is_some() == matches!(object, O::LegacyHeldAnswerChunkV2 { .. })
    }
}

struct Entry {
    key: CourtMoveKeyV1,
    stamp: ProviderDaStampV1,
    packet: Hash64,
    payload: MemoryLease,
}

#[derive(Default)]
pub(super) struct ProviderDaGuardsV1 {
    entries: Vec<Entry>,
    frame: Option<MemoryLease>,
    in_flight: bool,
}

/// Own the EDF iterator so a prefetched digest can only be consumed with the
/// exact next packet. Nothing can replace, reorder or edit that payload.
pub(in crate::palw_panel) struct ProviderDaFlightV1 {
    moves: std::vec::IntoIter<CourtMoveV1>,
    prefetched: Option<Result<Hash64, String>>,
}

fn digest_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    if rayon::current_thread_index().is_some() {
        return None;
    }
    POOL.get_or_init(|| {
        if std::thread::available_parallelism().ok()?.get() < 2 {
            return None;
        }
        rayon::ThreadPoolBuilder::new().num_threads(2).thread_name(|i| format!("court-da-{i}")).build().ok()
    })
    .as_ref()
}

impl ProviderDaFlightV1 {
    pub(in crate::palw_panel) fn new(batch: Vec<CourtMoveV1>) -> Self {
        Self { moves: batch.into_iter(), prefetched: None }
    }

    pub(in crate::palw_panel) fn next<'a>(
        &mut self,
        outbox: &'a super::CourtOutboxV1,
    ) -> Option<(CourtMoveV1, Result<Option<&'a ProviderDaStampV1>, String>)> {
        let item = self.moves.next()?;
        let guards = &outbox.provider_da_guards;
        let Some(entry) = guards.entry((item.0, item.1, item.2)) else {
            self.prefetched = None;
            return Some((item, Ok(None)));
        };
        // Only overlap expensive identities of independent claims. The retained
        // byte charge is a scheduling hint, never an authentication result.
        const LARGE: u64 = 32 * 1024;
        let digest = if let Some(prepared) = self.prefetched.take() {
            prepared
        } else if entry.payload.bytes() >= LARGE
            && let Some((s, r, b, object)) = self.moves.as_slice().first()
            && let Some(other) = guards.entry((*s, *r, *b))
            && other.stamp.duty.claim_id != entry.stamp.duty.claim_id
            && other.payload.bytes() >= LARGE
            && let Some(pool) = digest_pool()
        {
            let (first, second) =
                pool.install(|| rayon::join(|| ProviderDaGuardsV1::digest(&item.3), || ProviderDaGuardsV1::digest(object)));
            self.prefetched = Some(second);
            first
        } else {
            ProviderDaGuardsV1::digest(&item.3)
        };
        // Recheck against the live guard in EDF order. The caller independently
        // re-reads the selected session before funding, signing and submission.
        Some((item, entry.checked_stamp(digest)))
    }
}

impl Entry {
    fn checked_stamp(&self, digest: Result<Hash64, String>) -> Result<Option<&ProviderDaStampV1>, String> {
        if digest? != self.packet {
            return Err("provider DA queue key refers to a different packet".into());
        }
        Ok(Some(&self.stamp))
    }
}

impl ProviderDaGuardsV1 {
    /// A queue key is a debounce hash, not packet identity.
    fn digest(object: &PalwConsensusObjectV2) -> Result<Hash64, String> {
        struct Writer(blake2b_simd::State);
        impl std::io::Write for Writer {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.update(bytes);
                Ok(bytes.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut writer = Writer(blake2b_simd::Params::new().hash_length(64).key(b"misaka-node/provider-da-queue/v1").to_state());
        borsh::BorshSerialize::serialize(object, &mut writer).map_err(|e| e.to_string())?;
        Ok(Hash64::from_bytes(*writer.0.finalize().as_array()))
    }

    pub(super) fn insert(
        &mut self,
        key: CourtMoveKeyV1,
        stamp: ProviderDaStampV1,
        object: &PalwConsensusObjectV2,
    ) -> Result<(), String> {
        if self.entries.len() >= MAX_PROVIDER_DA_ANSWERS || self.entries.iter().any(|entry| entry.key == key) {
            return Err("provider DA outbox metadata is full or the key is in use".into());
        }
        if !stamp.matches_packet(object) {
            return Err("provider DA packet differs from its duty".into());
        }
        let packet = Self::digest(object)?;
        if self.frame.is_none() {
            let bytes = (MAX_PROVIDER_DA_ANSWERS * std::mem::size_of::<Entry>()) as u64;
            let frame = global_memory_budget().try_reserve(MemoryClass::Transport, bytes).map_err(|e| e.to_string())?;
            self.entries.try_reserve_exact(MAX_PROVIDER_DA_ANSWERS).map_err(|e| e.to_string())?;
            frame.materialized();
            self.frame = Some(frame);
        }
        let coverage = object.native_heap_v1("provider DA outbox payload");
        let bytes = coverage.bytes().ok_or_else(|| coverage.to_string())?;
        let payload = global_memory_budget().try_reserve_retained(MemoryClass::Transport, bytes).map_err(|e| e.to_string())?;
        self.entries.push(Entry { key, stamp, packet, payload });
        Ok(())
    }

    fn entry(&self, key: CourtMoveKeyV1) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.key == key)
    }

    #[cfg(test)]
    pub(super) fn stamp(&self, key: CourtMoveKeyV1, object: &PalwConsensusObjectV2) -> Result<Option<&ProviderDaStampV1>, String> {
        let Some(entry) = self.entry(key) else { return Ok(None) };
        entry.checked_stamp(Self::digest(object))
    }

    pub(super) fn start_flush(&mut self) {
        self.in_flight = true;
    }

    pub(super) fn finish_flush(&mut self, pending: &[CourtMoveV1]) {
        self.in_flight = false;
        self.prune(pending);
    }

    pub(super) fn prune(&mut self, pending: &[CourtMoveV1]) {
        if !self.in_flight {
            self.entries.retain(|entry| pending.iter().any(|(s, r, b, _)| (*s, *r, *b) == entry.key));
        }
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        palw_legacy_answer_chunks_v2::{PalwLegacyAnswerChunkV2, PalwLegacyAnswerDeclarationV2},
        palw_legacy_held_da_v2::PalwLegacyHeldUnitV2,
        palw_producer_v2::PalwDisclosureRoleV1,
        palw_state_v2::PalwBondKeyV2,
        tx::TransactionOutpoint,
    };

    fn fixture(id: u64, bytes: u32) -> (ProviderDaStampV1, PalwLegacyAnswerChunkV2) {
        let hash = Hash64::from_u64_word;
        let discloser = PalwBondKeyV2(TransactionOutpoint::new(hash(1), 0));
        let chunk = PalwLegacyAnswerChunkV2 {
            claim: hash(id),
            unit: PalwLegacyHeldUnitV2::PromptIds { chunk: 0 },
            discloser,
            answer_digest: hash(3),
            index: 0,
            bytes: vec![id as u8; bytes as usize],
        };
        let roots = ClaimRoots {
            network_domain: hash(4),
            trace_root: hash(5),
            output_root: hash(6),
            execution_root: hash(7),
            trace_chunk_count: 1,
            retention_deadline: 120,
        };
        let duty = PalwDisclosureDutyV1 {
            claim_id: chunk.claim,
            accepted_block: hash(8),
            class_id: hash(9),
            artifact_root: hash(10),
            executor_bond: discloser,
            discloser,
            role: PalwDisclosureRoleV1::Producer,
            signer_rank: 0,
            unit: PalwDaUnitV1::LegacyHeldV2(chunk.unit),
            deadline_daa: 100,
            disclose_window_daa: 20,
            in_run_rows: 1,
            trace_root: roots.trace_root,
            execution_root: roots.execution_root,
            free_prompt: false,
            job_identity: hash(11),
        };
        let declaration = PalwLegacyAnswerDeclarationV2 {
            version: 2,
            claim: chunk.claim,
            unit: chunk.unit,
            discloser: chunk.discloser,
            part_bytes: bytes,
            total_bytes: u64::from(bytes),
            chunk_digests: vec![kaspa_consensus_core::palw_legacy_answer_chunks_v2::palw_legacy_answer_chunk_digest_v2(
                0,
                &chunk.bytes,
            )],
            answer_digest: chunk.answer_digest,
            signature: vec![],
        };
        let manifest = Some(PalwLegacyAnswerManifestPinV2::new(&declaration, 99).unwrap());
        (ProviderDaStampV1 { duty, roots, manifest }, chunk)
    }

    fn large_queue(count: u64) -> super::super::CourtOutboxV1 {
        let mut outbox = super::super::CourtOutboxV1::default();
        for id in (1..=count).rev() {
            let (mut stamp, chunk) = fixture(id, 90_000);
            stamp.duty.deadline_daa = 100 + id;
            let object = PalwConsensusObjectV2::LegacyHeldAnswerChunkV2 { chunk: Box::new(chunk) };
            outbox.try_push_provider_da((stamp.duty.claim_id, 1, true), object, 100 + id, stamp).unwrap();
        }
        outbox
    }

    #[test]
    fn court_da_flight_preserves_edf_and_rechecks_each_packet() {
        let mut outbox = large_queue(5);
        let mut batch = outbox.try_take_priority().unwrap();
        // A stale packet in the second slot must fail independently.
        let PalwConsensusObjectV2::LegacyHeldAnswerChunkV2 { chunk } = &mut batch[1].3 else { unreachable!() };
        chunk.bytes[0] ^= 1;
        let mut flight = ProviderDaFlightV1::new(batch);
        for id in 1..=5 {
            let ((s, r, b, object), result) = flight.next(&outbox).unwrap();
            assert_eq!(s, Hash64::from_u64_word(id));
            assert_eq!(result.is_err(), matches!(id, 2 | 4));
            let expected = outbox.provider_da_stamp((s, r, b), &object);
            assert_eq!(result.map(|v| v.unwrap().duty.deadline_daa), expected.map(|v| v.unwrap().duty.deadline_daa));
            if id == 1 {
                assert_eq!(flight.prefetched.is_some(), digest_pool().is_some());
            }
            if id == 3 {
                // A guard changing after preparation must still be consulted.
                outbox.provider_da_guards.entries.iter_mut().find(|e| e.key.0 == Hash64::from_u64_word(4)).unwrap().packet =
                    Hash64::default();
            }
        }
        assert!(flight.next(&outbox).is_none());
        drop(flight);
        outbox.finish_fixture_flush(vec![]);
        assert!(outbox.provider_da_guards.is_empty());
    }

    #[test]
    fn court_da_flight_keeps_same_claim_and_unstamped_moves_serial() {
        let mut outbox = large_queue(1);
        let (stamp, chunk) = fixture(1, 90_000);
        let object = PalwConsensusObjectV2::LegacyHeldAnswerChunkV2 { chunk: Box::new(chunk) };
        let claim = stamp.duty.claim_id;
        outbox.try_push_provider_da((claim, 2, true), object.clone(), 101, stamp).unwrap();
        outbox.push_pending((claim, 3, true, object));
        let mut flight = ProviderDaFlightV1::new(outbox.try_take_priority().unwrap());
        for round in 1..=3 {
            let ((_, actual, _, _), result) = flight.next(&outbox).unwrap();
            assert_eq!(actual, round);
            assert_eq!(result.unwrap().is_some(), round != 3);
            assert!(flight.prefetched.is_none());
        }
        assert!(flight.next(&outbox).is_none());
    }

    #[test]
    #[ignore = "timing comparison of serial and paired provider DA identity checks"]
    fn court_da_flight_benchmark() {
        use std::time::Instant;
        let mut outbox = large_queue(32);
        let batch = outbox.try_take_priority().unwrap();
        let mut samples = [Vec::new(), Vec::new()];
        for iteration in 0..=100 {
            for lane in [iteration % 2, 1 - iteration % 2] {
                let moves = batch.clone();
                let start = Instant::now();
                if lane == 0 {
                    for (s, r, b, object) in moves {
                        assert!(outbox.provider_da_stamp((s, r, b), &object).unwrap().is_some());
                    }
                } else {
                    let mut flight = ProviderDaFlightV1::new(moves);
                    let mut count = 0;
                    while let Some((_, result)) = flight.next(&outbox) {
                        assert!(result.unwrap().is_some());
                        count += 1;
                    }
                    assert_eq!(count, batch.len());
                }
                if iteration > 0 {
                    samples[lane].push(start.elapsed().as_micros());
                }
            }
        }
        for times in &mut samples {
            times.sort_unstable();
        }
        for (variant, times) in ["serial", "paired"].into_iter().zip(&samples) {
            eprintln!(
                "court_da variant={variant} pool={} packets=32 bytes_each=90000 samples={} p50_us={} p95_us={} p99_us={}",
                digest_pool().is_some(),
                times.len(),
                times[49],
                times[94],
                times[98]
            );
        }
    }

    #[test]
    fn provider_da_packet_identity_survives_flight_and_retry() {
        let (stamp, mut chunk) = fixture(2, 1);
        let object = PalwConsensusObjectV2::LegacyHeldAnswerChunkV2 { chunk: Box::new(chunk.clone()) };
        let key = (stamp.duty.claim_id, 1, true);
        let mut outbox = super::super::CourtOutboxV1::default();
        outbox.try_push_provider_da(key, object, 100, stamp).unwrap();
        let batch = outbox.take_priority();
        assert!(outbox.provider_da_stamp(key, &batch[0].3).unwrap().is_some());

        chunk.bytes[0] ^= 1;
        let different = PalwConsensusObjectV2::LegacyHeldAnswerChunkV2 { chunk: Box::new(chunk) };
        assert!(outbox.provider_da_stamp(key, &different).is_err());
        outbox.finish_fixture_flush(batch);
        assert!(outbox.provider_da_stamp(key, &outbox.pending()[0].3).unwrap().is_some());

        drop(outbox.take_priority());
        outbox.finish_fixture_flush(vec![]);
        assert!(outbox.provider_da_stamp(key, &different).unwrap().is_none());
    }
}
