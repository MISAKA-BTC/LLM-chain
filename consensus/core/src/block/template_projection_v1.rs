//! Local producer retries share one allowance across changed roots and signatures.
//! This policy does not add an admission rule or authorize a state/UTXO commit.
use super::BlockTemplate;
use crate::{Hash64, palw_native_resource_v1::NativeCoverageV1, palw_state_v2::PalwOrderedReplayLimitsV1};

#[derive(Debug)]
pub enum PalwTemplateProjectionResultV1 {
    Ready(BlockTemplate),
    /// Pre-PoW fields changed. All work bound to the previous header must be
    /// rebuilt normally; this value cannot be submitted as a solved block.
    NeedsSignedWork(BlockTemplate),
}

#[derive(Debug)]
pub struct PalwTemplateProjectionBudgetV1 {
    remaining: u8,
    scope: Option<(Hash64, u64, u64)>,
    replay: Option<PalwOrderedReplayLimitsV1>,
    utxo: Option<usize>,
}
impl Default for PalwTemplateProjectionBudgetV1 {
    fn default() -> Self {
        Self { remaining: 4, scope: None, replay: None, utxo: None }
    }
}
impl PalwTemplateProjectionBudgetV1 {
    fn fault(why: &str) -> NativeCoverageV1 {
        NativeCoverageV1::unsupported::<Self>("producer full projection", why)
    }
    /// Avoid starting another expensive inference after this local allowance is exhausted.
    pub fn has_signed_pass_v1(&self) -> bool {
        self.remaining != 0
    }

    pub fn begin_v1(&mut self, parent: Hash64, daa: u64, blue: u64) -> Result<(), NativeCoverageV1> {
        let scope = (parent, daa, blue);
        if self.scope.is_some_and(|old| old != scope) {
            return Err(Self::fault("virtual scope changed; discard the producer attempt"));
        }
        self.scope = Some(scope);
        self.remaining = self.remaining.checked_sub(1).ok_or_else(|| Self::fault("signed projection allowance exhausted"))?;
        Ok(())
    }
    pub fn replay_allowance_v1(&mut self, initial: PalwOrderedReplayLimitsV1) -> PalwOrderedReplayLimitsV1 {
        *self.replay.get_or_insert(initial)
    }
    pub fn retain_replay_v1(&mut self, remaining: PalwOrderedReplayLimitsV1) -> Result<(), NativeCoverageV1> {
        let prior = self.replay.ok_or_else(|| Self::fault("replay allowance was not opened"))?;
        if remaining.passes > prior.passes || remaining.candidate_visits > prior.candidate_visits {
            return Err(Self::fault("a changed signature renewed the replay allowance"));
        }
        self.replay = Some(remaining);
        Ok(())
    }
    pub fn utxo_allowance_v1(&mut self, initial: usize) -> usize {
        *self.utxo.get_or_insert(initial)
    }
    pub fn retain_utxo_v1(&mut self, remaining: usize) -> Result<(), NativeCoverageV1> {
        let prior = self.utxo.ok_or_else(|| Self::fault("UTXO allowance was not opened"))?;
        if remaining > prior {
            return Err(Self::fault("a changed signature renewed the UTXO allowance"));
        }
        self.utxo = Some(remaining);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_projection_retry_cannot_change_parent_or_renew_passes() {
        let parent = Hash64::from_u64_word(1);
        let mut budget = PalwTemplateProjectionBudgetV1::default();
        assert!(budget.begin_v1(parent, 11, 12).is_ok());
        assert!(budget.begin_v1(Hash64::from_u64_word(2), 11, 12).is_err());
        assert!(budget.begin_v1(parent, 12, 12).is_err());
        assert!(budget.begin_v1(parent, 11, 13).is_err());
        for _ in 0..3 {
            assert!(budget.begin_v1(parent, 11, 12).is_ok());
        }
        assert!(budget.begin_v1(parent, 11, 12).is_err());
        assert!(budget.begin_v1(parent, 11, 12).is_err());
    }

    #[test]
    fn changed_signature_retains_both_replay_and_utxo_capacity() {
        let mut budget = PalwTemplateProjectionBudgetV1::default();
        assert!(budget.retain_utxo_v1(1).is_err());
        assert!(budget.retain_replay_v1(PalwOrderedReplayLimitsV1 { passes: 1, candidate_visits: 1 }).is_err());
        let initial = PalwOrderedReplayLimitsV1 { passes: 9, candidate_visits: 100 };
        let remaining = PalwOrderedReplayLimitsV1 { passes: 6, candidate_visits: 40 };
        assert_eq!(budget.replay_allowance_v1(initial), initial);
        assert_eq!(budget.utxo_allowance_v1(8), 8);
        budget.retain_replay_v1(remaining).unwrap();
        budget.retain_utxo_v1(3).unwrap();
        // A later actual header signature opens the same remaining allowance.
        assert_eq!(budget.replay_allowance_v1(initial), remaining);
        assert_eq!(budget.utxo_allowance_v1(8), 3);
        assert!(budget.retain_replay_v1(PalwOrderedReplayLimitsV1 { passes: 7, ..remaining }).is_err());
        assert!(budget.retain_replay_v1(PalwOrderedReplayLimitsV1 { candidate_visits: 41, ..remaining }).is_err());
        assert!(budget.retain_utxo_v1(4).is_err());
        assert_eq!(budget.replay_allowance_v1(initial), remaining);
        assert_eq!(budget.utxo_allowance_v1(8), 3);
    }
}
