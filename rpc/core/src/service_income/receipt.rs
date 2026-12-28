//! Check the original payment and optional Job carrier bodies against an
//! already checked service-income observation. These reads never authorize a spend.
use super::{Query, hash, index, number};
use crate::api::rpc::RpcApi;
use kaspa_consensus_core::{
    Hash64,
    block::Block,
    config::gc2_input::sha256_reader,
    mldsa87_primitives::{MLDSA87_SIGNATURE_LEN, mldsa87_key_id, p2pkh_mldsa87_spk},
    palw_fast_final600::{
        FastFinalProfileV1,
        offer::{JobOfferV1, MAX_BODY_BYTES, MAX_PAYLOAD_BYTES, REVIEW_TAG},
    },
    palw_gc2::{minimal_activation_v1 as isolated, public_minimal_activation_v1 as public},
    palw_native_resource_v1::NativeWireScanV1,
    palw_tb1::verify_accepted_body,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint},
};
use serde_json::{Value, json};
use std::io;

fn bad(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    pub point: TransactionOutpoint,
    pub amount: u64,
    pub daa: u64,
    pub coinbase: bool,
    pub live: bool,
}

async fn body(client: &(impl RpcApi + ?Sized), hash: Hash64, daa: u64) -> io::Result<Block> {
    let raw = client.get_block(hash, true).await.map_err(|e| io::Error::other(e.to_string()))?;
    checked_body(raw, hash, daa)
}

fn checked_body(raw: crate::RpcBlock, hash: Hash64, daa: u64) -> io::Result<Block> {
    // RpcHeader conversion re-finalizes the header. Bind the transported
    // identifier as well as the hash derived from its fields and body.
    if raw.header.hash != hash {
        return Err(bad("wrong service payment block identifier"));
    }
    let block = Block::try_from(raw).map_err(|e| io::Error::other(e.to_string()))?;
    verify_accepted_body(&block, hash).map_err(|_| bad("invalid service payment block body"))?;
    if block.header.daa_score != daa {
        return Err(bad("wrong service payment block DAA"));
    }
    Ok(block)
}

fn payment_output(tx: &Transaction, recipient: Hash64, source: Output) -> io::Result<()> {
    let script = p2pkh_mldsa87_spk(&recipient.as_bytes());
    let mut matches = tx.outputs.iter().enumerate().filter(|(_, o)| o.value == source.amount && o.script_public_key == script);
    if !tx.id_is_current()
        || !tx.is_coinbase()
        || !tx.inputs.is_empty()
        || tx.id() != source.point.transaction_id
        || matches.next().map(|(i, _)| i) != Some(source.point.index as usize)
        || matches.next().is_some()
    {
        return Err(bad("payment is not a unique native service coinbase output"));
    }
    Ok(())
}

// The native preflight intentionally does not model BTree allocations on
// 32-bit targets. These three read-only wire types have only inline fields,
// arrays, discriminants and options. Use their existing version-aware schema
// walkers, never an estimate based on an encoded size or a generic decode.
#[cfg(any(target_pointer_width = "32", test))]
fn portable_shape<T: NativeWireScanV1>(bytes: &[u8]) -> io::Result<()> {
    use kaspa_consensus_core::palw_native_resource_v1::{NativeWireReaderV1, NativeWireShapeV1};

    // Force a fresh audit before any of these schemas gains a Vec, map,
    // string or other owning allocation, including an empty optional one.
    const { assert!(!std::mem::needs_drop::<T>()) };
    let mut reader = NativeWireReaderV1::new(bytes, bytes.len() as u64);
    let shape = T::scan_native_wire_v1(&mut reader)?;
    if reader.remaining() != 0 || shape != NativeWireShapeV1::default() {
        return Err(bad("receipt wire schema has trailing bytes or dynamic storage"));
    }
    Ok(())
}

