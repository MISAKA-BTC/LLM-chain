//! Public mainnet paid EXEC inputs, committed immediately before the MAD2 genesis trailer.
use super::{mad2_profile::ModelGovernanceProfile, panel_policy::Tb1PanelPolicy, stage_capacity, winner_clock};
use crate::{
    Hash, Hash64,
    config::params::{ForkActivation, Params},
};
use borsh::{BorshDeserialize, BorshSerialize};

#[derive(Clone, Debug, BorshSerialize, BorshDeserialize)]
pub struct PaidTb1Profile {
    pub predecessor_plan: Hash64,
    pub predecessor_params: Hash,
    pub stage_capacity: stage_capacity::Policy,
    pub activation_daa: u64,
    pub difficulty: Hash64,
    pub target: [u8; 33],
    pub court: winner_clock::Policy,
    pub bmr1: crate::palw_bmr1_consent::Policy,
    pub panel: Tb1PanelPolicy,
}

impl PaidTb1Profile {
    const TAG: &[u8; 8] = b"FOW1TB01";
    const ORIGINAL_WINDOW_TAG: &[u8; 8] = b"FOW1TB02";
    const SIZE: usize =
        2 * 64 + 32 + stage_capacity::POLICY_BYTES + 8 + 33 + winner_clock::POLICY_BYTES + 6 * 8 + 4 + 3 * (64 + 8) + 4 + 2592 + 1;

    pub fn genesis_trailer(&self) -> std::io::Result<Vec<u8>> {
        if !self.stage_capacity.short_freeze || !self.stage_capacity.authenticated_handover {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "FOW1TB01 requires authenticated short-freeze capacity",
            ));
        }
        let mut bytes = borsh::to_vec(self)?;
        bytes.extend_from_slice(if self.stage_capacity.original_window { Self::ORIGINAL_WINDOW_TAG } else { Self::TAG });
        Ok(bytes)
    }

    fn read(prefix: &[u8]) -> Option<Self> {
        let (bytes, original_window) = match prefix.strip_suffix(Self::ORIGINAL_WINDOW_TAG) {
            Some(body) => (body, true),
            None => (prefix.strip_suffix(Self::TAG)?, false),
        };
        let mut card = Self::try_from_slice(bytes.get(bytes.len().checked_sub(Self::SIZE)?..)?).ok()?;
        // FOW1TB01 selects the authenticated, short-freeze policy encoding.
        card.stage_capacity.authenticated_handover = true;
        card.stage_capacity.short_freeze = true;
        card.stage_capacity.original_window = original_window;
        Some(card)
    }
}

impl Params {
    /// FIRSTL01 immediately precedes the funded TB1 card on a fresh chain.
    pub(crate) fn first_lead_genesis_policy(&self) -> Option<crate::palw_bond_budget_v1::first_lead::Policy> {
        if !self.autonomous_model_governance_at(u64::MAX) {
            return None;
        }
        let prefix = ModelGovernanceProfile::genesis_prefix(self.genesis.coinbase_payload)?;
        let paid = PaidTb1Profile::read(prefix)?;
        let trailer = paid.genesis_trailer().ok()?;
        crate::palw_bond_budget_v1::first_lead::Policy::read(prefix.strip_suffix(trailer.as_slice())?)
    }

