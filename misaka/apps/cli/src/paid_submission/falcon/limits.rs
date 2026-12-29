//! The journal slot remains (owner, nonce). Only new, reviewed formats
//! add a declaration to the terms digest. A retained legacy intent never
//! acquires permission for an internal call by reopening it.
use super::{CliError, error};
use misaka_pq_auth::evm::{SpendWitness, metered::Budget, spend_shape};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Limits {
    dynamic: [u64; 3],
    f003: [u64; 3],
}

pub(super) fn explicit<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Limits>, D::Error> {
    let l = Limits::deserialize(d)?;
    l.budget().map_err(|_| serde::de::Error::custom("invalid internal or F003 allocation"))?;
    Ok(Some(l))
}

impl Limits {
    pub(super) fn budget(self) -> Result<Budget, CliError> {
        Budget::new(self.dynamic, self.f003).ok_or_else(|| error("invalid internal or F003 allocation"))
    }

    fn from_budget(b: Budget) -> Self {
        let field = |i: usize| u64::from_le_bytes(b.as_bytes()[8 * i..8 * i + 8].try_into().expect("validated field"));
        Self { dynamic: [field(0), field(1), field(2)], f003: [field(3), field(4), field(5)] }
    }

    // Always follow with the original signature and authority check.
    pub(super) fn retained(raw: &[u8]) -> Result<Option<Self>, CliError> {
        use kaspa_consensus_core::pq_accounts::auth_limits::evm_static;
        evm_static(raw).map_err(error)?;
        match spend_shape(raw) {
            Some((SpendWitness::Falcon, _)) => Ok(None),
            Some((SpendWitness::MeteredFalcon { budget, .. }, _)) => Ok(Some(Self::from_budget(budget))),
            _ => Err(error("saved call is not a reviewed Falcon format")),
        }
    }
}

#[derive(Serialize)]
#[serde(untagged)]
pub(super) enum Terms<T> {
    Legacy(T),
    Metered {
        call: T,
        #[serde(rename = "authLimitsV1")]
        limits: Limits,
    },
}

pub(super) fn bind<T>(call: T, limits: Option<Limits>) -> Terms<T> {
    match limits {
        None => Terms::Legacy(call),
        Some(limits) => Terms::Metered { call, limits },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paid_submission::signing_journal::digest;

    #[test]
    fn omitted_limits_preserve_legacy_review_but_explicit_zero_is_a_separate_intent() {
        let original = ("nonce", 23u64);
        let zero = Limits { dynamic: [0; 3], f003: [0; 3] };
        let approved = Limits { dynamic: [2, 14438, 8], f003: [1, 7219, 4] };
        assert_eq!(Limits::from_budget(approved.budget().unwrap()), approved);
        assert_eq!(digest(&bind(original, None)).unwrap(), digest(&original).unwrap());
        assert_ne!(digest(&bind(original, Some(zero))).unwrap(), digest(&original).unwrap());
        let changed = Limits { f003: [0; 3], ..approved };
        assert_ne!(digest(&bind(original, Some(approved))).unwrap(), digest(&bind(original, Some(changed))).unwrap());
    }

    #[test]
    fn manifest_limits_require_two_exact_triples_without_duplicate_or_null() {
        let prefix = r#"{"nonce":1,"expires":2,"value":"00","gasLimit":30000,"maxFee":1,"priorityFee":0"#;
        let parse = |tail: &str| serde_json::from_str::<super::super::Call>(&format!("{prefix}{tail}}}"));
        assert!(parse("").unwrap().auth_limits_v1.is_none());
        let valid = r#","authLimitsV1":{"dynamic":[1,7219,4],"f003":[1,7219,4]}"#;
        assert!(parse(valid).unwrap().auth_limits_v1.is_some());
        assert!(parse(&format!("{valid}{valid}")).is_err());
        for bad in [
            "null",
            r#"{"dynamic":[1,7219,4]}"#,
            r#"{"dynamic":[1,7219,4],"f003":[1,7219,5]}"#,
            r#"{"dynamic":[1,7219,4],"f003":[0,0]}"#,
            r#"{"dynamic":[1,7219,4],"f003":[0,0,0],"extra":1}"#,
        ] {
            assert!(parse(&format!(r#","authLimitsV1":{bad}"#)).is_err());
        }
    }
}
