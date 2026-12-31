//! Numerical producer uses the ordinary decoder and retains actual position archives.
use super::{PreparedOriginalV2, invalid};
use crate::tb1_exposure::{
    exec_input::material_request::{LOCAL_ORIGINAL_DOMAIN, LocalOriginalBody},
    successor_dealer::common::retain_once,
};
use kaspa_consensus_core::{
    Hash64,
    palw_fast_worker_v1::producer::ProducerWorkV1,
    palw_tb1::{
        exec_registration::ExecRegistration,
        material_supplier::{SupplierFunding, SupplierTerms},
    },
};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_tir_exec::{
    TirExecutor,
    node::{decoder_trace::DecoderPositionTrace, decoder_work::DecoderWork},
    readout::DecoderReadout,
};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
#[derive(Clone, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub(super) struct Numerical {
    pub body: LocalOriginalBody,
    pub claim: Hash64,
    pub attempt: Hash64,
    pub work_key: Hash64,
}
struct Limited<'a> {
    file: &'a mut File,
    remaining: &'a mut u64,
}
impl Write for Limited<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > *self.remaining {
            return Err(invalid("production archive exceeded its reserved byte authority"));
        }
        let n = self.file.write(bytes)?;
        *self.remaining -= n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
fn row(file: &mut File, remaining: &mut u64, value: &serde_json::Value) -> io::Result<()> {
    let mut out = Limited { file, remaining };
    serde_json::to_writer(&mut out, value)?;
    out.write_all(b"\n")
}
fn retain(file: tempfile::NamedTempFile, root: &Path, name: &str) -> io::Result<()> {
    file.as_file().sync_all()?;
    let path = root.join(name);
    match file.persist_noclobber(&path) {
        Ok(_) => (),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
            let mut old = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path)?;
            let mut next = File::open(e.file.path())?;
            if !old.metadata()?.is_file() || old.metadata()?.len() != next.metadata()?.len() {
                return Err(invalid("SigningStateUncertain: retained production archive changed"));
            }
            let (mut a, mut b) = ([0; 8192], [0; 8192]);
            loop {
                let n = next.read(&mut a)?;
                if n == 0 {
                    break;
                }
                old.read_exact(&mut b[..n])?;
                if a[..n] != b[..n] {
                    return Err(invalid("SigningStateUncertain: retained production archive changed"));
                }
            }
        }
        Err(e) => return Err(e.error),
    }
    File::open(root)?.sync_all()
}
pub(super) fn run(
    root: &Path,
    scope: Hash64,
    model: &Path,
    w: &ProducerWorkV1,
    cap: u64,
    observation: &crate::tb1_exposure::runtime_events::Observation,
) -> io::Result<Numerical> {
    use kaspa_consensus_core::palw_tb1::qf1_original_carrier::signing_id;
    let r = ExecRegistration::inspect_context(&w.context).map_err(|_| invalid("invalid producer execution context"))?;
    let artifact = crate::registered_artifact::open_selected(model, w.offer.offer.network, r.class_id, r.model_root)?;
    if artifact.header().layout.as_slice() != w.layout || artifact.class().map_err(invalid)? != w.class {
        return Err(invalid("producer artifact differs from actual registered TIR"));
    }
    let (inventory, leaves) = artifact.inventory_root().map_err(invalid)?;
    if inventory != r.model_root || leaves != w.runtime.spec().inventory_leaves {
        return Err(invalid("producer actual weights differ from frozen model"));
    }
    artifact.check_weights_unmodified().map_err(invalid)?;
    let source = DecoderReadout::resolve(artifact.plan()).map_err(invalid)?;
    let tokens = w.input.tokens();
    let (&first, rest) = tokens.split_first().ok_or_else(|| invalid("empty native producer input"))?;
    let attempt = w.input.container_label();
    let descriptor = w.offer.offer.job.descriptor;
    let mut work = DecoderWork::new(attempt, descriptor.as_bytes(), tokens, source.width).map_err(invalid)?;
    let mut exec = TirExecutor::new(artifact.plan(), artifact.params()).map_err(invalid)?;
    let mut journal = tempfile::NamedTempFile::new_in(root)?;
    let mut archive = tempfile::NamedTempFile::new_in(root)?;
    let mut remaining = cap;
    let mut offset = 0u64;
    row(
        journal.as_file_mut(),
        &mut remaining,
        &serde_json::json!({"version":1,"chain":w.offer.offer.network,
        "close":w.proposal.execution_close,"slot":w.proposal.context().map_err(|e|invalid(format!("{e:?}")))?.exec_slot,
        "descriptor":descriptor,"attempt":faster_hex::hex_string(&attempt),"inventory":r.model_root,
        "inputTokens":tokens,"decodeLimit":r.decode_tokens,"eos":w.runtime.spec().eos,
        "gc2":{"inputProfile":"gc2-byte64-v1","canonicalAttempt":w.input.canonical_attempt(),"executionContext":w.input.context_id(),"workKey":w.input.work_key()}}),
    )?;
    // Artifact open/check and archive setup precede this numerical interval.
    // No spawn-request, join, signing or file mtime is used as an occurrence.
    let inference = observation.begin("inference_started", "inference_finished", concat!(file!(), "::run::decoder"));
    let mut next_inputs = rest.iter().copied();
    let mut token = first;
    let mut answer = Vec::new();
    let mut readout = Vec::new();
    loop {
        let pos = exec.pos();
        let next = next_inputs.next();
        let mut trace = DecoderPositionTrace::new(pos);
        trace.retain_position(w.offer.offer.job.court.max_position_tiles);
        if next.is_some() {
            exec.step(token, &mut trace).map_err(invalid)?;
        } else {
            trace.observe_readout(source.slot);
            source.step_with_trace(&mut exec, token, &mut readout, &mut trace).map_err(invalid)?;
        }
        let (tiles, root_hash) = trace.commitment(&descriptor.as_bytes()).map_err(invalid)?;
        let first_tile = trace.readout_first_tile();
        work.position(pos, tiles, root_hash, first_tile.map(|i| (i, readout.as_slice()))).map_err(invalid)?;
        let bytes = trace.take_position_archive().ok_or_else(|| invalid("producer lost actual position trace"))?;
        Limited { file: archive.as_file_mut(), remaining: &mut remaining }.write_all(&bytes)?;
        row(
            journal.as_file_mut(),
            &mut remaining,
            &serde_json::json!({"position":pos,"token":token,"tiles":tiles,
            "tileOffset":offset,"root":root_hash,"readoutFirstTile":first_tile,
            "readoutHex":first_tile.map(|_|faster_hex::hex_string(&readout))}),
        )?;
        offset = offset.checked_add(bytes.len() as u64).ok_or_else(|| invalid("producer archive offset overflow"))?;
        if let Some(input) = next {
            token = input;
            continue;
        }
        let (_, logits) = exec.logits();
        if logits.len() == 0 {
            return Err(invalid("empty decoder logits"));
        }
        let mut best = 0;
        for i in 1..logits.len() {
            if logits.get(i) > logits.get(best) {
                best = i
            }
        }
        token = u32::try_from(best).map_err(invalid)?;
        answer.push(token);
        if Some(token) == w.runtime.spec().eos || answer.len() == r.decode_tokens as usize {
            break;
        }
    }
    let result = work.finish(&answer, w.runtime.spec().eos, r.decode_tokens).map_err(invalid)?;
    let body = LocalOriginalBody { counts: result.counts, roots: result.roots, ticket: result.ticket };
    w.runtime.check_work_counts(body.counts).map_err(|e| invalid(format!("producer counts: {e:?}")))?;
    artifact.check_weights_unmodified().map_err(invalid)?;
    inference.finish("ok", None, None);
    let encoded = borsh::to_vec(&body)?;
    let slot = w.proposal.context().map_err(|e| invalid(format!("{e:?}")))?.exec_slot;
    let claim = signing_id(&w.offer.offer.network.as_bytes(), &r.key, slot, &attempt, encoded.as_slice().try_into().map_err(invalid)?);
    row(journal.as_file_mut(), &mut remaining, &serde_json::json!({"claim":claim,"body":body,"answer":answer}))?;
    // Observe the existing strict comparison, including misses. A computed
    // winning Ticket is not evidence of native admission or selected ancestry.
    let qualifies = r.ticket_qualifies(&body.ticket).map_err(invalid)?;
    observation.event(
        "natural_trial_finished",
        Some(claim),
        serde_json::json!({
        "ticket_hex":faster_hex::hex_string(&body.ticket),
        "target_hex":faster_hex::hex_string(&r.target),"qualifies":qualifies,
        "exact_integer_encoding":{"ticket":"unsigned-256-big-endian-32-bytes",
            "target":"unsigned-257-big-endian-33-bytes","comparison":"Ticket < target"},
        "native_acceptance_block":serde_json::Value::Null,"selected_state":serde_json::Value::Null}),
        concat!(file!(), "::run::ticket_qualifies"),
    );
    if qualifies {
        crate::tb1_exposure::exec_input::opening_journal::payload_retirement::require_available(root, claim)?;
        retain(archive, root, &format!("original-{claim}.tiles"))?;
        retain(journal, root, &format!("original-{claim}.jsonl"))?;
    }
    let result = Numerical { body, claim, attempt: w.input.canonical_attempt(), work_key: w.input.work_key() };
    retain_once(root, &format!("minimal-original-{scope}.numerical"), &borsh::to_vec(&result)?)?;
    Ok(result)
}
pub(super) fn sign(
    w: &ProducerWorkV1,
    n: &Numerical,
    prompt: &[u32],
    keys: &[ml_dsa_87::MLDSA87KeyPair; 3],
    supplier: SupplierTerms,
    funding: SupplierFunding,
    supplier_actor: Hash64,
) -> io::Result<PreparedOriginalV2> {
    use kaspa_consensus_core::palw_gc2::{
        original::{JobTokenOpening, OriginalAnnex},
        runtime::ORIGINAL_BINDING_DOMAIN,
    };
    use kaspa_consensus_core::palw_model_market_v1::moe2::{award_reference::Moe2AwardReference, settlement::Moe2ExecSlot};
    use kaspa_consensus_core::palw_tb1::{
        exec_registration::{PRODUCER_CONSENT_DOMAIN, producer_consent_message, producer_consent_payload},
        fast_court_consent::{DOMAIN, DutyRoleV1, DutyTermsV1},
        material_supplier::FUNDED_DOMAIN,
        qf1_original_carrier::signing_id,
    };
    let r = ExecRegistration::inspect_context(&w.context).map_err(|_| invalid("invalid producer registration"))?;
    let context = w.proposal.context().map_err(|e| invalid(format!("{e:?}")))?;
    let encoded = borsh::to_vec(&n.body)?;
    let body = encoded.as_slice().try_into().map_err(invalid)?;
    let chain = w.offer.offer.network.as_bytes();
    let attempt = w.input.container_label();
    if n.attempt != w.input.canonical_attempt()
        || n.work_key != w.input.work_key()
        || n.claim != signing_id(&chain, &r.key, context.exec_slot, &attempt, body)
    {
        return Err(invalid("producer numerical journal changes its original fixed input or attempt"));
    }
    let slot = Moe2ExecSlot {
        registration: r.key,
        slot: context.exec_slot,
        close: context.execution_anchor,
        close_daa: w.close_daa,
        quote: r.quote.ok_or_else(|| invalid("original quote missing"))?,
    };
    let reference = Moe2AwardReference::for_slot(n.claim, attempt, &slot);
    let cycle = r.fast_final.ok_or_else(|| invalid("minimal Original lost original FastFinal terms"))?;
    let sign = |key: usize, message: &[u8], domain: &[u8]| {
        ml_dsa_87::sign(&keys[key].signing_key, message, domain, [0; 32]).map_err(|_| invalid("Original purpose signature failed"))
    };
    let signature = sign(0, n.claim.as_byte_slice(), LOCAL_ORIGINAL_DOMAIN)?;
    let mut original = n.body.publication_payload(&signature);
    let binding = w
        .runtime
        .proposed_original_binding(&w.input, n.claim, n.body.counts, n.body.roots, n.body.ticket)
        .map_err(|e| invalid(format!("Original full-width binding: {e:?}")))?;
    let msg = binding.message().map_err(|e| invalid(format!("{e:?}")))?;
    let signature = sign(0, msg.as_byte_slice(), ORIGINAL_BINDING_DOMAIN)?;
    OriginalAnnex {
        binding,
        signature: signature.as_slice().try_into().map_err(invalid)?,
        job_tokens: Some(JobTokenOpening::from_tokens(prompt).map_err(invalid)?),
    }
    .append_to(&mut original);
    let consent = sign(1, &producer_consent_message(&chain, &r.key, slot.slot), PRODUCER_CONSENT_DOMAIN)?;
    let producer = producer_consent_payload(&w.producer, &consent);
    let duty = DutyTermsV1::new(
        cycle,
        Hash64::from_bytes(r.key),
        n.claim,
        DutyRoleV1::Miner,
        w.producer_operator,
        w.producer,
        w.producer_lot,
        w.producer_principal,
        &producer,
    )
    .map_err(invalid)?;
    let signature = sign(1, &duty.message(), DOMAIN)?;
    let producer = duty.wrap(&producer, &[&signature]).map_err(invalid)?;
    let msg = funding.message(supplier, &chain, &reference, &r.key, body, w.offer.offer.job.court);
    let signature = sign(2, &msg, FUNDED_DOMAIN)?;
    let supplied = funding.payload(supplier, &signature);
    let duty = DutyTermsV1::new(
        cycle,
        Hash64::from_bytes(r.key),
        n.claim,
        DutyRoleV1::Supplier,
        supplier_actor,
        supplier.bond,
        supplier.lot,
        supplier.principal,
        &supplied,
    )
    .map_err(invalid)?;
    let signature = sign(2, &duty.message(), DOMAIN)?;
    let supplied = duty.wrap(&supplied, &[&signature]).map_err(invalid)?;
    Ok(PreparedOriginalV2 {
        offer: w.offer.id(),
        lease: w.offer.offer.lease,
        claim: n.claim,
        registration: Hash64::from_bytes(r.key),
        deadline_exclusive: r.deadline_exclusive_daa,
        payloads: vec![original, reference.encode_with_registration(&w.context).map_err(|e| invalid(e.reason()))?, producer, supplied],
        original_fee_input: w.offer.offer.original_fee.input,
        original_fee_maximum: w.offer.offer.original_fee.maximum_fee,
        original_fee_payer: w.offer.offer.original_fee.payer_key,
        response_inputs: funding.inputs,
    })
}
