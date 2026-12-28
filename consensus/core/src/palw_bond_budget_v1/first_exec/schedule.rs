//! A fresh chain has no legacy market census. Preserve the original calendar
//! and opening history for all T12 and isolated migration contracts.
use super::*;
use crate::palw_state_v2::PalwStateParamsV2;

mod checkpoint;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GenesisExec {
    pub activation_daa: u64,
    /// A signed EXEC quote need not equal a whole block's Lead price.
    pub reward_sompi: u64,
    /// Explicit release value, bounded by the existing proposal journal.
    pub slots: u8,
}

impl GenesisExec {
    pub(crate) fn validate(self, policy: first_lead::Policy) -> Result<(), &'static str> {
        if self.activation_daa < policy.activation
            || self.activation_daa == u64::MAX
            || self.slots == 0
            || u64::from(self.slots) > first_lead::t12::EXEC_V4_MAX_PRICES
            || policy.epoch_daa == 0
            || self.reward_sompi == 0
            || self
                .reward_sompi
                .checked_mul(u64::from(self.slots))
                .and_then(|n| n.checked_add(policy.dedicated_reward))
                .is_none_or(|n| n > policy.epoch_reward_limit)
        {
            return Err("invalid first EXEC start, journal capacity or reward ceiling");
        }
        // RFC-0012 §3.5 protects the acquired epoch and its successor.
        let start = self.activation_daa - (self.activation_daa - policy.activation) % policy.epoch_daa;
        if policy.epoch_daa.checked_mul(first_lead::t12::EXEC_V4_EPOCHS).and_then(|span| start.checked_add(span)).is_none() {
            return Err("first EXEC has no representable expiry boundary");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Schedule {
    Genesis(GenesisExec, first_lead::Policy),
    Migration(first_lead::Testnet12Fence),
}

impl From<first_lead::Testnet12Fence> for Schedule {
    fn from(fence: first_lead::Testnet12Fence) -> Self {
        Self::Migration(fence)
    }
}

impl From<&first_lead::Testnet12Fence> for Schedule {
    fn from(fence: &first_lead::Testnet12Fence) -> Self {
        Self::Migration(*fence)
    }
}

impl Params {
    /// Resolve the original terms for a CLI quote or a checkpoint before
    /// consulting the selected state. A T12 v3 migration has no EXEC pool.
    pub fn first_exec_schedule(&self) -> Option<Schedule> {
        if let Some(fence) = self.palw_first_lead_t12 {
            return fence.exec_history.map(|_| Schedule::Migration(fence));
        }
        Some(Schedule::Genesis(self.genesis_exec_policy()?, self.first_lead_genesis_policy()?))
    }
}

impl PalwStateParamsV2 {
    pub fn first_exec_schedule(&self) -> Option<Schedule> {
        if let Some(f) = self.first_lead_testnet12 {
            return f.exec_v4().then_some(Schedule::Migration(f));
        }
        Some(Schedule::Genesis(self.genesis_exec?, self.first_lead_policy?))
    }

    pub(crate) fn first_exec_at(&self, daa: u64) -> Option<Schedule> {
        self.first_exec_schedule().filter(|schedule| schedule.active_at(daa))
    }
}

impl Schedule {
    pub fn active_at(self, daa: u64) -> bool {
        match self {
            Self::Genesis(exec, _) => daa >= exec.activation_daa,
            Self::Migration(fence) => fence.exec_v4() && daa >= fence.activation_daa,
        }
    }

    pub(crate) fn quote(self, policy: first_lead::Policy) -> u64 {
        match self {
            Self::Genesis(exec, _) => exec.reward_sompi,
            Self::Migration(_) => policy.lead_reward,
        }
    }

    pub(crate) fn slots(self) -> u64 {
        match self {
            Self::Genesis(exec, _) => u64::from(exec.slots),
            Self::Migration(_) => first_lead::t12::EXEC_V4_MAX_PRICES,
        }
    }

    pub fn exec_checkpoint_matches(self, daa: u64, book: Option<&PalwBondBudgetStateV1>) -> bool {
        let (exec, policy) = match self {
            Self::Genesis(exec, policy) => (exec, policy),
            Self::Migration(fence) => return fence.exec_checkpoint_matches(daa, book),
        };
        if exec.validate(policy).is_err() || !first_lead::genesis_split_matches(book, daa, policy) {
            return false;
        }
        if !self.active_at(daa) {
            return book.is_none_or(|book| !book.models.values().any(is_record));
        }
        let Some(book) = book else { return false };
        let Some(epoch) = book.header.allocation else { return false };
        pool_at_epoch(book, epoch.index) && plans::valid_for_release(book, epoch.index, daa, exec.reward_sompi, self.slots())
    }
}
