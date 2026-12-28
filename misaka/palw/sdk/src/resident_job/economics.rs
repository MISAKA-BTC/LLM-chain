//! Only the accepted Job can supply these terms. In particular, the live
//! target and the latest model generation cannot repair a missing snapshot.
use super::*;
use kaspa_consensus_core::palw_minimal_economics_v1::FrozenJobEconomicsV1;

pub(super) fn projection(
    terms: &FrozenJobEconomicsV1,
    class: Hash64,
    accepted: Hash64,
    descriptor: Hash64,
    profile: Hash64,
    reserved: u64,
) -> io::Result<Value> {
    if terms.model != class
        || terms.profile != profile
        || terms.descriptor != descriptor
        || terms.reserved_reward != reserved
        || reserved == 0
        || accepted == Hash64::default()
    {
        return Err(bad("retained Job terms differ from the selected reservation"));
    }
    terms.validate().map_err(bad)?;
    Ok(json!({
        "kind":"accepted-job-economics-v1","id":terms.id(),"class":class,"acceptedModel":accepted,
        "descriptor":descriptor,"profile":profile,"modelWorkProfile":terms.model_work_profile,"meter":terms.meter,
        "targetSnapshot":terms.target_snapshot,"budgetSnapshot":terms.budget_snapshot,
        "referenceCcu":terms.w_ref.to_string(),"modelMaximumCcu":terms.w_max.to_string(),
        "jobMaximumCcu":terms.w_job_max.to_string(),"baseRewardSompi":terms.r_base.to_string(),
        "reservedRewardSompi":reserved.to_string(),"awardConfirmed":null,"spendingAuthorized":false
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_job_caps_match_the_exact_model_and_reservation_even_above_u64() {
        let h = Hash64::from_u64_word;
        let mut terms = FrozenJobEconomicsV1 {
            version: 1,
            network: h(1),
            profile: h(2),
            model_work_profile: h(3),
            model: h(4),
            meter: h(5),
            descriptor: h(6),
            target_snapshot: h(7),
            budget_snapshot: h(8),
            w_ref: u128::MAX,
            w_max: u128::MAX,
            w_job_max: u128::MAX - 1,
            work_unit: u128::MAX,
            global_target: [1; 32],
            target_cap: [255; 32],
            model_target: [1; 32],
            r_base: u64::MAX,
            reserved_reward: u64::MAX - 1,
        };
        let read = |t: &FrozenJobEconomicsV1| projection(t, h(4), h(9), h(6), h(2), u64::MAX - 1);
        let view = read(&terms).unwrap();
        assert_eq!(view["jobMaximumCcu"], (u128::MAX - 1).to_string());
        assert_eq!(view["reservedRewardSompi"], (u64::MAX - 1).to_string());
        assert_eq!(view["awardConfirmed"], Value::Null);
        for wrong in [
            FrozenJobEconomicsV1 { model: h(10), ..terms },
            FrozenJobEconomicsV1 { descriptor: h(10), ..terms },
            FrozenJobEconomicsV1 { profile: h(10), ..terms },
            FrozenJobEconomicsV1 { reserved_reward: u64::MAX, ..terms },
        ] {
            assert!(read(&wrong).is_err());
        }
        terms.w_job_max = u128::MAX;
        assert!(read(&terms).is_err());
    }
}
