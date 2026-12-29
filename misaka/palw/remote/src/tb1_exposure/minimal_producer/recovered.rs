//! Rebind persisted local results before classifying a miss, reserving a
//! signature, or returning an already signed Original to the caller.
use super::{ExecRegistration, Hash64, Numerical, Outcome, ProducerWorkV1, invalid, io, ml_dsa_87};
use crate::tb1_exposure::exec_input::material_request::LOCAL_ORIGINAL_DOMAIN;
use kaspa_consensus_core::{
    palw_gc2::runtime::{ORIGINAL_BINDING_DOMAIN, OriginalBinding},
    palw_tb1::qf1_original_carrier::{Qf1OriginalCarrier, signing_id},
};
use misaka_palw_tir_exec::node::decoder_work::{DecoderWork, hex64_work_ticket};

struct Source {
    chain: Hash64,
    registration: [u8; 64],
    slot: u64,
    descriptor: Hash64,
    label: [u8; 32],
    attempt: Hash64,
    work_key: Hash64,
}

impl Source {
    fn check(&self, n: &Numerical) -> io::Result<()> {
        let encoded = borsh::to_vec(&n.body)?;
        let body = encoded.as_slice().try_into().map_err(invalid)?;
        if n.attempt != self.attempt
            || n.work_key != self.work_key
            || n.claim != signing_id(&self.chain.as_bytes(), &self.registration, self.slot, &self.label, body)
            || n.body.ticket
                != hex64_work_ticket(&self.descriptor.as_bytes(), &self.label, &n.body.counts, &n.body.roots).map_err(invalid)?
        {
            return Err(invalid("SigningStateUncertain: numerical identity or Ticket changed"));
        }
        Ok(())
    }

    fn check_miss_input(&self, n: &Numerical, tokens: &[u32], width: u32) -> io::Result<()> {
        let work = DecoderWork::new(self.label, self.descriptor.as_bytes(), tokens, width).map_err(invalid)?;
        if work.input_commitment().map_err(invalid)? != (n.body.counts[0], n.body.roots[0]) {
            return Err(invalid("SigningStateUncertain: numerical miss changed its rendered input"));
        }
        Ok(())
    }
}

pub(super) fn check(w: &ProducerWorkV1, r: &ExecRegistration<'_>, n: &Numerical) -> io::Result<Option<OriginalBinding>> {
    let source = Source {
        chain: w.offer.offer.network,
        registration: r.key,
        slot: w.proposal.context().map_err(|e| invalid(format!("{e:?}")))?.exec_slot,
        descriptor: w.offer.offer.job.descriptor,
        label: w.input.container_label(),
        attempt: w.input.canonical_attempt(),
        work_key: w.input.work_key(),
    };
    source.check(n)?;
    if !r.ticket_qualifies(&n.body.ticket).map_err(invalid)? {
        // The runtime's Original binding intentionally rejects non-winning
        // Tickets. Check their geometry and full input independently.
        w.runtime.check_work_counts(n.body.counts).map_err(|e| invalid(format!("producer counts: {e:?}")))?;
        source.check_miss_input(n, w.input.tokens(), w.runtime.spec().width)?;
        return Ok(None);
    }
    w.runtime
        .proposed_original_binding(&w.input, n.claim, n.body.counts, n.body.roots, n.body.ticket)
        .map(Some)
        .map_err(|e| invalid(format!("Original full-width binding: {e:?}")))
}

fn check_outcome(n: &Numerical, ticket: [u8; 32], winner: bool, packet: Option<Hash64>) -> io::Result<()> {
    if ticket != n.body.ticket || packet != winner.then_some(n.claim) {
        return Err(invalid("SigningStateUncertain: retained result changed its Ticket, qualification or Claim"));
    }
    Ok(())
}

fn check_opening<'a>(
    n: &Numerical,
    expected: Option<OriginalBinding>,
    prompt: &[u32],
    payload: &'a [u8],
) -> io::Result<Qf1OriginalCarrier<'a>> {
    let carrier = Qf1OriginalCarrier::decode(payload).map_err(|_| invalid("malformed retained Original"))?;
    let annex = carrier.gc2.ok_or_else(|| invalid("missing retained GC2 binding"))?;
    if carrier.body.as_slice() != borsh::to_vec(&n.body)?.as_slice()
        || Some(annex.binding) != expected
        || !annex.job_tokens.is_some_and(|tokens| tokens.matches_tokens(prompt))
    {
        return Err(invalid("SigningStateUncertain: retained Original changed its computation or prompt"));
    }
    Ok(carrier)
}

