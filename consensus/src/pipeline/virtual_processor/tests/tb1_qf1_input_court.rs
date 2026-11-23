use super::readout_court::CourtFixture;
use kaspa_consensus_core::{
    Hash64,
    palw_qf1::{TreeBuilder, TreeKind, TreeRoot, readout_chunks::record_count, ticket},
    palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation,
};
use misaka_palw_remote::tb1_exposure::exec_input::{DerivedExecInput, LocalOriginalBody};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum InputFault {
    Root,
    Init,
}

pub(super) fn disclosures(fault: InputFault, input: &DerivedExecInput<'_>, descriptor: Hash64, registration: &[u8]) -> CourtFixture {
    // The producer-side tokens come from the real registered tokenizer and accepted seed.
    let mut tokens = input.tokens().to_vec();
    let mut x = TreeBuilder::new(*input.attempt(), TreeKind::Input, tokens.len() as u64, tokens.len() as u64, None).unwrap();
    if fault == InputFault::Root {
        tokens[14] ^= 1; // first hex digit, same frame length
    }
    for token in tokens {
        x.push(&token.to_le_bytes()).unwrap();
    }
    let (x, _) = x.finish().unwrap();

    let count = u64::from(record_count(1).unwrap()) + 4;
    let mut trace = TreeBuilder::new(*input.attempt(), TreeKind::Trace, count, count, Some(0)).unwrap();
    let mut init = vec![0];
    init.extend_from_slice(&230u32.to_le_bytes());
    init.extend_from_slice(kaspa_hashes::blake2b_512_keyed(b"", registration).as_byte_slice());
    init.extend_from_slice(descriptor.as_byte_slice());
    init.extend_from_slice(input.attempt());
    init.extend_from_slice(&x.digest);
    init.extend_from_slice(&(x.count() as u32).to_le_bytes());
    init.extend_from_slice(&(input.terms().decode_tokens as u16).to_le_bytes());
    if fault == InputFault::Init {
        init[5] ^= 1;
    }
    trace.push(&init).unwrap();
    for _ in 1..count {
        trace.push(&[1]).unwrap();
    }
    let (trace, path) = trace.finish().unwrap();
    let eos = 151645u32.to_le_bytes();
    let readout = [0; 64];
    let roots = [
        x,
        TreeRoot::build(*input.attempt(), TreeKind::Answer, std::iter::once(eos.as_slice()), 1).unwrap(),
        TreeRoot::build(*input.attempt(), TreeKind::Readout, std::iter::once(readout.as_slice()), 1).unwrap(),
        trace,
    ];
    let body = LocalOriginalBody {
        counts: roots.map(|root| root.count()),
        roots: roots.map(|root| Hash64::from_bytes(root.digest)),
        ticket: ticket(roots.each_ref()).unwrap(),
    };

    assert!(!input.terms().job_tokens.is_empty());
    let mut root_wire = vec![0];
    for token in input.terms().job_tokens {
        root_wire.extend_from_slice(&token.to_le_bytes());
    }
    let mut wrong_job = root_wire.clone();
    wrong_job[1] ^= 1;
    let mut rejected = vec![(wrong_job, "QF1 job tokens differ from the signed EXEC commitment")];
    let cases = match fault {
        InputFault::Root => vec![(root_wire, true)],
        InputFault::Init => {
            let mut init_wire = root_wire.clone();
            init_wire[0] = 1;
            init_wire.extend_from_slice(&init);
            init_wire.extend_from_slice(path.as_flattened());
            let mut wrong_path = init_wire.clone();
            *wrong_path.last_mut().unwrap() ^= 1;
            rejected.push((wrong_path, "unauthenticated QF1 Readout record"));
            vec![(root_wire, false), (init_wire, true)]
        }
    };
    CourtFixture { relation: Qf1TerminalRelation::ExecInput, body, cases, rejected }
}
