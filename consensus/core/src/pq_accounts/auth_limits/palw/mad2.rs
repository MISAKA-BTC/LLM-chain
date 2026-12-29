//! Static framing only. Use the actual fixed-size contracts. The roster,
//! threshold, ordering and assignment are checked by the original verifiers.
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

fn rows(bytes: &[u8], roster: Option<usize>) -> io::Result<Usage> {
    let w = Witness::decode(bytes).ok_or_else(invalid)?;
    let members = w.keys.len() / KEY;
    let signatures = w.quorum.get(65..).ok_or_else(invalid)?.chunks_exact(4 + SIG);
    if roster.is_some_and(|n| n != members) || signatures.len() > members || !signatures.remainder().is_empty() {
        return Err(invalid());
    }
    // A member statement and an assembled ballot both pay for the
    // physical rows checked here. A cached signature gets no exemption.
    seats(signatures.len())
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
            return rows(bytes, None);
        }
        authority::BOND_CONSENT_TAG => {
            let records = bytes.chunks_exact(64 + 4 + KEY * 2 + SIG);
            if !records.remainder().is_empty() {
                return Err(invalid());
            }
            return seats(records.len());
        }
        ballot::TAG | admission::QUORUM_TAG | admission::MEMBER_TAG => return rows(bytes, None),
        admission::COMMIT_TAG if bytes.len() == 128 => {}
        admission::SETTLED_TAG if bytes.len() == 68 => {}
        admission::EVIDENCE_TAG => {
            let n = count(&mut bytes, u32::from_be_bytes)?;
            let yes = take(&mut bytes, n)?;
            return rows(yes, None)?.add_checked(rows(bytes, None)?);
        }
        service::TAG => {
            take(&mut bytes, 64 + 8)?;
            let n = collection(&mut bytes, 64)?;
            if !(1..=service::MAX_SEATS).contains(&n) {
                return Err(invalid());
            }
            return rows(bytes, Some(n));
        }
        control::TAG | control::SCOPED_TAG => {
            control::Control::deserialize(&mut bytes).map_err(|_| invalid())?;
            if tag == control::SCOPED_TAG {
                take(&mut bytes, 128)?;
            }
            return rows(bytes, None);
        }
        review::TAG => {
            review::Terms::deserialize(&mut bytes).map_err(|_| invalid())?;
            return rows(bytes, None);
        }
        retirement::TAG => {
            retirement::Ballot::deserialize(&mut bytes).map_err(|_| invalid())?;
            return rows(bytes, None);
        }
        crate::palw_model_pause_v1::carrier::TAG => {
            let op = Burn::deserialize(&mut bytes).map_err(|_| invalid())?;
            match op.intent.action {
                ModelPauseActionV1::Pause if bytes.is_empty() => {}
                ModelPauseActionV1::Resume if bytes.len() == SIG => return seats(1),
                ModelPauseActionV1::Resume => return rows(bytes, None),
                _ => return Err(invalid()),
            }
        }
        _ => return Err(invalid()),
    }
    Ok(Usage::default())
}
