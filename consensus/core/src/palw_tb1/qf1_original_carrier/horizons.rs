//! Project the signed Original deadlines before inference and submission.
//! Admission uses the measured storage policy and additionally checks the block size.
use crate::palw_tb1::{
    exec_registration::{ExecRegistration, PostFinalTerms},
    winner_clock::{Deadlines, Policy},
};

/// Only for a new Original. Existing receipts and subsequent operations retain
/// their own clocks, even when the intake window has since closed.
pub fn check_winner_horizons(registration: &ExecRegistration<'_>, daa: u64) -> Result<Option<Deadlines>, &'static str> {
    projected(
        registration.court_policy,
        registration.deadline_exclusive_daa,
        registration.quote.map(|quote| quote.deadline),
        registration.post_final,
        daa,
    )
}

fn projected(
    policy: Option<Policy>,
    end: u64,
    funding: Option<u64>,
    post: Option<PostFinalTerms>,
    daa: u64,
) -> Result<Option<Deadlines>, &'static str> {
    let clocks = policy
        .map(|policy| {
            let funded_until = funding.ok_or("missing Court funding quote")?;
            policy.deadlines(daa, end, funded_until).ok_or("Original too late for signed Court horizons")
        })
        .transpose()?;
    check_post_final(post, policy, clocks)?;
    Ok(clocks)
}

pub(super) fn check_post_final(
    post: Option<PostFinalTerms>,
    storage_policy: Option<Policy>,
    clocks: Option<Deadlines>,
) -> Result<(), &'static str> {
    if let Some(terms) = post {
        let clock = clocks.ok_or("post-Final Original lacks Court funding")?;
        let last = terms
            .latest_adjudication_daa(storage_policy.ok_or("missing post-Final Court policy")?)
            .ok_or("post-Final adjudication deadline overflow")?;
        if clock.accepted > terms.last_final_daa
            || terms.notice_until(terms.last_final_daa).is_none_or(|end| end > clock.notice_until)
            || clock.hard_until < last
            || clock.liability_until < last
            || clock.material_until < last
        {
            return Err("post-Final responsibilities exceed the Original reservation");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: u64 = 31_782;
    const END: u64 = OPEN + 16_000;
    const FUNDING: u64 = OPEN + 20_000;
    const POLICY: Policy = Policy {
        from_daa: 24_618,
        notice: 3799,
        hard: 12_239,
        material: 15_241,
        liability: 15_241,
        data: 6872,
        reexecution: 128,
        filing: 1144,
        adjudication: 8,
        inclusion: 32,
        daa_per_service_unit: 2,
        replay_units_per_daa: 137_338_765_924,
        network_stock_bytes: 33_554_432,
        evidence_bytes: 9_939_228,
        source_body_bytes: 500_000,
        max_position_tiles: 20_800,
    };
    const TERMS: PostFinalTerms = PostFinalTerms {
        last_final_daa: OPEN + 16,
        notice_width_daa: 3783,
        miner_liability_sompi: 1_778_248_056_000,
        panel_liability_sompi: 1_778_248_056_000,
    };

    #[test]
    fn original_intake_cannot_outlive_signed_final_even_with_court_funding() {
        let check = |daa| projected(Some(POLICY), END, Some(FUNDING), Some(TERMS), daa);
        for daa in [OPEN, TERMS.last_final_daa] {
            assert_eq!(check(daa).unwrap(), POLICY.deadlines(daa, END, FUNDING));
        }
        let late = TERMS.last_final_daa + 1;
        assert!(POLICY.deadlines(late, END, FUNDING).is_some());
        assert_eq!(check(late), Err("post-Final responsibilities exceed the Original reservation"));
        assert_eq!(projected(Some(POLICY), END, Some(FUNDING), None, late).unwrap(), POLICY.deadlines(late, END, FUNDING));
        assert_eq!(projected(None, END, None, None, late), Ok(None));
    }

    #[test]
    fn original_requires_full_post_final_reservation() {
        let clock = POLICY.deadlines(OPEN, END, FUNDING).unwrap();
        let last = TERMS.latest_adjudication_daa(POLICY).unwrap();
        for short in [
            Deadlines { notice_until: clock.notice_until - 1, ..clock },
            Deadlines { hard_until: last - 1, ..clock },
            Deadlines { liability_until: last - 1, ..clock },
            Deadlines { material_until: last - 1, ..clock },
        ] {
            assert!(check_post_final(Some(TERMS), Some(POLICY), Some(short)).is_err());
        }
        let overflow = PostFinalTerms { last_final_daa: u64::MAX, ..TERMS };
        assert_eq!(check_post_final(Some(overflow), Some(POLICY), Some(clock)), Err("post-Final adjudication deadline overflow"));
        assert!(projected(None, END, Some(FUNDING), Some(TERMS), OPEN).is_err());
        for quote in [None, Some(END - 1)] {
            assert!(projected(Some(POLICY), END, quote, Some(TERMS), OPEN).is_err());
        }
    }
}