fn preflight<T: NativeWireScanV1>(bytes: &[u8], maximum: usize) -> io::Result<()> {
    if bytes.is_empty() || bytes.len() > maximum {
        return Err(bad("receipt wire extent exceeds its schema limit"));
    }
    #[cfg(target_pointer_width = "32")]
    {
        portable_shape::<T>(bytes)
    }
    #[cfg(not(target_pointer_width = "32"))]
    {
        kaspa_consensus_core::palw_native_resource_v1::preflight_native_value_v1::<T>(bytes, bytes.len() as u64).map(|_| ())
    }
}

/// Check the exact isolated activation Borsh body before decoding it.
/// The caller still verifies the trusted network and activation contract.
pub fn preflight_isolated_activation(bytes: &[u8]) -> io::Result<()> {
    preflight::<isolated::IsolatedMinimalActivationV1>(bytes, isolated::MAX_BYTES)
}

/// Check the Borsh body only. The public envelope, including the eight-byte
/// network magic, is still checked by PublicMinimalActivationV1::from_bytes.
pub fn preflight_public_activation(bytes: &[u8]) -> io::Result<()> {
    preflight::<public::PublicMinimalActivationV1>(bytes, public::MAX_BYTES - 8)
}

fn offer_message(payload: &[u8]) -> io::Result<(JobOfferV1, &[u8])> {
    let invalid = || bad("invalid accepted Job carrier framing");
    let n = payload.len().checked_sub(3 * MLDSA87_SIGNATURE_LEN).ok_or_else(invalid)?;
    let message = &payload[..n];
    if payload.len() > MAX_PAYLOAD_BYTES {
        return Err(invalid());
    }
    let (count, bytes) = message.strip_prefix(REVIEW_TAG).and_then(|v| v.split_first_chunk::<4>()).ok_or_else(invalid)?;
    if u32::from_le_bytes(*count) as usize != bytes.len() {
        return Err(invalid());
    }
    preflight::<JobOfferV1>(bytes, MAX_BODY_BYTES).map_err(|_| invalid())?;
    let offer: JobOfferV1 = borsh::from_slice(bytes)?;
    if offer.message()? != message {
        return Err(invalid());
    }
    Ok((offer, message))
}

// Signature validation and acceptance remain the native engine's job. Match
// the signed message bytes and actual carrier to its selected receipt.
fn spend(profile: &FastFinalProfileV1, q: Query, row: &Value, source: Output, block: &Block) -> io::Result<(Output, Value)> {
    let d = &row["directSpend"];
    let a = &d["acceptedOffer"];
    let tx = block.transactions.get(index(&d["carrierIndex"])? as usize).ok_or_else(|| bad("missing Job transaction"))?;
    let (offer, message) = offer_message(&tx.payload)?;
    offer.validate(profile)?;
    let review = offer.review.as_ref().ok_or_else(|| bad("missing signed successor review"))?;
    let amount = number(&d["changeSompi"])?;
    let [input] = tx.inputs.as_slice() else { return Err(bad("Job must directly spend just the payment output")) };
    let [output] = tx.outputs.as_slice() else { return Err(bad("Job must return a single change output")) };
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || !tx.id_is_current()
        || tx.id() != hash(&d["transactionId"])?
        || input.previous_outpoint != source.point
        || output.value != amount
        || output.script_public_key != p2pkh_mldsa87_spk(&q.recipient.as_bytes())
        || block.header.blue_score != number(&a["accepted"]["blue"])?
        || block.transactions.iter().filter(|t| t.payload.len() == tx.payload.len() && t.payload.starts_with(message)).count() != 1
        || d["payloadBytes"] != tx.payload.len()
        || d["payloadSha256"] != sha256_reader(tx.payload.as_slice())?
        || d["signedTransactionSha256"] != sha256_reader(borsh::to_vec(tx)?.as_slice())?
        || a["signingMessageBytes"] != message.len().to_string()
        || a["signingMessageSha256"] != sha256_reader(message)?
        || Some(offer.id()) != q.successor
        || offer.job.job != hash(&d["job"])?
        || offer.job.class_id != hash(&row["class"])?
        || offer.job.gc2.protocol_profile != hash(&row["protocolProfile"])?
        || offer.job.accepted_model != hash(&a["model"])?
        || a["profile"] != json!(offer.profile)
        || a["lease"] != json!(offer.lease)
        || a["sourceAnchor"] != json!(offer.source_anchor)
        || a["sequence"] != offer.cycle_sequence.to_string()
        || a["rewardReservation"] != json!(offer.reward_reservation())
        || a["ownerKeyId"] != json!(mldsa87_key_id(&offer.job.owner))
        || a["feePayer"] != json!(kaspa_hashes::blake2b_512_address_payload(&offer.original_fee.payer_key))
        || review.fee_input == source.point || review.miner_bond.0 == source.point
        || offer.original_fee.input == source.point
        || offer.job.quote.funding_bond.0 == source.point
    {
        return Err(bad("accepted Job does not match the direct payment carrier"));
    }
    Ok((Output {
        point: TransactionOutpoint::new(tx.id(), 0),
        amount,
        daa: number(&d["acceptingDaa"])?,
        coinbase: false,
        live: d["changeLive"].as_bool().ok_or_else(|| bad("missing Job change disposition"))?,
    }, super::progress::successor_terms(&offer)?))
}

