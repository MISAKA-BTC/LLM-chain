//! Static framing only. The selected verifier must still authenticate
//! the electorate, vote domain, signatures and assignment.
use super::{KEY, SIG, Usage, collection, count, invalid, io, seats, take};
use crate::{
    palw_model_pause_v1::{ModelPauseActionV1, carrier::Control as Burn},
    palw_tb1::{
        mad2_admission::{self as admission, control, retirement, review, service},
        mad2_authority as authority, mad2_proposal as proposal, mad2_rotation as rotation,
        mad2_quorum::{self as ballot, Witness},
    },
};
use borsh::BorshDeserialize;

enum Statement {
    Member,
    Quorum,
    Opposing(bool),
}

fn rows(bytes: &[u8], roster: Option<usize>, statement: Statement) -> io::Result<(Usage, Witness<'_>)> {
    let w = Witness::decode(bytes).ok_or_else(invalid)?;
    let members = w.keys.len() / KEY;
    let (&decision, raw) = w.quorum.get(64..).and_then(|body| body.split_first()).ok_or_else(invalid)?;
    let signatures = raw.chunks_exact(4 + SIG);
    let n = signatures.len();
    if roster.is_some_and(|count| count != members) || decision > 1 || n > members || !signatures.remainder().is_empty() {
        return Err(invalid());
    }
    // Match frozen_ballot and evidence_signers before any signature checks.
    // A single member statement is admissible evidence, never a quorum.
    let quorum = ballot::strict_two_thirds(n as u128, members as u128);
    let allowed = match statement {
        Statement::Member => n == 1,
        Statement::Quorum => quorum,
        Statement::Opposing(yes) => decision == u8::from(yes) && (n == 1 || quorum),
    };
    if !allowed {
        return Err(invalid());
    }
    let cost = seats(n)?;
    let mut previous = None;
    for slot in w.slots() {
        if slot as usize >= members || previous.is_some_and(|prior| prior >= slot) {
            return Err(invalid());
        }
        previous = Some(slot);
    }
    Ok((cost, w))
}

fn quorum(bytes: &[u8], roster: Option<usize>) -> io::Result<Usage> {
    Ok(rows(bytes, roster, Statement::Quorum)?.0)
}

// Bootstrap and rotation carry the same successor assignment. This is a
// roster, not a set of authorizations. Its bond consents travel separately.
fn assignment(mut bytes: &[u8]) -> io::Result<()> {
    take(&mut bytes, 64 + 8 + 8)?;
    let f = count(&mut bytes, u32::from_be_bytes)?;
    if f == 0 || f.checked_mul(3).and_then(|x| x.checked_add(1)).and_then(|n| n.checked_mul(KEY)) != Some(bytes.len()) {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn price(tag: &[u8; 8], mut bytes: &[u8]) -> io::Result<Usage> {
    if let Some(cost) = super::registration::disclosure(tag, bytes)? {
        return Ok(cost);
    }
    match tag {
        proposal::TAG => {
            borsh::from_slice::<proposal::Proposal>(bytes).map_err(|_| invalid())?;
        }
        admission::PROPOSAL_TAG => {
            borsh::from_slice::<admission::AdmissionProposal>(bytes).map_err(|_| invalid())?;
        }
        authority::TAG => {
            take(&mut bytes, 64 + 4 * KEY + 11 * 8)?;
            assignment(bytes)?;
        }
        rotation::TAG => {
            rotation::Terms::deserialize(&mut bytes).map_err(|_| invalid())?;
            let n = count(&mut bytes, u32::from_le_bytes)?;
            assignment(take(&mut bytes, n)?)?;
            // Only the outgoing committee votes. Its width can differ
            // from the incoming assignment and is in the ballot itself.
            return quorum(bytes, None);
        }
        authority::BOND_CONSENT_TAG => {
            // fund_terms requires one independent bond per successor
            // seat. Bound the scan before checking the small set of pairs.
            const POINT: usize = 64 + 4;
            let records = bytes.chunks_exact(POINT + KEY * 2 + SIG);
            let count = records.len();
            if !records.remainder().is_empty() || count < 4 || (count - 1) % 3 != 0 {
                return Err(invalid());
            }
            let cost = seats(count)?;
            for (index, row) in records.clone().enumerate() {
                if records.clone().take(index).any(|prior| prior[..POINT] == row[..POINT]) {
                    return Err(invalid());
                }
            }
            return Ok(cost);
        }
        ballot::TAG | admission::QUORUM_TAG => return quorum(bytes, None),
        admission::MEMBER_TAG => return Ok(rows(bytes, None, Statement::Member)?.0),
        admission::COMMIT_TAG if bytes.len() == 128 => {}
        admission::SETTLED_TAG if bytes.len() == 68 => {}
        admission::EVIDENCE_TAG => {
            let n = count(&mut bytes, u32::from_be_bytes)?;
            let yes = take(&mut bytes, n)?;
            // The same slot may appear on both sides. Each signature is
            // charged, under one transaction ceiling with the input scripts.
            let (positive, left) = rows(yes, None, Statement::Opposing(true))?;
            let (negative, right) = rows(bytes, None, Statement::Opposing(false))?;
            let combined = positive.add_checked(negative)?;
            if !combined.fits(super::TX_MAX)
                || left.epoch != right.epoch
                || left.keys != right.keys
                || left.quorum[..64] != right.quorum[..64]
            {
                return Err(invalid());
            }
            return Ok(combined);
        }
        service::TAG => {
            take(&mut bytes, 64 + 8)?;
            let n = collection(&mut bytes, 64)?;
            if !(1..=service::MAX_SEATS).contains(&n) {
                return Err(invalid());
            }
            return quorum(bytes, Some(n));
        }
        control::TAG | control::SCOPED_TAG => {
            control::Control::deserialize(&mut bytes).map_err(|_| invalid())?;
            if tag == control::SCOPED_TAG {
                take(&mut bytes, 128)?;
            }
            return quorum(bytes, None);
        }
        review::TAG => {
            review::Terms::deserialize(&mut bytes).map_err(|_| invalid())?;
            return quorum(bytes, None);
        }
        retirement::TAG => {
            retirement::Ballot::deserialize(&mut bytes).map_err(|_| invalid())?;
            return quorum(bytes, None);
        }
        crate::palw_model_pause_v1::carrier::TAG => {
            let op = Burn::deserialize(&mut bytes).map_err(|_| invalid())?;
            match op.intent.action {
                ModelPauseActionV1::Pause if bytes.is_empty() => {}
                ModelPauseActionV1::Resume if bytes.len() == SIG => return seats(1),
                ModelPauseActionV1::Resume => return quorum(bytes, None),
                _ => return Err(invalid()),
            }
        }
        _ => return Err(invalid()),
    }
    Ok(Usage::default())
}
