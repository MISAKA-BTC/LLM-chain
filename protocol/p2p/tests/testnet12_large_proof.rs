//! Regression for the 502,155,152-byte T12 join failure on 2026-12-13.
//! Only the transport is under test. Repeated slots keep the fixture small.
use kaspa_consensus_core::{config::genesis::GENESIS, header::Header, pow_layer0::POW_ALGO_ID_PALW_COMMITTED_V2};
use kaspa_p2p_lib::{
    common::ProtocolError,
    convert::{
        header::HeaderFormat,
        pruning::{ProofReceiver, ProofSender, legacy_proof_response},
    },
    pb::{KaspadMessage, kaspad_message::Payload},
};
use prost::Message;
use std::sync::Arc;

#[test]
fn large_t12_proof_restarts_at_zero_and_round_trips_above_the_old_frame_cap() {
    const INCIDENT_BYTES: usize = 502_155_152;
    let format = HeaderFormat::Compressed;
    let mut header = Header::from(&GENESIS);
    header.pow_algo_id = POW_ALGO_ID_PALW_COMMITTED_V2;
    // Vary adjacent slots across every page and the empty level while
    // bounding the resident header pool independently of the wire volume.
    let pool: Vec<_> = (0..997)
        .map(|nonce| {
            let mut h = header.clone();
            h.nonce = nonce;
            Arc::new(h.with_palw_commitment(vec![0x5a; 7900]))
        })
        .collect();
    assert_ne!(pool[0].hash, pool[1].hash);
    let level = |start: usize| (start..start + 32_000).map(|i| pool[i % pool.len()].clone()).collect();
    let proof = Arc::new(vec![level(0), vec![], level(32_000)]);
    assert!(matches!(legacy_proof_response(format, &proof, u32::MAX),
        Err(ProtocolError::LocalNativeResourceUnavailable(message)) if message.contains("legacy P2P frame limit")));

    // Drop both endpoints after a partial transfer. The next stream must
    // reconstruct the full proof and cannot resume at the abandoned offset.
    {
        let mut rx = ProofReceiver::new(format);
        let mut tx = ProofSender::new(format, proof.clone(), rx.request().stream_id).unwrap();
        let (page, done) = tx.pull(rx.request()).unwrap();
        assert!(!done);
        assert!(rx.feed(page).unwrap().is_none());
        assert!(rx.request().offset > 0);
    }
    assert_eq!(Arc::strong_count(&proof), 1);
    let mut rx = ProofReceiver::new(format);
    assert_eq!(rx.request().offset, 0);
    let mut tx = ProofSender::new(format, proof.clone(), rx.request().stream_id).unwrap();
    let (mut total, mut largest, mut pages) = (0, 0, 0);
    let received = loop {
        let (page, done) = tx.pull(rx.request()).unwrap();
        assert!(page.encoded_len() <= 8 << 20);
        let frame = KaspadMessage { response_id: u32::MAX, payload: Some(Payload::PruningPointProof(page)), ..Default::default() };
        let bytes = frame.encode_to_vec();
        assert!(bytes.len() <= 320 << 20);
        total += bytes.len();
        largest = largest.max(bytes.len());
        pages += 1;
        let decoded = KaspadMessage::decode(bytes.as_slice()).unwrap();
        assert_eq!(decoded.response_id, u32::MAX);
        let Some(Payload::PruningPointProof(page)) = decoded.payload else { panic!("missing proof page") };
        let result = rx.feed(page).unwrap();
        assert_eq!(result.is_some(), done);
        if let Some(result) = result {
            break result;
        }
    };
    assert!(total >= INCIDENT_BYTES && total <= 2 << 30);
    assert!((2..=1024).contains(&pages));
    assert_eq!(received, *proof);
    assert!(Arc::ptr_eq(&received[0][0], &received[2][33 * pool.len() - 32_000]));
    eprintln!("T12 proof pages={pages} encoded_bytes={total} largest_frame={largest}");
}