fn payment_source(q: Query, document: &Value) -> io::Result<Output> {
    let row = &document["state"];
    if hash(&document["selectedBlock"])? != q.tip
        || hash(&row["claim"])? != q.claim
        || hash(&row["recipient"])? != q.recipient
        || row["sourceLive"] != q.successor.is_none()
    {
        return Err(bad("service receipt does not match the requested payment"));
    }
    match q.successor {
        None if row.get("directSpend").is_some_and(Value::is_null) => {}
        Some(id) if hash(&row["directSpend"]["offer"])? == id => {}
        _ => return Err(bad("service receipt has a different direct spend")),
    }
    Ok(Output {
        point: TransactionOutpoint::new(hash(&row["transactionId"])?, index(&row["index"])?),
        amount: number(&row["outputSompi"])?,
        daa: number(&row["paymentUtxoDaa"])?,
        coinbase: true,
        live: q.successor.is_none(),
    })
}

/// Pass the document returned by the trusted contract and accounting check.
/// Resolve the Job profile at the carrier's own DAA, independently of the
/// payment, accepting block and selected tip. Recheck the tip after all reads.
pub(super) async fn verify_receipt(
    client: &(impl RpcApi + ?Sized),
    q: Query,
    document: &Value,
    profile_at: impl FnOnce(u64) -> Option<FastFinalProfileV1>,
) -> io::Result<(Output, Option<Output>, Value)> {
    let source = payment_source(q, document)?;
    let row = &document["state"];
    let payment = body(client, hash(&row["paymentBlock"])?, number(&row["paymentDaa"])?).await?;
    payment_output(payment.transactions.first().ok_or_else(|| bad("missing payment coinbase"))?, q.recipient, source)?;
    drop(payment);
    let (change, terms) = if q.successor.is_some() {
        let d = &row["directSpend"];
        let block = body(client, hash(&d["carrierBlock"])?, number(&d["acceptedOffer"]["accepted"]["daa"])?).await?;
        let daa = block.header.daa_score;
        let profile = profile_at(daa).filter(|p| p.active_at(daa)).ok_or_else(|| bad("inactive Job profile"))?;
        let (output, terms) = spend(&profile, q, row, source, &block)?;
        (Some(output), terms)
    } else {
        (None, Value::Null)
    };
    if client.get_sink().await.map_err(|e| io::Error::other(e.to_string()))?.sink != q.tip {
        return Err(bad("selected tip changed during service income query"));
    }
    Ok((source, change, terms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{subnets::SUBNETWORK_ID_COINBASE, tx::TransactionOutput};

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    // Shape fixtures only. Valid serialization does not authorize an
    // activation, qualify a Job, or verify any signature.
    fn inline_fixture<T: borsh::BorshDeserialize>(version: u16) -> T {
        let mut bytes = vec![0; MAX_BODY_BYTES];
        bytes[..2].copy_from_slice(&version.to_le_bytes());
        T::deserialize_reader(&mut bytes.as_slice()).unwrap()
    }

    fn encoded_shape<T: borsh::BorshDeserialize + borsh::BorshSerialize>(version: u16) -> Vec<u8> {
        borsh::to_vec(&inline_fixture::<T>(version)).unwrap()
    }

    fn assert_inline_shape<T: NativeWireScanV1>(bytes: &[u8], check: impl Fn(&[u8]) -> io::Result<()>) {
        portable_shape::<T>(bytes).unwrap();
        check(bytes).unwrap();
        let mut extended = bytes.to_vec();
        extended.push(0);
        for bad in [&[][..], &bytes[..bytes.len() - 1], extended.as_slice()] {
            assert!(portable_shape::<T>(bad).is_err());
            assert!(check(bad).is_err());
        }
    }

    #[test]
    fn portable_offer_shape_walks_review_and_rejects_unknown_version_or_option() {
        for version in [1, 2] {
            let mut bytes = encoded_shape::<JobOfferV1>(version);
            assert_inline_shape::<JobOfferV1>(&bytes, |b| preflight::<JobOfferV1>(b, MAX_BODY_BYTES));
            // StaticJobV1 begins with the optional economics commitment.
            bytes[2 + 4 * 64 + 8] = 2;
            assert!(portable_shape::<JobOfferV1>(&bytes).is_err());
        }
        let mut legacy = encoded_shape::<JobOfferV1>(1);
        legacy[..2].copy_from_slice(&2u16.to_le_bytes());
        assert!(portable_shape::<JobOfferV1>(&legacy).is_err());
        legacy[..2].copy_from_slice(&3u16.to_le_bytes());
        assert!(portable_shape::<JobOfferV1>(&legacy).is_err());
        assert!(preflight::<JobOfferV1>(&vec![0; MAX_BODY_BYTES + 1], MAX_BODY_BYTES).is_err());
    }

    #[test]
    fn portable_review_offer_and_profile_walk_present_optional_fields() {
        let mut offer: JobOfferV1 = inline_fixture(2);
        offer.job.economics = Some(inline_fixture(1));
        offer.job.post_final.deferred_award = Some(inline_fixture(1));
        let bytes = borsh::to_vec(&offer).unwrap();
        assert_inline_shape::<JobOfferV1>(&bytes, |b| preflight::<JobOfferV1>(b, MAX_BODY_BYTES));
        let payload = offer.payload([&[0; MLDSA87_SIGNATURE_LEN]; 3]).unwrap();
        let (decoded, message) = offer_message(&payload).unwrap();
        assert_eq!(decoded, offer);
        assert_eq!(message, offer.message().unwrap().as_slice());

        let mut activation: public::PublicMinimalActivationV1 = inline_fixture(2);
        let profile = &mut activation.common.profile;
        profile.economics = Some(inline_fixture(1));
        profile.meter = Some(inline_fixture(1));
        profile.retarget = Some(inline_fixture(1));
        profile.review = Some(inline_fixture(1));
        let bytes = borsh::to_vec(&activation).unwrap();
        assert_inline_shape::<public::PublicMinimalActivationV1>(&bytes, preflight_public_activation);
        let bytes = borsh::to_vec(&activation.common).unwrap();
        assert_inline_shape::<isolated::IsolatedMinimalActivationV1>(&bytes, preflight_isolated_activation);
    }

    #[test]
    fn portable_activation_shapes_are_distinct_exact_borsh_bodies() {
        let isolated = encoded_shape::<isolated::IsolatedMinimalActivationV1>(1);
        let public = encoded_shape::<public::PublicMinimalActivationV1>(1);
        assert_inline_shape::<isolated::IsolatedMinimalActivationV1>(&isolated, preflight_isolated_activation);
        assert_inline_shape::<public::PublicMinimalActivationV1>(&public, preflight_public_activation);
        assert!(preflight_public_activation(&isolated).is_err());
        assert!(preflight_isolated_activation(&public).is_err());
        assert!(preflight_public_activation(&[b"MSKT12M1".as_slice(), public.as_slice()].concat()).is_err());
    }

    #[test]
    fn receipt_requires_the_exact_rpc_body_hash_and_carrier_daa() {
        let block = Block::from(&kaspa_consensus_core::config::genesis::DEVNET_GENESIS);
        let raw = || crate::RpcBlock::from(&block);
        let daa = block.header.daa_score;
        checked_body(raw(), block.hash(), daa).unwrap();
        assert!(checked_body(raw(), block.hash(), daa.wrapping_add(1)).is_err());
        assert!(checked_body(raw(), h(9), daa).is_err());
        let mut wrong_header = raw();
        wrong_header.header.hash = h(9);
        assert!(checked_body(wrong_header, block.hash(), daa).is_err());
        let mut missing = raw();
        missing.transactions.clear();
        assert!(checked_body(missing, block.hash(), daa).is_err());
    }

    #[test]
    fn payment_output_checks_the_full_unique_coinbase_amount_and_recipient() {
        let recipient = h(2);
        let mut source = Output { point: TransactionOutpoint::new(h(3), 0), amount: 90, daa: 120, coinbase: true, live: true };
        let output = TransactionOutput::new(source.amount, p2pkh_mldsa87_spk(&recipient.as_bytes()));
        let mint = |outputs| Transaction::new(0, vec![], outputs, 0, SUBNETWORK_ID_COINBASE, 0, vec![]);
        let tx = mint(vec![output.clone()]);
        source.point.transaction_id = tx.id();
        payment_output(&tx, recipient, source).unwrap();
        assert!(payment_output(&tx, recipient, Output { amount: 40, ..source }).is_err());
        assert!(payment_output(&tx, h(8), source).is_err());
        let duplicate = mint(vec![output.clone(), output]);
        source.point.transaction_id = duplicate.id();
        assert!(payment_output(&duplicate, recipient, source).is_err());
    }

    #[test]
    fn receipt_rejects_mixed_subjects_and_branch_dispositions_before_fetching_bodies() {
        let q = Query { tip: h(1), claim: h(2), recipient: h(3), successor: None };
        let mut doc = json!({"selectedBlock":q.tip, "state":{
            "claim":q.claim, "recipient":q.recipient, "sourceLive":true, "directSpend":null,
            "transactionId":h(4), "index":1, "outputSompi":"90", "paymentUtxoDaa":"120"
        }});
        let source = payment_source(q, &doc).unwrap();
        assert!(source.live && source.coinbase);
        for changed in [
            Query { tip: h(8), ..q },
            Query { claim: h(8), ..q },
            Query { recipient: h(8), ..q },
            Query { successor: Some(h(8)), ..q },
        ] {
            assert!(payment_source(changed, &doc).is_err());
        }
        doc["state"]["directSpend"] = json!({"offer": h(8)});
        assert!(payment_source(q, &doc).is_err());
        doc["state"]["sourceLive"] = json!(false);
        assert!(payment_source(Query { successor: Some(h(9)), ..q }, &doc).is_err());
        let spent = payment_source(Query { successor: Some(h(8)), ..q }, &doc).unwrap();
        assert_eq!(spent, Output { live: false, ..source });
    }

    #[test]
    fn malformed_or_legacy_offer_framing_never_identifies_a_new_job() {
        assert!(offer_message(&[]).is_err());
        let mut payload = vec![0; REVIEW_TAG.len() + 4 + 3 * MLDSA87_SIGNATURE_LEN];
        payload[..8].copy_from_slice(b"FFJOB001");
        assert!(offer_message(&payload).is_err());
        payload[..8].copy_from_slice(REVIEW_TAG);
        payload[8] = 1;
        assert!(offer_message(&payload).is_err());
        assert!(offer_message(&vec![0; MAX_PAYLOAD_BYTES + 1]).is_err());
    }
}
