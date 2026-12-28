//! Recompute the static part from a verified, locally retained original.
//! The table is descriptive. Never append a declaration to an old packet,
//! infer activation, or treat the estimate as a block reservation.
use super::*;
use kaspa_consensus_core::pq_accounts::auth_limits::{Scheme, Usage, authority_static};

pub(super) fn carrier(body: &[u8], tx: Hash64) -> Result<Value, CliError> {
    let kind = if body.starts_with(BIND) {
        "falconBinding"
    } else {
        match body.strip_prefix(misaka_pq_auth::account::COMMAND_MAGIC).and_then(|b| b.first()) {
            Some(0) => "registration",
            Some(1) => "rotation",
            _ => return Err(error("unexpected authorization in account carrier")),
        }
    };
    let authority = authority_static(body).map_err(error)?;
    // CarrierReview verified the single P2PKH ML-DSA-87 funding input.
    let input = Scheme::MlDsa87.cost();
    let total = authority.add_checked(input).map_err(error)?;
    Ok(review(kind, &tx.to_string(), authority, Some(input), total))
}

pub(super) fn call(id: &str) -> Value {
    let authority = Scheme::Falcon512.cost();
    review("falconCall", id, authority, None, authority)
}

fn review(kind: &str, tx: &str, authority: Usage, input: Option<Usage>, total: Usage) -> Value {
    json!({
        "table":"AUTH_LIMITS_V1", "source":"verifiedOriginal", "operation":kind,"transaction":tx,
        "authority":authority, "carrierFunding":input, "staticTotal":total, "includesInternalCalls":false,
        "activationConfirmed":null,"admissionConfirmed":null,"resendAuthorized":false
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_pq_auth::account::{COMMAND_MAGIC, KEY_PAIR_BYTES, SIGNATURE_PAIR_BYTES};

    #[test]
    fn original_authority_estimates_count_the_verified_fee_once_and_never_claim_admission() {
        let tx = Hash64::from_u64_word(8);
        let pair = KEY_PAIR_BYTES + SIGNATURE_PAIR_BYTES;
        for (tag, n, checks, bytes, units) in [(0,1,3,44294,40),(1,2,5,81369,76)] {
            let mut body = COMMAND_MAGIC.to_vec();
            body.resize(COMMAND_MAGIC.len() + 66 + n*pair, 0);
            body[COMMAND_MAGIC.len()] = tag;
            let report = carrier(&body, tx).unwrap();
            assert_eq!(report["transaction"], json!(tx));
            assert_eq!(report["staticTotal"], json!({"checks":checks,"authBytes":bytes,"units":units}));
            assert_eq!(report["carrierFunding"], json!(Scheme::MlDsa87.cost()));
            body.pop();
            assert!(carrier(&body, tx).is_err());
        }
        let mut binding = BIND.to_vec();
        binding.resize(BIND.len() + 64 + 8 + 897 + pair + 666, 0);
        let bind = carrier(&binding,tx).unwrap();
        assert_eq!(bind["staticTotal"],json!({"checks":4,"authBytes":45857,"units":41}));
        let call = call("original");
        assert!(call["carrierFunding"].is_null());
        assert_eq!(call["staticTotal"],json!({"checks":1,"authBytes":1563,"units":1}));
        for row in [bind,call] {
            assert_eq!(row["admissionConfirmed"],Value::Null);
            assert_eq!(row["activationConfirmed"],Value::Null);
            assert_eq!(row["includesInternalCalls"],false);
            assert_eq!(row["resendAuthorized"],false);
        }
    }
}
