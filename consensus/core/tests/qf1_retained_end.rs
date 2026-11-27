use kaspa_consensus_core::{
    Hash64,
    palw_qf1::terminal::{Qf1TerminalContext, TerminalOutcome},
};

/// Roots and opening from the 1024-position retained QF1 conformance run.
#[test]
fn retained_end_matches_the_reported_original() {
    let roots: [Hash64; 4] = [
        "b80bfd37a02f7659fed597e5c1f4ae44d60717d2988f82104f6a6f544d661b3c6aef393503b37bd20de61983b84345242781f07e7ae45ea30d0c1740b158d834",
        "577269cd7cfdbae6b0bdf89ba54e744fed2083e7031f10b1dd2293cc3c4ef4d105a05d8bc1ae3b89b3aa838027e7718516808cfc6312ff846d5f9ef8c7b962b9",
        "4fde653b9571cf945f03ab17f32c248924931eb030ae3368f51abff2658a30a8d1254d913cf7be1596fc700b7b32b4d866dd85d346bcfc1358a3049b6c64bb1d",
        "67bbe4aa13bf99d2a118b8424103399d40f1e91936eaba93f14d11f23da995d179d439c3576763e9115031caafa675455176b7d5cb716f1f8bc443f9650df332",
    ].map(|root| root.parse().unwrap());
    let context = Qf1TerminalContext { attempt: [0; 32], counts: [1, 1024, 1, 20_334_597], roots: &roots, decode_limit: 1024 };
    let wire = include_bytes!("fixtures/qf1-1024-end-opening.bin");
    assert_eq!(context.judge_end(wire).unwrap(), TerminalOutcome::ChallengeNotEstablished);
    let mut other = *wire;
    other[0] ^= 1;
    assert_eq!(context.judge_end(&other).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
}
