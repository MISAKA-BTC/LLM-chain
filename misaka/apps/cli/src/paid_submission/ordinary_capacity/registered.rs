//! Necessary ordinary paid EXEC checks before a PREPARED pair exists.
//! The authenticated decoder already includes any active GC2 frame substitution.
use kaspa_consensus_core::palw_qf1::decoder_spec::RegisteredDecoder;

pub(super) fn check_limits(
    decoder: &RegisteredDecoder,
    job_tokens: u32,
    decode_limit: u32,
    max_leaves: u64,
    court_limit: u64,
) -> Result<(), &'static str> {
    if decode_limit != decoder.spec.max_new_tokens {
        return Err("paid Job decode limit differs from the registered HEX64 decoder");
    }
    if !decoder.accepts_exec(decoder.vocab, decoder.max_positions, job_tokens, decode_limit) {
        return Err("paid Job is empty or exceeds the registered HEX64 context");
    }
    // Ordinary capacity is evaluated only for a ticket-qualified PANEL. Even
    // when early EOS is possible the reservation must cover the full answer.
    if max_leaves < decoder.required_trace_capacity(job_tokens, true) {
        return Err("paid Job trace cannot cover the full registered HEX64 decode");
    }
    if max_leaves > court_limit {
        return Err("paid Job trace exceeds the selected Court limit");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_qf1::decoder_spec::DecoderSpec;

    fn decoder() -> RegisteredDecoder {
        RegisteredDecoder {
            descriptor: Default::default(),
            class_id: Default::default(),
            spec: DecoderSpec {
                program_digest: [0; 64],
                inventory_root: [0; 64],
                inventory_leaves: 1,
                tokenizer_id: [0; 64],
                max_new_tokens: 4,
                eos: Some(1),
                block: 0,
                layer: 0,
                node: 0,
                slot: 0,
                width: 64,
            },
            vocab: 256,
            max_positions: 80,
            frame_tokens: 64,
        }
    }

    #[test]
    fn full_context_includes_final_answer_without_an_extra_input_position() {
        let d = decoder();
        assert_eq!(check_limits(&d, 13, 4, 81, 81), Ok(()));
        assert!(check_limits(&d, 14, 4, 82, 82).is_err());
        assert!(check_limits(&d, 0, 4, 81, 81).is_err());
        assert!(check_limits(&d, u32::MAX, 4, u64::MAX, u64::MAX).is_err());
    }

    #[test]
    fn early_eos_does_not_reduce_the_required_reservation() {
        let d = decoder();
        assert_eq!(d.minimum_trace_leaves(1), 66);
        assert!(check_limits(&d, 1, 4, 66, 70).is_err());
        assert!(check_limits(&d, 1, 4, 68, 70).is_err());
        assert_eq!(check_limits(&d, 1, 4, 69, 70), Ok(()));
        assert_eq!(check_limits(&d, 1, 4, 70, 70), Ok(()));
        assert!(check_limits(&d, 1, 4, 71, 70).is_err());
    }

    #[test]
    fn exact_decode_and_effective_frame_are_required() {
        let mut d = decoder();
        for limit in [0, 1, 3, 5, u32::MAX] {
            assert!(check_limits(&d, 1, limit, 69, 70).is_err());
        }
        d.frame_tokens = 65;
        assert!(check_limits(&d, 1, 4, 69, 70).is_err());
        assert_eq!(check_limits(&d, 1, 4, 70, 70), Ok(()));
    }
}
