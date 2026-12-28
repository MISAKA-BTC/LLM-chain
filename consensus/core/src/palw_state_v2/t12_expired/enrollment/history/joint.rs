//! Reopen the actual Joint transaction and both signed histories. An
//! imported pair of masks or an unconfirmed coinbase is never sufficient.
use super::*;
use crate::{
    block::Block,
    coinbase::{coinbase_payload_extra_data, palw_coinbase_marker},
    palw_tb1::{
        common_role::handover::generation::receipt,
        qualification::QualifiedExecPanel,
        vss_public::successor_ready::{COMMON_JOINT_TAG, CommonVssEpoch, JointReadyReceipt},
    },
};

fn transaction(block: &Block, assignment: Hash64, marker: Hash64) -> io::Result<usize> {
    let committed = block
        .transactions
        .first()
        .filter(|tx| tx.is_coinbase() && tx.id_is_current())
        .and_then(|tx| coinbase_payload_extra_data(&tx.payload))
        .and_then(palw_coinbase_marker);
    let mut controls = block.transactions.iter().enumerate().filter(|(_, tx)| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE);
    let (index, tx) = controls.next().ok_or_else(invalid)?;
    if committed != Some(marker.as_bytes())
        || controls.next().is_some()
        || tx.inputs.is_empty()
        || !tx.id_is_current()
        || tx.payload.strip_prefix(COMMON_JOINT_TAG) != Some(assignment.as_byte_slice())
    {
        return Err(invalid());
    }
    Ok(index)
}

// Both the prospective template and the retained paid pair must resolve
// the same signed evidence, purpose ordering and original close deadlines.
pub(super) fn reconstruct(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    parent: Hash64,
    epoch: &CommonVssEpoch,
    draft: &Draft,
    header: &crate::header::Header,
    before: Option<Hash64>,
) -> io::Result<Option<(JointReadyReceipt, Hash64)>> {
    if !header.direct_parents().contains(&parent) || !epoch.authenticated_at(native, parent)? {
        return Err(invalid());
    }
    let [exec, panel, _] = &epoch.plan.rounds;
    if header.daa_score < draft.enrollment_end
        || header.daa_score >= exec.release_from_daa
        || header.blue_score <= exec.vss_and_freeze_blue[4].max(panel.vss_and_freeze_blue[4])
        || header.blue_score.checked_add(2).is_none_or(|n| n > exec.vss_and_freeze_blue[5])
    {
        return Ok(None);
    }
    // Native transcript queries must not be nested in a state callback.
    let Some(actual) = crate::palw_tb1::vss_public::successor_ready::common_joint_ready_for_header(native, epoch, parent, header)?
    else {
        return Ok(None);
    };
    let id = epoch.assignment;
    let marker = initial::at(native, tip, parent, |s| {
        let p = s.last_point().ok_or_else(invalid)?;
        if p.blue_score >= header.blue_score
            || p.daa_score > header.daa_score
            || before.is_some_and(|r| root(s, params) != r)
            || s.tb1_common_joint_ready(id)?.is_some()
            || s.common_prepared_row(header.hash)?.is_some()
            || s.tb1_generation_decision(id)?.is_some()
            || s.tb1_cohort_authority(id)? != epoch.authority_id
        {
            return Err(invalid());
        }
        receipt::check_paid(params, s, epoch, header.blue_score, header.daa_score)?;
        let pair = QualifiedExecPanel::from_common_ready(s, epoch, &actual)?;
        Ok(Hash64::from_bytes(pair.commitment()))
    })?;
    Ok(Some((actual, marker)))
}

pub(super) fn accepted(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    epoch: &CommonVssEpoch,
    ready: &JointReadyReceipt,
    marker: Hash64,
    draft: &Draft,
) -> io::Result<()> {
    let id = epoch.assignment;
    let (parent, before, after, header) = included(native, tip, ready.block, |block| {
        let index = transaction(block, id, marker)?;
        Ok((index, block.header.clone()))
    })?;
    if parent != ready.parent {
        return Err(invalid());
    }
    let (actual, expected) = reconstruct(native, params, tip, parent, epoch, draft, &header, Some(before))?.ok_or_else(invalid)?;
    if expected != marker || borsh::to_vec(&actual)? != borsh::to_vec(ready)? {
        return Err(invalid());
    }
    initial::at(native, tip, ready.block, |s| {
        let point = s.last_point().ok_or_else(invalid)?;
        let retained = s.tb1_common_joint_ready(id)?.ok_or_else(invalid)?;
        if point.blue_score != header.blue_score
            || point.daa_score != header.daa_score
            || root(s, params) != after
            || borsh::to_vec(&actual)? != borsh::to_vec(&retained)?
            || s.common_prepared_row(ready.block)? != Some([id, epoch.round_ref(RecoveryPurpose::Role), marker])
        {
            return Err(invalid());
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{coinbase::COINBASE_PAYLOAD_FIXED_PREFIX_LEN, header::Header, subnets::SUBNETWORK_ID_COINBASE, tx::TransactionInput};

    #[test]
    fn preparation_needs_the_exact_coinbase_and_one_funded_control() {
        let h = Hash64::from_u64_word;
        let marker = h(61);
        let assignment = h(42);
        let cb = Transaction::new(
            TX_VERSION,
            vec![],
            vec![],
            0,
            SUBNETWORK_ID_COINBASE.clone(),
            0,
            [vec![0u8; COINBASE_PAYLOAD_FIXED_PREFIX_LEN], marker.as_byte_slice().to_vec()].concat(),
        );
        let input = TransactionInput::new(TransactionOutpoint::new(h(70), 0), vec![1], MAX_TX_IN_SEQUENCE_NUM, 1);
        let mut control = Transaction::new(
            TX_VERSION,
            vec![input],
            vec![],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
            0,
            [COMMON_JOINT_TAG.as_slice(), assignment.as_byte_slice()].concat(),
        );
        let make = |txs| Block::new(Header::from_precomputed_hash(h(73), vec![h(72)]), txs);
        let valid = make(vec![cb.clone(), control.clone()]);
        assert_eq!(transaction(&valid, assignment, marker).unwrap(), 1);
        assert!(transaction(&valid, h(1), marker).is_err());
        assert!(transaction(&valid, assignment, h(2)).is_err());
        assert!(transaction(&make(vec![cb.clone(), control.clone(), control.clone()]), assignment, marker).is_err());
        control.inputs.clear();
        control.finalize();
        assert!(transaction(&make(vec![cb, control]), assignment, marker).is_err());
    }
}
