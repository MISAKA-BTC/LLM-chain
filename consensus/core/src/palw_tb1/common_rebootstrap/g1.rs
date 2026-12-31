//! RFC-0006 §9.2. Public G1-316 and T12-EDGE-316 use distinct, pinned ROLE commitments.
//! The first plan ID and the post-result rule ID are not interchangeable.
use super::{CommonRecovery, CommonRoleTerms, Hash64, Params};
use crate::palw_tb1::{common_role::handover::generation::Rules, panel_reply_carrier::replay_policy_id};

const INITIAL: [[u64; 6]; 3] = [[148, 204, 225, 244, 263, 269], [36, 88, 108, 128, 148, 286], [287, 341, 358, 375, 391, 564]];
const EDGE_INITIAL: [[u64; 6]; 3] = [[135, 189, 206, 224, 240, 269], [36, 85, 101, 119, 135, 286], [287, 341, 358, 375, 391, 564]];
const NEXT: [[u64; 6]; 3] = [[172, 224, 244, 262, 278, 331], [71, 120, 139, 155, 172, 347], [350, 404, 422, 438, 454, 625]];
const WINDOWS: [[u64; 2]; 3] = [[136, 143], [144, 152], [284, 316]];
const BOND: u64 = 100_000_000;
const MAX_CANDIDATES: u32 = 3300;

fn adopted(r: &Rules) -> bool {
    r.activation_daa > 32101
        && r.activation_daa < u64::MAX
        && !r.receipt_calendar
        && r.restart.is_none()
        && r.edge_commitments.is_none()
        && r.follow_plan.is_none()
        && r.max_shift == 15
        && r.blue_after_result == NEXT
        && r.daa_after_start == WINDOWS
        && r.prior_params.to_string() == "16c4e75434e577f7668aea6c1a14b3e974b1c02d523a34d5728c12c2567afa5c"
        && r.prior_schedule.to_string() == "dc53cf7b750edc2a8a871fd59fdc00bfd572d06a567f5b3a72e6e9ef1d264bcd"
}

fn next_terms(a: u64, suite: Hash64, rule_id: Hash64) -> Option<CommonRoleTerms> {
    Some(CommonRoleTerms {
        next_suite: suite,
        next_schedule: rule_id,
        service_from_daa: a.checked_add(316)?,
        service_until_exclusive: a.checked_add(632)?,
        evidence_until_exclusive: a.checked_add(776)?,
        exposure_sompi: BOND,
        max_candidates: MAX_CANDIDATES,
    })
}

pub(super) fn check(c: &CommonRecovery, params: &Params, inclusion_blue: u64) -> Result<(), &'static str> {
    let Some(r) = params.palw_tb1_generation else {
        return Ok(());
    };
    let edge = r.public_edge_contract(params);
    if !params.is_palw_testnet12_genesis() || (!edge && !adopted(&r)) || c.valid_from_daa < r.activation_daa {
        return Ok(());
    }
    let policy = params.palw_tb1_stage_capacity_policy().ok_or("missing G1 capacity policy")?;
    let (initial, limit) = if edge { (EDGE_INITIAL, 3246) } else { (INITIAL, MAX_CANDIDATES) };
    if r.genesis != c.genesis
        || !policy.reserves_generation_with_restart(limit, true, edge)
        || !policy.fits_generation_vss(params, &initial)
    {
        return Err("wrong G1 chain or insufficient initial capacity");
    }
    check_calendar(c, r.id(), inclusion_blue, initial, limit)
}

