//! The activation export supplies preimages, never authority to adopt a
//! selected-edge calendar. Only an independently reviewed release can pin
//! a public initial schedule and its successor rule on the same Genesis.
use super::{Hash, Hash64, Params, Rules};
use crate::{
    network::NetworkId,
    palw_tb1::common_rebootstrap::{CommonRecovery, authorized_ruleset},
};

#[derive(Clone, Copy)]
struct Approval {
    network: NetworkId,
    genesis: Hash64,
    recovery_ruleset: Hash,
    // CommonRecovery::schedule covers G1 suite, roster and all three
    // original rounds, their absolute cuts and signed freeze policies.
    initial_schedule: Hash64,
    // Rules::id covers predecessor IDs, activation, service commitments,
    // positional follow-on, intent, capacity and signed restart windows.
    successor: Hash64,
    // None preserves the original fixed-absolute schedule. A new release may
    // instead commit ONE template and the maximum independent positive shifts.
    translation: Option<Translation>,
}

#[derive(Clone, Copy)]
struct Translation {
    // The unshifted body contains the original, nonrecursive recovery ruleset.
    template: &'static CommonRecovery,
    max_daa: u64,
    max_blue: u64,
}

// No public suite, dates or signer permission are inferred from a drill.
// This table is part of the reviewed release, never the runtime overlay.
const APPROVED: &[Approval] = &[];

fn select(
    records: &[Approval], network: NetworkId, genesis: Hash64, recovery: Hash, rules: &Rules,
) -> Result<Approval, &'static str> {
    rules.check_public_windows()?;
    if rules.genesis != genesis || genesis == Hash64::default() || recovery == Hash::default()
        || rules.activation_daa == 0 || rules.activation_daa == u64::MAX
        || !rules.shared_job_capacity || rules.edge_commitments.is_none()
        || rules.follow_plan.is_none_or(|plan| plan.terms().is_err())
    {
        return Err("public ROLE requires its own complete funded selected-edge calendar");
    }
    let mut matched = records.iter().filter(|row| row.network == network && row.genesis == genesis);
    let row = matched.next().ok_or("public ROLE edge calendar is not approved for this network and Genesis")?;
    if matched.next().is_some() || row.recovery_ruleset != recovery || row.initial_schedule == Hash64::default()
        || row.successor != rules.id()
    {
        return Err("public ROLE edge approval is ambiguous or differs from the initial or successor contract");
    }
    Ok(*row)
}

impl Approval {
    fn check_origin(&self, origin: &CommonRecovery) -> Result<(), &'static str> {
        if let Some(band) = self.translation {
            let mut template = band.template.clone();
            template.ruleset = self.recovery_ruleset;
            if !origin.translation_of(&template, band.max_daa, band.max_blue) {
                return Err("recovery outside the approved date range or changes committed terms");
            }
            return Ok(());
        }
        if !self.accepts_initial(
            origin.generation, origin.genesis, origin.ruleset, origin.terms.next_schedule, CommonRecovery::schedule(&origin.plan),
        ) {
            return Err("first ROLE recovery differs from the approved public edge origin");
        }
        Ok(())
    }

    fn accepts_initial(&self, generation: u64, genesis: Hash64, recovery: Hash, signed: Hash64, opened: Hash64) -> bool {
        generation == 1 && genesis == self.genesis && recovery == self.recovery_ruleset
            && signed == self.initial_schedule && opened == self.initial_schedule
    }
}

impl Rules {
    /// This value is inside the existing predecessor signatures. The template
    /// identifies the incident, not a second authority alongside that quorum.
    pub(crate) fn bind_recovery_schedule(&self, params: &Params, fixed: Hash) -> Option<Hash> {
        self.bind_calendar(APPROVED, params.net, params.genesis.hash, fixed)
    }

