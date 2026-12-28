//! A GC2 accepting block advances the market clock. After annex activation
//! it does not supply the transaction permit for orders in merged bodies.
//! exec_carrier::apply has already checked and charged the scheduled uses.
use super::*;
use crate::palw_gc2::profile::Gc2Profile;
use crate::palw_unified_carrier_and_eligibility_v1::schedule::ExecPurpose;

pub(super) enum Sources {
    Accepting(bool),
    Merged(BTreeSet<Hash64>),
}

impl Sources {
    pub(super) fn at(extras: &PalwTransitionExtrasV1, daa: u64) -> Self {
        let accepting = extras.exec_carrier.as_ref().and_then(|r| r.as_ref().ok()).and_then(|c| c.spend()).map(|s| s.purpose);
        let merged = extras.merged_exec_carriers.iter().filter_map(|c| Some((c.block(), c.spend()?.purpose)));
        Self::select(extras.gc2_protocol_profile.as_ref(), daa, accepting, merged)
    }

    // Record membership only. A sorted source set must never be used to
    // determine the execution order or the priority of a cancellation.
    fn select(
        profile: Option<&Gc2Profile>,
        daa: u64,
        accepting: Option<ExecPurpose>,
        merged: impl Iterator<Item = (Hash64, ExecPurpose)>,
    ) -> Self {
        if profile.is_some_and(|p| p.exec_annex_at(daa)) {
            Self::Merged(merged.filter_map(|(block, purpose)| (purpose == ExecPurpose::Transactions).then_some(block)).collect())
        } else {
            Self::Accepting(accepting == Some(ExecPurpose::Transactions))
        }
    }

    pub(super) fn permits(&self, source: Option<Hash64>) -> bool {
        match self {
            Self::Accepting(allowed) => *allowed,
            Self::Merged(blocks) => source.is_some_and(|id| blocks.contains(&id)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_gc2::mainnet_contract_tests::market_exec_profile;
    use ExecPurpose::{Slice, Transactions};

    #[test]
    fn only_merged_transactions_authorize_their_own_orders_from_the_annex_boundary() {
        let h = Hash64::from_u64_word;
        let profile = market_exec_profile();
        let at = profile.exec_annex_activation_daa().unwrap();
        let carriers = [(h(9), Transactions), (h(3), Slice), (h(7), Transactions)];
        for accepting in [None, Some(Transactions)] {
            let sources = Sources::select(Some(&profile), at, accepting, carriers.into_iter());
            assert!(sources.permits(Some(h(9))));
            assert!(sources.permits(Some(h(7))));
            assert!(!sources.permits(Some(h(3))));
            assert!(!sources.permits(Some(h(4))));
            assert!(!sources.permits(None));
        }
        assert!(!Sources::select(Some(&profile), at + 1, Some(Transactions), std::iter::empty()).permits(Some(h(9))));
        for (p, daa) in [(Some(&profile), at - 1), (None, at)] {
            assert!(Sources::select(p, daa, Some(Transactions), carriers.into_iter()).permits(None));
            assert!(!Sources::select(p, daa, None, carriers.into_iter()).permits(Some(h(9))));
        }
    }
}