fn check_calendar(
    c: &CommonRecovery,
    rule_id: Hash64,
    inclusion_blue: u64,
    initial: [[u64; 6]; 3],
    limit: u32,
) -> Result<(), &'static str> {
    let a = c.valid_from_daa;
    let t = &c.terms;
    let plan = &c.plan;
    let mut next = next_terms(a, plan.suite, rule_id).ok_or("G1 horizon overflow")?;
    next.max_candidates = limit;
    if c.deadline_exclusive_daa != a + 16
        || t.service_from_daa != a + 16
        || t.service_until_exclusive != a + 316
        || t.evidence_until_exclusive != a + 460
        || t.exposure_sompi != BOND
        || t.max_candidates != limit
    {
        return Err("wrong G1 initial terms");
    }
    // Public commitments independently derived in testnet12_tb1_g1_adoption.policy().
    if plan.suite.to_string()
        != "3b93dbbef8a5a0a9e3a8a10283900ec0326c1dc7bf01bfbb73b6ae2fec4ace98562545e2651e5c1a685d1b5920983b2a201281a958d457d1b20638f48b2fa271"
        || plan.rounds[0].freeze_policy.to_string()
            != "06d0353c16ddced226ab76538adb2681e61f7ba973f09ee1c811f1be6c14b4da56c1d08ba84ebde69732564773bc2423770d08c5c80d78ca0e0696b9384c470b"
        || plan.rounds[1].freeze_policy != replay_policy_id(1)
        || plan.rounds[2].freeze_policy != next.policy_root()
    {
        return Err("wrong G1 suite, EXEC, PANEL or successor commitment");
    }
    // B is the original template score. Later inclusion cannot move any cut.
    let b = plan.rounds[0].vss_and_freeze_blue[0]
        .checked_sub(initial[0][0])
        .filter(|b| *b > 0 && *b <= inclusion_blue)
        .ok_or("invalid G1 template clock")?;
    for ((round, offsets), [lo, hi]) in plan.rounds.iter().zip(initial).zip(WINDOWS) {
        if round.release_from_daa != a + lo
            || round.deadline_exclusive_daa != a + hi
            || round.vss_and_freeze_blue.into_iter().zip(offsets).any(|(cut, delta)| b.checked_add(delta) != Some(cut))
        {
            return Err("wrong G1 initial calendar");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_edge316_pins_the_first_assignment_and_rejects_cross_profile_replay() {
        let mut edge: Rules = serde_json::from_slice(include_bytes!("g1/edge316.json")).unwrap();
        let base = crate::config::params::palw_t12_shipped_params();
        let mut overlay: crate::config::params::OverrideParams = serde_json::from_slice(include_bytes!("g1/rc3.json")).unwrap();
        let prior = base.clone().override_params(overlay.clone()).unwrap();
        assert!(!edge.valid(&prior));
        edge.activation_daa = 40_000;
        assert_eq!(
            edge.id().to_string(),
            "cc921c23887bb1c6cac43e71e49ebb875a6ade1858ba6c699ee2f9109cc46e7d4494c098962a3e4c20353e5532f17557cb88d439a6bbe67305ba321d40b2eb94"
        );
        assert!(edge.valid(&prior));
        assert!(!adopted(&edge));
        assert!(!Rules { restart: None, ..edge }.valid(&prior));
        assert!(!Rules { follow_plan: None, ..edge }.valid(&prior));
        let mut other = edge;
        other.daa_after_start[1][0] = 162;
        assert!(!other.valid(&prior));
        other = edge;
        other.edge_commitments.as_mut().unwrap().swap(0, 1);
        assert!(!other.valid(&prior));
        overlay.palw_tb1_generation = Some(edge);
        let active = base.override_params(overlay).unwrap();
        assert_ne!(active.consensus_params_id(), prior.consensus_params_id());
        assert_ne!(active.consensus_schedule_id(), prior.consensus_schedule_id());
        assert!(!Rules::ordinary_edge_supply_at(&prior, 40_000));
        assert!(!Rules::ordinary_edge_supply_at(&active, 39_999));
        assert!(Rules::ordinary_edge_supply_at(&active, 40_000));
        assert!(!edge.valid(&active));
        let mut c: CommonRecovery = borsh::from_slice(&[0u8; super::super::BODY_LEN]).unwrap();
        c.genesis = edge.genesis;
        c.valid_from_daa = 41000;
        c.deadline_exclusive_daa = 41016;
        c.terms.service_from_daa = 41016;
        c.terms.service_until_exclusive = 41316;
        c.terms.evidence_until_exclusive = 41460;
        c.terms.exposure_sompi = BOND;
        c.terms.max_candidates = 3246;
        c.plan.suite = "3b93dbbef8a5a0a9e3a8a10283900ec0326c1dc7bf01bfbb73b6ae2fec4ace98562545e2651e5c1a685d1b5920983b2a201281a958d457d1b20638f48b2fa271".parse().unwrap();
        c.plan.rounds[0].freeze_policy = "06d0353c16ddced226ab76538adb2681e61f7ba973f09ee1c811f1be6c14b4da56c1d08ba84ebde69732564773bc2423770d08c5c80d78ca0e0696b9384c470b".parse().unwrap();
        c.plan.rounds[1].freeze_policy = replay_policy_id(1);
        c.plan.rounds[2].freeze_policy = "dbaa8effd8474219dbf06b73ac6717f9fd58d05a779fd8684e55c4297243816dc453555d50063f2b1e82d187831b06187db53b31c2825494ee7caecdd9f05761".parse().unwrap();
        for (i, round) in c.plan.rounds.iter_mut().enumerate() {
            round.vss_and_freeze_blue = EDGE_INITIAL[i].map(|v| v + 150000);
            round.release_from_daa = 41000 + WINDOWS[i][0];
            round.deadline_exclusive_daa = 41000 + WINDOWS[i][1];
        }
        assert_eq!(check(&c, &active, 150000), Ok(()));
        let mut bad = c.clone();
        bad.terms.max_candidates = MAX_CANDIDATES;
        assert!(check(&bad, &active, 150000).is_err());
        bad = c.clone();
        bad.plan.rounds[0].vss_and_freeze_blue = INITIAL[0].map(|v| v + 150000);
        assert!(check(&bad, &active, 150000).is_err());
        bad = c;
        bad.plan.rounds[2].freeze_policy = Hash64::default();
        assert!(check(&bad, &active, 150000).is_err());
    }

    #[test]
    fn adopted_initial_contract_and_successor_vector() {
        // Independent Python fixture. Does not represent a selected origin, authorization or release.
        let rule: Rules=serde_json::from_str(r#"{"prior_params":"16c4e75434e577f7668aea6c1a14b3e974b1c02d523a34d5728c12c2567afa5c","prior_schedule":"dc53cf7b750edc2a8a871fd59fdc00bfd572d06a567f5b3a72e6e9ef1d264bcd","genesis":"a27f8f44fe4d91a5bed940be9dbd6d260ccb95cc00d948b1c08ddb6bd1a5f02542a6cf35c7a4d959ba4863ac1557861671763e5cc22937c697870283a8ca1f23","activation_daa":40000,"blue_after_result":[[172,224,244,262,278,331],[71,120,139,155,172,347],[350,404,422,438,454,625]],"daa_after_start":[[136,143],[144,152],[284,316]],"max_shift":15}"#).unwrap();
        assert!(adopted(&rule));
        assert!(!adopted(&Rules { max_shift: 14, ..rule }));
        assert_eq!(
            rule.id().to_string(),
            "e54bd26804dfacc380dff850fe4d778a09c53f48f95505be0a0fb98efc08fbf3f223737c92c098116dd6621c0a565b97c67a0fbc63e2140f2046f5e037ec899e"
        );
        let base = crate::config::params::palw_t12_shipped_params();
        let overlay = serde_json::from_slice(include_bytes!("g1/rc3.json")).unwrap();
        let params = base.clone().override_params(overlay).unwrap();
        assert_eq!(params.consensus_params_id(), rule.prior_params);
        assert_eq!(params.consensus_schedule_id(), rule.prior_schedule);
        assert!(rule.valid(&params));
        let mut overlay: crate::config::params::OverrideParams = serde_json::from_slice(include_bytes!("g1/rc3.json")).unwrap();
        overlay.palw_tb1_generation = Some(rule);
        let active = base.override_params(overlay).unwrap();
        assert_eq!(active.palw_tb1_generation, Some(rule));
        assert_ne!(active.consensus_params_id(), rule.prior_params);
        assert_ne!(active.consensus_schedule_id(), rule.prior_schedule);
        let policy = crate::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY;
        assert!(policy.reserves_generation_with_restart(MAX_CANDIDATES, true, false));
        assert!(policy.fits_generation_vss(&params, &INITIAL));
        assert!(policy.fits_generation_vss(&params, &NEXT));

        let mut c: CommonRecovery = borsh::from_slice(&[0u8; super::super::BODY_LEN]).unwrap();
        c.genesis = rule.genesis;
        c.valid_from_daa = 41000;
        c.deadline_exclusive_daa = 41016;
        c.terms.service_from_daa = 41016;
        c.terms.service_until_exclusive = 41316;
        c.terms.evidence_until_exclusive = 41460;
        c.terms.exposure_sompi = BOND;
        c.terms.max_candidates = MAX_CANDIDATES;
        c.plan.suite = "3b93dbbef8a5a0a9e3a8a10283900ec0326c1dc7bf01bfbb73b6ae2fec4ace98562545e2651e5c1a685d1b5920983b2a201281a958d457d1b20638f48b2fa271".parse().unwrap();
        let roots:[Hash64;3] = ["06d0353c16ddced226ab76538adb2681e61f7ba973f09ee1c811f1be6c14b4da56c1d08ba84ebde69732564773bc2423770d08c5c80d78ca0e0696b9384c470b".parse().unwrap(),"2160d76da08d1659b04e1baa9050f86b27c4691e9ed2255a926dcd9294909f689151242f4e3e9913a9828dde723bd6dfc7ef6e7fb7b298739213ebebb77d7781".parse().unwrap(),"8ac564c15275c8bc129d70756e28b4186e89e2314856bc2231f79423088fd803aad51b79f9cba07461a2f61397a33b8fa8f267fa324aed1a9f7b7afa8cef1ef4".parse().unwrap()];
        for (i, round) in c.plan.rounds.iter_mut().enumerate() {
            round.freeze_policy = roots[i];
            round.vss_and_freeze_blue = INITIAL[i].map(|v| v + 150000);
            round.release_from_daa = 41000 + WINDOWS[i][0];
            round.deadline_exclusive_daa = 41000 + WINDOWS[i][1];
        }
        assert!(check(&c, &active, 150000).is_ok());
        let mut bad = c.clone();
        bad.plan.rounds[2].freeze_policy =
            next_terms(c.valid_from_daa, c.plan.suite, CommonRecovery::schedule(&c.plan)).unwrap().policy_root();
        assert!(check(&bad, &active, 150000).is_err());
        // The new guard must not reinterpret receipts accepted before the cut.
        assert!(check(&bad, &params, 150000).is_ok());
        bad.valid_from_daa = rule.activation_daa - 1;
        assert!(check(&bad, &active, 150000).is_ok());
        bad.valid_from_daa = rule.activation_daa;
        assert!(check(&bad, &active, 150000).is_err());
        assert!(check_calendar(&c, rule.id(), 150000, INITIAL, MAX_CANDIDATES).is_ok());
        assert!(check_calendar(&c, rule.id(), 150006, INITIAL, MAX_CANDIDATES).is_ok());
        assert!(check_calendar(&c, rule.id(), 149999, INITIAL, MAX_CANDIDATES).is_err());
        assert!(check_calendar(&c, CommonRecovery::schedule(&c.plan), 150000, INITIAL, MAX_CANDIDATES).is_err());
        for i in 0..3 {
            let mut changed = c.clone();
            changed.plan.rounds[i].freeze_policy = Hash64::default();
            assert!(check_calendar(&changed, rule.id(), 150000, INITIAL, MAX_CANDIDATES).is_err());
            for j in 0..6 {
                let mut changed = c.clone();
                changed.plan.rounds[i].vss_and_freeze_blue[j] += 1;
                assert!(check_calendar(&changed, rule.id(), 150000, INITIAL, MAX_CANDIDATES).is_err());
            }
        }
        c.deadline_exclusive_daa += 1;
        assert!(check_calendar(&c, rule.id(), 150000, INITIAL, MAX_CANDIDATES).is_err());
        assert!(next_terms(u64::MAX - 775, c.plan.suite, rule.id()).is_none());
    }
}
