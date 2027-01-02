//! Bounded read-only op-227 views for signed common Panel enrollment and
//! actual earned service-payment instructions. No RPC response is a debit.
use kaspa_consensus_core::{
    Hash64,
    palw_minimal_review_v1::{
        fees::MinimalReviewFeeQuoteV1,
        operator::{MAX_PAYLOAD_BYTES, MinimalOperatorRegistrationV1},
    },
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1},
};
use std::io;
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "invalid bounded minimal service query")
}
fn id(s: &str) -> io::Result<Hash64> {
    if s.len() != 128 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    let h: Hash64 = s.parse().map_err(|_| invalid())?;
    if h == Hash64::default() {
        return Err(invalid());
    }
    Ok(h)
}
fn number(s: &str) -> io::Result<u64> {
    if s.is_empty() || s.len() > 20 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    s.parse().map_err(|_| invalid())
}
pub(crate) fn operator_query(key: &str) -> io::Result<(Hash64, MinimalOperatorRegistrationV1)> {
    if key.len() > 129 + 2 * MAX_PAYLOAD_BYTES {
        return Err(invalid());
    }
    let mut p = key.split('/');
    let tip = id(p.next().ok_or_else(invalid)?)?;
    let raw = p.next().ok_or_else(invalid)?;
    if p.next().is_some() || raw.is_empty() || raw.len() % 2 != 0 || raw.len() > 2 * MAX_PAYLOAD_BYTES {
        return Err(invalid());
    }
    let mut bytes = vec![0; raw.len() / 2];
    faster_hex::hex_decode(raw.as_bytes(), &mut bytes).map_err(|_| invalid())?;
    let mut r = NativeWireReaderV1::new(bytes.as_slice(), bytes.len() as u64);
    MinimalOperatorRegistrationV1::scan_native_wire_v1(&mut r)?;
    if r.remaining() != 0 {
        return Err(invalid());
    }
    let body: MinimalOperatorRegistrationV1 = borsh::from_slice(&bytes)?;
    body.validate()?;
    if body.source_parent != tip || borsh::to_vec(&body)? != bytes {
        return Err(invalid());
    }
    Ok((tip, body))
}
pub(crate) fn fee_query(key: &str) -> io::Result<(Hash64, Hash64, Hash64, u64)> {
    if key.len() > 3 * 128 + 3 + 20 {
        return Err(invalid());
    }
    let mut p = key.split('/');
    let tip = id(p.next().ok_or_else(invalid)?)?;
    let offer = id(p.next().ok_or_else(invalid)?)?;
    let allocation = id(p.next().ok_or_else(invalid)?)?;
    let fee = number(p.next().ok_or_else(invalid)?)?;
    if p.next().is_some() {
        return Err(invalid());
    }
    Ok((tip, offer, allocation, fee))
}
pub(crate) fn pending_query(key: &str) -> io::Result<(Hash64, Option<Hash64>, u32)> {
    if key.len() > 2 * 128 + 2 + 10 {
        return Err(invalid());
    }
    let mut p = key.split('/');
    let tip = id(p.next().ok_or_else(invalid)?)?;
    let cursor = p.next().ok_or_else(invalid)?;
    let after = if cursor == "-" { None } else { Some(id(cursor)?) };
    let limit = u32::try_from(number(p.next().ok_or_else(invalid)?)?).map_err(|_| invalid())?;
    if p.next().is_some() || limit == 0 {
        return Err(invalid());
    }
    Ok((tip, after, limit))
}
pub(crate) fn fee_view(
    tip: Hash64,
    offer: Hash64,
    allocation: Hash64,
    fee: u64,
    quote: Option<&MinimalReviewFeeQuoteV1>,
) -> io::Result<serde_json::Value> {
    let Some(q) = quote else {
        return Ok(serde_json::json!({"version":2,"selectedBlock":tip,"offer":offer,
        "allocation":allocation,"transactionFeeSompi":fee.to_string(),"payment":null,"paid":false}));
    };
    if q.parent != tip || q.instruction.offer != offer || q.instruction.allocation != allocation || q.transaction_fee_sompi != fee {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "native fee quote changes its request"));
    }
    Ok(serde_json::json!({"version":2,"selectedBlock":tip,"offer":offer,"allocation":allocation,
        "transactionFeeSompi":fee.to_string(),"paid":false,
        "payment":{"claim":q.instruction.claim,"role":format!("{:?}",q.instruction.role),
            "position":q.instruction.position,"sequence":q.instruction.sequence,
            "input":format!("{}:{}",q.input.transaction_id,q.input.index),"inputAmountSompi":q.input_amount.to_string(),
            "payerKeyHex":faster_hex::hex_string(&q.payer_key),"recipient":q.recipient,
            "serviceSompi":q.service_sompi.to_string(),"changeSompi":q.change_sompi.to_string(),
            "canonicalQuoteHex":faster_hex::hex_string(&borsh::to_vec(q)?),"massEstimateOnly":fee==0}}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fee_query_never_coerces_negative_overflow_or_ambiguous_fields() {
        let h = Hash64::from_u64_word(1);
        assert_eq!(fee_query(&format!("{h}/{h}/{h}/0")).unwrap().3, 0);
        for value in [
            format!("{h}/{h}/{h}/-1"),
            format!("{h}/{h}/{h}/18446744073709551616"),
            format!("{h}/{h}/{h}/1/extra"),
            format!("{h}/{h}/{}/1", Hash64::default()),
        ] {
            assert!(fee_query(&value).is_err());
        }
        assert_eq!(pending_query(&format!("{h}/-/1")).unwrap().1, None);
        assert!(pending_query(&format!("{h}/-/0")).is_err());
    }
}