    pub(crate) fn install_mainnet_paid_tb1(
        &mut self,
        governance: &ModelGovernanceProfile,
    ) -> Result<(), crate::palw_mode_v2::PalwModeV2Error> {
        use crate::palw_mode_v2::PalwModeV2Error::Invalid;
        let card = ModelGovernanceProfile::genesis_prefix(self.genesis.coinbase_payload)
            .and_then(PaidTb1Profile::read)
            .ok_or(Invalid("missing paid TB1 genesis terms"))?;
        let cut = ForkActivation::new(card.activation_daa);
        if card.activation_daa != governance.activation_daa
            || cut == ForkActivation::never()
            || card.predecessor_plan == Hash64::default()
            || card.predecessor_params == Hash::default()
            || card.difficulty == Hash64::default()
            || card.target == [0; 33]
            || super::exec_registration::exec_target_threshold(&card.target).is_none()
            || !card.court.valid()
            || card.court.from_daa != card.activation_daa
            || !card.panel.valid_winner_profile()
            || card.bmr1.from_daa != card.activation_daa
            || card.bmr1.max_review_daa != governance.max_retirement_review_daa
            || self.palw_bmr1_policy.is_some_and(|policy| policy != card.bmr1)
            || self.palw_tb1_common_roles_v1.is_some_and(|at| at != cut)
            || self.palw_ticket_qualified_panel_v1.is_some_and(|at| at != cut)
            || self.palw_winner_difficulty.is_some_and(|terms| terms != (card.difficulty, card.target))
            || self.palw_winner_court_clock.is_some_and(|clock| clock != card.court)
            || self.palw_tb1_common_capacity.is_some()
        {
            return Err(Invalid("invalid or conflicting paid TB1 genesis terms"));
        }
        self.palw_tb1_common_roles_v1 = Some(cut);
        self.palw_ticket_qualified_panel_v1 = Some(cut);
        self.palw_winner_difficulty = Some((card.difficulty, card.target));
        self.palw_winner_court_clock = Some(card.court);
        self.palw_bmr1_policy = Some(card.bmr1);
        self.palw_mainnet_paid_tb1 = Some((self.genesis.hash, std::sync::Arc::new(card)));
        Ok(())
    }

    pub fn mainnet_paid_tb1_profile(&self) -> Option<&PaidTb1Profile> {
        if !self.uses_genesis_contract() {
            return None;
        }
        let governance = ModelGovernanceProfile::from_genesis_payload(self.genesis.coinbase_payload)?;
        if !governance.registered_hex64 {
            return None;
        }
        let (genesis, card) = self.palw_mainnet_paid_tb1.as_ref()?;
        let cut = Some(ForkActivation::new(card.activation_daa));
        (*genesis == self.genesis.hash
            && governance.activation_daa == card.activation_daa
            && self.palw_tb1_common_roles_v1 == cut
            && self.palw_ticket_qualified_panel_v1 == cut
            && self.palw_winner_difficulty == Some((card.difficulty, card.target))
            && self.palw_winner_court_clock == Some(card.court)
            && self.palw_bmr1_policy == Some(card.bmr1))
        .then_some(card)
    }

    /// The first recovery is authenticated by the paid Genesis record. A later
    /// ROLE cut can pin that predecessor without a Testnet enrollment ballot.
    /// Never extend the grants or reinterpret the roster on a legacy MAD2 card.
    pub(crate) fn mainnet_tb1_generation_predecessor(&self, cut: u64) -> Option<&PaidTb1Profile> {
        let card = self.mainnet_paid_tb1_profile()?;
        (card.activation_daa < cut
            && cut != u64::MAX
            && self.autonomous_model_governance_at(cut)
            && self.mainnet_paid_tb1_matches_genesis()
            && self.palw_mad2_first.is_none()
            && self.palw_tb1_common_capacity.is_none()
            && self.palw_common_recovery_cut() == Some(card.activation_daa)
            && super::common_rebootstrap::authorized_ruleset(self).is_some())
        .then_some(card)
    }

    /// Scope of a finite local KEY02 mandate on already validated parameters.
    /// The generation Fence validates its predecessor pins; the selected ROLE
    /// and the previous cohort still have to authorize the actual handover.
    pub fn mainnet_tb1_generation_profile_at(&self, daa: u64) -> Option<&PaidTb1Profile> {
        let rules = self.palw_tb1_generation?;
        if rules.genesis != self.genesis.hash || daa < rules.activation_daa
            || ((rules.edge_commitments.is_some() || rules.follow_plan.is_some()) && rules.check_public_successor(self).is_err())
        {
            return None;
        }
        self.mainnet_tb1_generation_predecessor(rules.activation_daa)
    }

    pub(crate) fn mainnet_paid_tb1_matches_genesis(&self) -> bool {
        let Some(card) = self.mainnet_paid_tb1_profile() else { return false };
        card.stage_capacity.short_freeze
            && card.stage_capacity.authenticated_handover
            && ModelGovernanceProfile::genesis_prefix(self.genesis.coinbase_payload)
                .is_some_and(|prefix| card.genesis_trailer().is_ok_and(|bytes| prefix.ends_with(&bytes)))
    }
}
