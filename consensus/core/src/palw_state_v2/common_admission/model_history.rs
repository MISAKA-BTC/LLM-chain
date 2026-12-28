//! Cross-check selected model control rows while restoring the autonomous profile.
//! No voter, signature service or current roster is required to reopen a decision.
use super::*;
use std::io::{self, Error, ErrorKind};

type SafetyHead = (Hash64, u64, u64);

fn inconsistent() -> Error {
    Error::new(ErrorKind::InvalidData, "inconsistent selected MAD2 model control history")
}

impl PalwChainStateV2 {
    // Historical profiles can release one stop at a time. A release consumes
    // one sequence number and one active stop, so the difference stays even.
    pub(super) fn selected_safety_head(&self, model: Hash64) -> io::Result<Option<SafetyHead>> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(b's', &model.as_bytes())))) else {
            return Ok(None);
        };
        let head @ (_, sequence, count) = borsh::from_slice::<SafetyHead>(raw)?;
        if sequence == 0 || count > sequence || (sequence - count) % 2 != 0 {
            return Err(inconsistent());
        }
        Ok(Some(head))
    }

    pub(super) fn check_autonomous_model_history(&self, active: bool) -> io::Result<()> {
        let Some(route) = &self.kernel_route else { return Ok(()) };
        // Fresh autonomous chains permit stops only. Count by owner, including
        // owners whose head was lost. Do not scan these ranges on mining reads.
        let mut remaining = std::collections::BTreeMap::new();
        for ((_, k), raw) in route.aux.range((TABLE, vec![b's'])..(TABLE, vec![b'u'])) {
            if !active || k.len() != 65 {
                return Err(inconsistent());
            }
            if k[0] == b's' {
                let model = Hash64::from_bytes(k[1..].try_into().map_err(|_| inconsistent())?);
                let (last, sequence, count) = self.selected_safety_head(model)?.ok_or_else(inconsistent)?;
                if self.class(&model).is_none() || sequence != count
                    || route.aux_row::<(Hash64, bool)>(TABLE, &key(b't', &last.as_bytes())) != Some((model, true))
                {
                    return Err(inconsistent());
                }
                remaining.insert(model, count);
            } else {
                let (owner, live) = borsh::from_slice::<(Hash64, bool)>(raw)?;
                let count = remaining.get_mut(&owner).ok_or_else(inconsistent)?;
                if !live || *count == 0 {
                    return Err(inconsistent());
                }
                *count -= 1;
            }
        }
        if remaining.values().any(|count| *count != 0) {
            return Err(inconsistent());
        }

        // The historical pointer stays on the last registration when a
        // conflict unlinks it. Never resurrect that registration by losing
        // the explicit (possibly empty) live pointer at checkpoint import.
        for ((_, k), raw) in route.aux.range((TABLE, vec![b'v'])..(TABLE, vec![b'w'])) {
            if !active || k.len() != 65 {
                return Err(inconsistent());
            }
            let model = Hash64::from_bytes(k[1..].try_into().map_err(|_| inconsistent())?);
            let registered = borsh::from_slice::<Hash64>(raw)?;
            let live: Option<Hash64> = self.admission_index(LIVE_HEAD, model).ok_or_else(inconsistent)?;
            let vote = self.checked_registration(model, registered)?;
            let held = self.common_admission_conflict(vote.anchor).is_some();
            if held == (live == Some(registered)) {
                return Err(inconsistent());
            }
            if let Some(prior) = live.filter(|block| *block != registered) {
                let previous = self.checked_registration(model, prior)?;
                if previous.proposal.generation >= vote.proposal.generation || self.common_admission_conflict(previous.anchor).is_some() {
                    return Err(inconsistent());
                }
            }
        }
        for ((table, k), _) in route.aux.range((TABLE, LIVE_HEAD.to_vec())..) {
            if *table != TABLE || !k.starts_with(LIVE_HEAD) {
                break;
            }
            let model = k[LIVE_HEAD.len()..].try_into().map_err(|_| inconsistent())?;
            if !route.aux.contains_key(&(TABLE, key(b'v', &model))) {
                return Err(inconsistent());
            }
        }
        Ok(())
    }

    fn checked_registration(&self, model: Hash64, block: Hash64) -> io::Result<AdmissionDecision> {
        let vote = self.common_admission_decision(block).ok_or_else(inconsistent)?;
        let p = vote.proposal;
        let route = self.kernel_route.as_ref().ok_or_else(inconsistent)?;
        if !vote.yes || p.model != model || p.generation == 0
            || self.class(&model).is_none_or(|class| class.artifact_root != p.artifact_root)
            || self.admission_index::<Hash64>(FIRST_DECISION, vote.anchor) != Some(block)
            || route.aux_row::<Hash64>(TABLE, &key(b'l', &p.proposal_id.as_bytes())) != Some(vote.anchor)
        {
            return Err(inconsistent());
        }
        Ok(vote)
    }
}
