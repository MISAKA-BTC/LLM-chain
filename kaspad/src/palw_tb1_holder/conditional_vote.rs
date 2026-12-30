//! A conditional predecessor vote has two persistent bindings. The holder's
//! transition intent survives a new branch or authority. Its pre-provisioned
//! custody journal also excludes legacy votes from the same authority.
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    palw_fast_worker_v1::current,
    palw_tb1::{
        common_role::{handover::conditional::Statement, promotion::Position},
        vss_public::successor_ready::CommonVssEpoch,
    },
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair;
use misaka_palw_remote::tb1_exposure::successor_dealer::common::{release::record_conditional_vote, retain_once};
use std::{io, path::Path};

fn pin(root: &Path, statement: &Statement, at: Position, keys: &[[u8; 2592]; 4], seat: usize, key: &MLDSA87KeyPair) -> io::Result<()> {
    if keys.get(seat).is_none_or(|k| k.as_slice() != key.verification_key.as_slice()) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "conditional signer differs from selected seat"));
    }
    statement.reserve_vote(keys, seat, at, |transition, plan| {
        retain_once(root, &format!("conditional-intent-{transition}"), plan.as_byte_slice())
    })?;
    Ok(())
}

/// The selected reader checks the original contract, full ranking, preceding
/// duties, capacity and funding. It returns the candidate child clocks, never
/// the local wall clock. A changed view may keep an original but cannot relay it.
pub(super) fn prepare(
    root: &Path,
    native: &dyn ConsensusApi,
    (tip, import, generation): (Hash64, u64, u64),
    epoch: &CommonVssEpoch,
    seat: usize,
    key: &MLDSA87KeyPair,
    selected: impl Fn() -> io::Result<(Statement, Position)>,
) -> io::Result<Vec<u8>> {
    let (statement, at) = selected()?;
    if epoch.authority_id != Some(statement.parent_authority)
        || epoch.assignment != statement.parent_assignment
        || !epoch.authenticated_at(native, tip)?
    {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "no selected conditional signing authority"));
    }
    let check = || {
        kaspa_consensus::model::stores::gc2_bootstrap::trust::require_local_issuer()?;
        current(native, tip, import)?;
        if native.palw_producer_read_generation_v1() != Some(generation)
            || selected()? != (statement, at)
            || native.palw_tb1_candidate_clock(tip)? != (at.blue, at.daa)
            || native.get_virtual_daa_score() >= statement.certification.close.daa
            || native.palw_producer_read_generation_v1() != Some(generation)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        current(native, tip, import)
    };
    check()?;
    pin(root, &statement, at, &epoch.keys, seat, key)?;
    record_conditional_vote(root, epoch, seat, key, &statement, check)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_tb1::common_role::{handover::restart::succession::Transition, promotion::Window};
    use libcrux_ml_dsa::ml_dsa_87::generate_key_pair;

    #[test]
    fn restart_and_branch_switch_find_the_same_transition_intent() {
        let dir = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let pairs = [1, 2, 3, 4].map(|n| generate_key_pair([n; 32]));
        let keys = pairs.each_ref().map(|p| p.verification_key.as_slice().try_into().unwrap());
        let at = Position { daa: 4, blue: 5, edge: 2 };
        let close = Position { daa: 9, blue: 11, edge: 6 };
        let s = Statement {
            transition: Transition { network: h(1), genesis: h(2), predecessor: h(3), generation: 2 },
            rules: h(4),
            parent_authority: h(5),
            parent_assignment: h(3),
            role_round: h(6),
            freeze: h(7),
            role_result: h(8),
            ranking: h(9),
            schedule: h(10),
            reservations: h(11),
            certification: Window { open: at, close },
        };
        let root = dir.path();
        assert!(pin(root, &s, at, &keys, 2, &pairs[0]).is_err());
        assert!(pin(root, &s, close, &keys, 2, &pairs[2]).is_err());
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
        pin(root, &s, at, &keys, 2, &pairs[2]).unwrap();
        let reopened = std::fs::canonicalize(root).unwrap();
        pin(&reopened, &s, at, &keys, 2, &pairs[2]).unwrap();
        for other in [
            Statement { ranking: h(20), ..s },
            Statement { parent_authority: h(21), ..s },
            Statement { reservations: h(22), ..s },
            Statement { rules: h(23), ..s },
        ] {
            assert!(pin(&reopened, &other, at, &keys, 2, &pairs[2]).is_err());
        }
        let path = reopened.join(format!("conditional-intent-{}", s.transition.key()));
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), s.id().as_byte_slice());
        std::fs::write(path, [1; 63]).unwrap();
        assert!(pin(&reopened, &s, at, &keys, 2, &pairs[2]).is_err());
    }
}