    fn bind_calendar(&self, records: &[Approval], network: NetworkId, genesis: Hash64, fixed: Hash) -> Option<Hash> {
        use sha3::{Digest, Sha3_256};
        let mut rows = records.iter().filter(|a| a.network == network && a.genesis == genesis);
        let Some(row) = rows.next() else { return Some(fixed) };
        if rows.next().is_some() { return None; }
        let Some(band) = row.translation else { return Some(fixed) };
        let t = band.template;
        if self.edge_commitments.is_none() || t.ruleset != fixed || t.generation != 1 || t.genesis != genesis
            || t.valid_from_daa < self.activation_daa || t.terms.next_schedule != row.initial_schedule
            || t.terms.next_schedule != CommonRecovery::schedule(&t.plan)
            || self.id() != row.successor || self.prior_params == Hash::default() || self.prior_schedule == Hash::default()
        { return None; }
        let record = (network.to_string(), t.genesis, self.prior_params, self.prior_schedule,
            self.id(), fixed, t.assignment(), band.max_daa, band.max_blue);
        Some(Hash::from_bytes(Sha3_256::new().chain_update(b"MISAKA/TB1/initial-calendar/v1")
            .chain_update(borsh::to_vec(&record).ok()?).finalize().into()))
    }

    pub(crate) fn requires_selected_activation(&self, params: &Params) -> bool {
        params.uses_genesis_contract() && APPROVED.iter().any(|r| r.genesis == params.genesis.hash
            && r.network == params.net && r.successor == self.id() && r.translation.is_some())
    }

