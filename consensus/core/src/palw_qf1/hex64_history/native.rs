//! Preserve independently reserved inventory failures through numerical Court replay.
use crate::palw_native_resource_v1::NativeDecodeErrorV1;

#[derive(Debug)]
pub(super) struct HistoryFailure(NativeDecodeErrorV1<String>);
impl From<String> for HistoryFailure {
    fn from(why: String) -> Self {
        Self(NativeDecodeErrorV1::Decode(why))
    }
}
impl From<&str> for HistoryFailure {
    fn from(why: &str) -> Self {
        Self::from(why.to_owned())
    }
}
impl From<NativeDecodeErrorV1<String>> for HistoryFailure {
    fn from(why: NativeDecodeErrorV1<String>) -> Self {
        Self(why)
    }
}
impl HistoryFailure {
    pub(super) fn into_native(self) -> NativeDecodeErrorV1<String> {
        self.0
    }
}

/// Compatibility API only. Native admission and autonomous workers use the
/// typed variants so local capacity never becomes a verdict about evidence.
pub(super) fn legacy_reason(error: NativeDecodeErrorV1<String>) -> String {
    match error {
        NativeDecodeErrorV1::Decode(why) => why,
        NativeDecodeErrorV1::Resource(why) => format!("local Court inventory capacity unavailable: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_native_resource_v1::{NativeDemandCheckerV1, NativeSnapshotResourceLimitsV1};
    use crate::palw_qf1::{decoder_spec::DecoderSpec, hex64_history::*};

    fn params() -> ([u8; 64], Vec<u8>) {
        let execution = crate::palw_tir_court_v1::test_support::tiny_execution(None);
        let program = execution.binding.class.program;
        let p = TirProgramV1::decode_canonical(&program).unwrap();
        let spec = DecoderSpec {
            program_digest: *blake2b_simd::blake2b(&program).as_array(),
            inventory_root: execution.binding.artifact_root.as_bytes(),
            inventory_leaves: PalwTirInventoryIndexV1::new(&p).unwrap().leaf_count(),
            tokenizer_id: [0; 64],
            max_new_tokens: 2,
            eos: None,
            block: 0,
            layer: 0,
            node: 0,
            slot: 0,
            width: 4,
        };
        let base = spec.encode();
        let frame = blake2b_simd::Params::new().key(crate::palw_qf1::decoder_spec::DOMAIN).hash(&base).as_bytes().to_vec();
        let descriptor = *blake2b_simd::Params::new().key(b"MISAKA/PALW/TIR/hex64-decoder-frame/v1").hash(&frame).as_array();
        let mut wire = b"PALWHIS1".to_vec();
        for bytes in [base.as_slice(), frame.as_slice(), program.as_slice()] {
            wire.extend((bytes.len() as u32).to_le_bytes());
            wire.extend(bytes);
        }
        wire.push(0); // This parameter-free probe never asks the evaluator for a value.
        (descriptor, wire)
    }

    #[test]
    fn single_lane_meter_counts_only_requested_elements_and_reduction_terms() {
        let (spec, wire) = params();
        let q = with_parameters_native_v1(&spec, &wire, b"PALWHIS1", |p, _| {
            let q = Request { spec, attempt: [1; 32], ticket: [2; 32], position: 0, layer: POST_BLOCK, node: p.logits, lane: 0 };
            // The tiny program projects a four-element carry through one
            // four-term dot product, then clamps and reshapes the result.
            let (evaluated, work) = evaluate_with_work(p, &q, &mut |_, _, _| Ok(0), None)?;
            assert_eq!(work, DemandWork { elements: 4 + 1 + 1 + 1, terms: 4 });
            let legacy = evaluate(p, &q, &mut |_, _, _| Ok(0), None)?;
            assert_eq!(evaluated.computed, legacy.computed);
            assert_eq!(evaluated.coords, legacy.coords);
            assert!(evaluate_with_work(p, &q, &mut |_, _, _| Err("missing operand".into()), None).is_err());
            Ok(q)
        }).unwrap();
        // A provisional work count cannot escape failed authentication.
        assert!(matches!(
            check_with_work_native_v1(&wire, &q, &mut |_, _| Err("missing ticket opening".into())),
            Err(NativeDecodeErrorV1::Decode(_))
        ));
    }

    #[test]
    fn court_inventory_capacity_is_pending_before_evaluation_and_retry_keeps_identical_evidence() {
        let (spec, wire) = params();
        let original = wire.clone();
        let checker = NativeDemandCheckerV1::new(NativeSnapshotResourceLimitsV1 { memory_bytes: 0, database_bytes: 0 });
        let evaluated = std::cell::Cell::new(false);
        let result = with_parameters_index_v1(
            &spec,
            &wire,
            b"PALWHIS1",
            |_, _| {
                evaluated.set(true);
                Ok(7u32)
            },
            |_| match checker.reserve_requests_v1(1, 0) {
                Err(why) => Err(NativeDecodeErrorV1::Resource(why)),
                Ok(_) => panic!("one byte cannot fit in a zero-byte local reservation"),
            },
        );
        assert!(matches!(result.map_err(HistoryFailure::into_native), Err(NativeDecodeErrorV1::Resource(_))));
        assert!(!evaluated.get());
        assert_eq!(wire, original);
        assert_eq!(with_parameters_native_v1(&spec, &wire, b"PALWHIS1", |_, _| Ok(7u32)).unwrap(), 7);
        assert_eq!(wire, original);
    }

    #[test]
    fn court_inventory_malformed_stream_is_decode_before_any_native_index_reservation() {
        let (spec, wire) = params();
        for bad in [&wire[..7], b"BAD-TAG1".as_slice()] {
            let result = with_parameters_index_v1(
                &spec,
                bad,
                b"PALWHIS1",
                |_, _| -> Result<(), String> { panic!("malformed stream cannot enter numerical evaluation") },
                |_| panic!("malformed stream cannot reserve an inventory"),
            );
            assert!(matches!(result.map_err(HistoryFailure::into_native), Err(NativeDecodeErrorV1::Decode(_))));
        }
        assert!(matches!(
            verify_parameter_piece_native_v1(b"not canonical TIR", crate::Hash64::default(), &[0; 4]),
            Err(NativeDecodeErrorV1::Decode(_))
        ));
    }
}