pub(super) fn outcome(
    n: &Numerical,
    expected: Option<OriginalBinding>,
    prior: &Outcome,
    prompt: &[u32],
    owner: &ml_dsa_87::MLDSA87KeyPair,
) -> io::Result<()> {
    check_outcome(n, prior.ticket, expected.is_some(), prior.packet.as_ref().map(|p| p.claim))?;
    let Some(packet) = &prior.packet else { return Ok(()) };
    let payload = packet.payloads.first().ok_or_else(|| invalid("missing retained Original"))?;
    let carrier = check_opening(n, expected, prompt, payload)?;
    let annex = carrier.gc2.ok_or_else(|| invalid("missing retained GC2 binding"))?;
    if kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify(
        &owner.verification_key,
        n.claim.as_byte_slice(),
        LOCAL_ORIGINAL_DOMAIN,
        &ml_dsa_87::MLDSA87Signature::new(*carrier.signature),
    )
    .is_err()
        || kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify(
            &owner.verification_key,
            annex.binding.message().map_err(|e| invalid(format!("{e:?}")))?.as_byte_slice(),
            ORIGINAL_BINDING_DOMAIN,
            &ml_dsa_87::MLDSA87Signature::new(*annex.signature),
        )
        .is_err()
    {
        return Err(invalid("SigningStateUncertain: retained signed Original differs from selected input or execution"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tb1_exposure::exec_input::material_request::LocalOriginalBody;

    fn fixture() -> (Source, Numerical) {
        let h = Hash64::from_u64_word;
        let s =
            Source { chain: h(1), registration: [2; 64], slot: 3, descriptor: h(4), label: [5; 32], attempt: h(6), work_key: h(7) };
        let mut work = DecoderWork::new(s.label, s.descriptor.as_bytes(), &[11, 12], 1).unwrap();
        work.position(0, 1, h(8), None).unwrap();
        work.position(1, 1, h(9), Some((0, &[0; 4]))).unwrap();
        let done = work.finish(&[13], None, 1).unwrap();
        let body = LocalOriginalBody { counts: done.counts, roots: done.roots, ticket: done.ticket };
        let claim = signing_id(
            &s.chain.as_bytes(),
            &s.registration,
            s.slot,
            &s.label,
            borsh::to_vec(&body).unwrap().as_slice().try_into().unwrap(),
        );
        let n = Numerical { body, claim, attempt: s.attempt, work_key: s.work_key };
        (s, n)
    }

    #[test]
    fn misses_are_bound_to_the_selected_input_and_execution_even_before_signing() {
        let (mut s, n) = fixture();
        s.check(&n).unwrap();
        s.check_miss_input(&n, &[11, 12], 1).unwrap();
        assert!(s.check_miss_input(&n, &[12, 11], 1).is_err());
        assert!(s.check_miss_input(&n, &[11], 1).is_err());
        for id in [0, 1, 2] {
            let mut stale = n.clone();
            match id {
                0 => stale.attempt = Hash64::default(),
                1 => stale.work_key = Hash64::default(),
                _ => stale.claim = Hash64::default(),
            }
            assert!(s.check(&stale).is_err());
        }
        let mut stale = n.clone();
        stale.body.ticket[0] ^= 1;
        stale.claim = signing_id(
            &s.chain.as_bytes(),
            &s.registration,
            s.slot,
            &s.label,
            borsh::to_vec(&stale.body).unwrap().as_slice().try_into().unwrap(),
        );
        assert!(s.check(&stale).is_err());
        s.slot += 1;
        assert!(s.check(&n).is_err());
    }

    #[test]
    fn retained_o2_requires_exact_prompt_and_selected_full_width_binding() {
        use kaspa_consensus_core::palw_gc2::original::{JobTokenOpening, OriginalAnnex};
        let (_, n) = fixture();
        let prompt = [7, 8, 9];
        let body = borsh::to_vec(&n.body).unwrap();
        let binding = OriginalBinding {
            version: 1,
            execution_context: Hash64::from_u64_word(7),
            attempt: n.attempt,
            work_key: n.work_key,
            original: n.claim,
            body: Hash64::from_u64_word(13),
        };
        // Exercise only carrier decoding and content checks. Production
        // verifies both owner signatures separately after these checks.
        let signature = [0; kaspa_consensus_core::mldsa87_primitives::MLDSA87_SIGNATURE_LEN];
        let mut carrier = Qf1OriginalCarrier {
            signature: &signature,
            body: body.as_slice().try_into().unwrap(),
            gc2: Some(OriginalAnnex {
                binding,
                signature: &signature,
                job_tokens: Some(JobTokenOpening::from_tokens(&prompt).unwrap()),
            }),
        };
        let bytes = carrier.encode();
        check_opening(&n, Some(binding), &prompt, &bytes).unwrap();
        assert!(check_opening(&n, Some(binding), &[7, 9, 8], &bytes).is_err());
        let other = OriginalBinding { work_key: Hash64::from_u64_word(42), ..binding };
        assert!(check_opening(&n, Some(other), &prompt, &bytes).is_err());
        carrier.gc2.as_mut().unwrap().job_tokens = None;
        assert!(check_opening(&n, Some(binding), &prompt, &carrier.encode()).is_err());
    }

    #[test]
    fn a_retained_outcome_cannot_swap_a_miss_and_a_qualified_original() {
        let (_, n) = fixture();
        let mut ticket = n.body.ticket;
        check_outcome(&n, ticket, false, None).unwrap();
        check_outcome(&n, ticket, true, Some(n.claim)).unwrap();
        assert!(check_outcome(&n, ticket, true, None).is_err());
        assert!(check_outcome(&n, ticket, false, Some(n.claim)).is_err());
        assert!(check_outcome(&n, ticket, true, Some(Hash64::default())).is_err());
        ticket[0] ^= 1;
        assert!(check_outcome(&n, ticket, false, None).is_err());
    }
}