    fn public_approval(&self, params: &Params) -> Result<Approval, &'static str> {
        if !params.uses_genesis_contract() || params.is_paid_devnet() {
            return Err("public ROLE edges require the shipped public Genesis");
        }
        let recovery = authorized_ruleset(params).ok_or("missing public ROLE recovery authority")?;
        select(APPROVED, params.net, params.genesis.hash, recovery, self)
    }

    pub(crate) fn check_public_successor(&self, params: &Params) -> Result<(), &'static str> {
        self.public_approval(params).map(|_| ())
    }

    pub(crate) fn check_public_origin(&self, params: &Params, origin: &CommonRecovery) -> Result<(), &'static str> {
        if self.requires_selected_activation(params) && origin.valid_from_daa < self.activation_daa {
            return Err("recovery calendar precedes the reviewed activation");
        }
        if !params.uses_genesis_contract() || self.edge_commitments.is_none() || origin.valid_from_daa < self.activation_daa {
            return Ok(());
        }
        let approval = self.public_approval(params)?;
        approval.check_origin(origin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::NetworkType;
    use super::super::{FollowPlan, edge_contract::plan::{Plan, Window}};
    use crate::palw_tb1::common_role::handover::restart::RestartWindows;

    #[test]
    fn public_edge_approval_reopens_only_the_same_network_genesis_and_signed_calendar() {
        let h = Hash64::from_u64_word;
        let network = NetworkId::with_suffix(NetworkType::Testnet, 13);
        let recovery = Hash::from_bytes([5; 32]);
        let rules = Rules {
            prior_params: Hash::from_bytes([6; 32]),
            prior_schedule: Hash::from_bytes([7; 32]),
            genesis: h(9), activation_daa: 500,
            blue_after_result: [[110, 130, 150, 170, 190, 210], [60, 80, 100, 120, 140, 230], [240, 260, 280, 300, 320, 340]],
            daa_after_start: [[100, 110], [112, 120], [160, 185]], max_shift: 3,
            receipt_calendar: true, candidate_intent: true, bounded_role_controls: true,
            protected_key_intake: true, shared_job_capacity: true, edge_commitments: Some([h(1), h(2), h(3)]),
            follow_plan: Some(FollowPlan::new(Plan {
                max_phase: 7, windows: [269, 285, 288].map(|earliest| Window {
                    earliest, latest: earliest + 3, width: 2, load: [1; 9],
                }),
            }).unwrap()),
            restart: Some(RestartWindows { normal_until_offset: 4, from_offset: 8, until_offset: 100 }),
        };
        let approved = Approval { network, genesis: h(9), recovery_ruleset: recovery, initial_schedule: h(10), translation: None, successor: rules.id() };
        // A released range binds both previous identifiers and both bounds.
        // The signed body then commits to exactly one translated calendar.
        let mut template: CommonRecovery = borsh::from_slice(&[0; crate::palw_tb1::common_rebootstrap::BODY_LEN]).unwrap();
        template.genesis = h(9);
        template.generation = 1;
        template.valid_from_daa = rules.activation_daa;
        template.deadline_exclusive_daa = rules.activation_daa + 20;
        template.ruleset = recovery;
        template.terms.next_schedule = CommonRecovery::schedule(&template.plan);
        let band = Translation { template: Box::leak(Box::new(template.clone())), max_daa: 8, max_blue: 5 };
        let unbound = Approval { initial_schedule: template.terms.next_schedule, translation: Some(band), ..approved };
        let id = rules.bind_calendar(&[unbound], network, h(9), recovery).unwrap();
        assert_ne!(id, recovery);
        let row = Approval { recovery_ruleset: id, ..unbound };
        let confirmed = select(&[row], network, h(9), id, &rules).unwrap();
        assert_eq!(rules.bind_calendar(&[row], network, h(9), recovery), Some(id));
        assert_eq!(rules.bind_calendar(&[row, row], network, h(9), recovery), None);
        assert_eq!(rules.bind_calendar(&[row], network, h(9), id), None);
        for edited in [Translation { max_daa: 9, ..band }, Translation { max_blue: 6, ..band }] {
            let other = Approval { translation: Some(edited), ..row };
            assert_ne!(rules.bind_calendar(&[other], network, h(9), recovery), Some(id));
        }
        for changed in [Rules { prior_schedule: Hash::default(), ..rules }, Rules { prior_params: Hash::default(), ..rules }] {
            assert_eq!(changed.bind_calendar(&[row], network, h(9), recovery), None);
        }
        assert!(confirmed.check_origin(&template).is_err());
        template.ruleset = id;
        assert!(confirmed.check_origin(&template.shifted_unsigned(8, 5).unwrap()).is_ok());
        assert!(confirmed.check_origin(&template.shifted_unsigned(9, 5).unwrap()).is_err());
        assert!(confirmed.check_origin(&template.shifted_unsigned(8, 6).unwrap()).is_err());
        template.stable_anchor = h(23);
        assert!(confirmed.check_origin(&template).is_err());

        let restored: Rules = serde_json::from_slice(&serde_json::to_vec(&rules).unwrap()).unwrap();
        let checked = |records: &[Approval], value: &Rules| select(records, network, h(9), recovery, value);
        let reopened = checked(&[approved], &restored).unwrap();
        assert!(reopened.accepts_initial(1, h(9), recovery, h(10), h(10)));
        assert!(!reopened.accepts_initial(2, h(9), recovery, h(10), h(10)));
        assert!(!reopened.accepts_initial(1, h(9), recovery, h(11), h(10)));
        assert!(!reopened.accepts_initial(1, h(9), recovery, h(10), h(11)));
        assert!(!reopened.accepts_initial(1, h(9), recovery, h(11), h(11)));
        assert!(checked(&[], &restored).is_err());
        assert!(checked(&[approved, approved], &restored).is_err());
        assert!(checked(&[Approval { network: NetworkId::new(NetworkType::Mainnet), ..approved }], &restored).is_err());
        assert!(checked(&[Approval { genesis: h(11), ..approved }], &restored).is_err());
        assert!(checked(&[Approval { recovery_ruleset: Hash::default(), ..approved }], &restored).is_err());
        assert!(checked(&[Approval { initial_schedule: Hash64::default(), ..approved }], &restored).is_err());
        assert!(checked(&[approved], &Rules { activation_daa: 501, ..restored }).is_err());
        assert!(checked(&[approved], &Rules { edge_commitments: Some([h(2), h(1), h(3)]), ..restored }).is_err());
        assert!(checked(&[approved], &Rules { follow_plan: None, ..restored }).is_err());
    }
}
