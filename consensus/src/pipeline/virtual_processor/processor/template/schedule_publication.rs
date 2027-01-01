//! Funded W12 Original or optional certificate on the ordinary producer's private pre-draw copy.
//! Never put this on a shared template: heartbeat, award and EXEC adaptations
//! each own their miner data and may use a different authority.
use super::VirtualStateProcessor;
use kaspa_consensus_core::{
    block::BlockTemplate,
    coinbase::{MinerData, coinbase_payload_extra_data, palw_coinbase_marker},
    merkle::calc_hash_merkle_root,
    palw_exec_v2_anchor::palw_exec_v2_anchor_split,
    pow_layer0::is_palw_attempt_algo_id,
    subnets::SUBNETWORK_ID_NATIVE,
    tx::Transaction,
};

fn free_body(algo: u8, commitment: &[u8], extra: &[u8], rest: &[Transaction]) -> bool {
    is_palw_attempt_algo_id(algo)
        && commitment.is_empty()
        && extra.is_empty()
        && rest.iter().all(|tx| tx.subnetwork_id == SUBNETWORK_ID_NATIVE && tx.payload.is_empty())
}

fn idle_extra(extra: &[u8], active: bool) -> bool {
    extra.is_empty() || (active && matches!(palw_exec_v2_anchor_split(extra), Ok(([], Some(_)))))
}

// Keep the payout, subsidy, script and authenticated anchor byte-exact.
// A malformed result must leave the original body available for a draw.
fn with_marker(payload: &[u8], marker: &[u8; 64], active: bool) -> Option<Vec<u8>> {
    let extra = coinbase_payload_extra_data(payload)?;
    if !idle_extra(extra, active) {
        return None;
    }
    let mut next = Vec::with_capacity(payload.len().checked_add(marker.len())?);
    next.extend_from_slice(&payload[..payload.len() - extra.len()]);
    next.extend_from_slice(marker);
    next.extend_from_slice(extra);
    let rendered = coinbase_payload_extra_data(&next)?;
    if palw_coinbase_marker(rendered).as_ref() != Some(marker)
        || (active && !palw_exec_v2_anchor_split(rendered).is_ok_and(|(prefix, _)| prefix == marker))
    {
        return None;
    }
    Some(next)
}

impl VirtualStateProcessor {
    pub(crate) fn prepare_schedule_attempt_v1(
        &self, template: &mut BlockTemplate, warm: &crate::model::stores::virtual_state::VirtualState, current: impl FnOnce() -> bool,
    ) {
        let header = &template.block.header;
        let Some(policy) = self.exec_schedule_policy_at(header.daa_score) else { return };
        let Some((coinbase, rest)) = template.block.transactions.split_first() else { return };
        let active = self.palw_exec_v2_active_at(header.daa_score);
        if !coinbase.is_coinbase()
            || !is_palw_attempt_algo_id(header.pow_algo_id)
            || !header.palw_commitment.is_empty()
            || !template.miner_data.extra_data.is_empty()
            || !coinbase_payload_extra_data(&coinbase.payload).is_some_and(|extra| idle_extra(extra, active))
        {
            return;
        }
        let params = &self.native_redemption_params_v33;
        let marker = if free_body(header.pow_algo_id, &header.palw_commitment, &template.miner_data.extra_data, rest) {
            self.schedule_certificate_template_marker(template, warm, &policy, Default::default())
        } else {
            use kaspa_consensus_core::palw_tb1::qf1_original_carrier::template_packet::attempt;
            if !params.palw_tb1_carriage.is_some_and(|r| r.per_edge())
                || params.palw_fast_final600_at(header.daa_score).is_none()
                || params.isolated_gc2_profile_at(header.daa_score).is_none()
                || header.version != kaspa_consensus_core::header::GC2_HEADER_VERSION
                || header.gc2_extension.security_parent != template.selected_parent_hash
            {
                return;
            }
            let Ok(Some(claim)) = attempt::requested(rest) else { return };
            self.checked_tb1_original_marker(template, true).map(|marker| marker.filter(|m| *m == claim.as_bytes()))
        };
        let marker = match marker {
            Ok(Some(marker)) => marker,
            Ok(None) => return,
            Err(reason) => {
                kaspa_core::debug!("Pre-draw marker deferred on PALW attempt at {}: {reason}", template.selected_parent_hash);
                return;
            }
        };
        let miner = MinerData::new(template.miner_data.script_public_key.clone(), marker.to_vec());
        if template.reserve_coinbase_change_v2(&miner).is_err() {
            return;
        }
        let coinbase = &mut template.block.transactions[0];
        let Some(payload) = with_marker(&coinbase.payload, &marker, active) else { return };
        if self.coinbase_manager.check_payload_len_at(&payload, active).is_err() || !current() {
            return;
        }

        // No fallible operations after replacing the payload. The ordinary
        // work draw and signed projection still cover the complete body.
        template.miner_data = miner;
        coinbase.payload = payload;
        coinbase.finalize();
        template.block.header.hash_merkle_root = calc_hash_merkle_root(template.block.transactions.iter());
        template.block.header.finalize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        Hash64,
        coinbase::COINBASE_PAYLOAD_FIXED_PREFIX_LEN,
        palw_exec_v2_anchor::PalwExecV2AnchorV1,
        pow_layer0::{POW_ALGO_ID_PALW_COMMITTED_V2, POW_ALGO_ID_PALW_EXEC_V3, POW_ALGO_ID_PALW_ROUND_V1},
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    };

    fn payload() -> Vec<u8> {
        let mut bytes = vec![7; COINBASE_PAYLOAD_FIXED_PREFIX_LEN];
        *bytes.last_mut().unwrap() = 3;
        bytes.extend([1, 2, 3]);
        bytes
    }

    #[test]
    fn marker_keeps_subsidy_script_and_exact_anchor() {
        let mut original = payload();
        let trailer = PalwExecV2AnchorV1 { heads: vec![Hash64::from_u64_word(1)], count: 1, root: Hash64::from_u64_word(2) }.trailer();
        original.extend_from_slice(&trailer);
        assert!(with_marker(&original, &[4; 64], false).is_none());
        let next = with_marker(&original, &[4; 64], true).unwrap();
        assert!(next.starts_with(&payload()));
        assert!(next.ends_with(&trailer));
        assert_eq!(palw_coinbase_marker(coinbase_payload_extra_data(&next).unwrap()), Some([4; 64]));
        assert!(with_marker(&next, &[5; 64], true).is_none());
    }

    #[test]
    fn no_trailer_or_malformed_or_occupied_data() {
        let mut p = payload();
        assert_eq!(with_marker(&p, &[9; 64], false).unwrap(), [p.clone(), vec![9; 64]].concat());
        assert!(with_marker(&p[..p.len() - 1], &[9; 64], true).is_none());
        p.push(17);
        assert!(with_marker(&p, &[9; 64], true).is_none());
    }

    #[test]
    fn only_unmarked_unsigned_attempts_with_ordinary_transfers() {
        let mut tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
        let algo = POW_ALGO_ID_PALW_EXEC_V3;
        assert!(free_body(algo, &[], &[], std::slice::from_ref(&tx)));
        assert!(free_body(POW_ALGO_ID_PALW_COMMITTED_V2, &[], &[], &[]));
        assert!(!free_body(POW_ALGO_ID_PALW_ROUND_V1, &[], &[], &[]));
        assert!(!free_body(algo, &[1], &[], &[]));
        assert!(!free_body(algo, &[], &[1], &[]));
        tx.payload.push(1);
        assert!(!free_body(algo, &[], &[], std::slice::from_ref(&tx)));
        tx.payload.clear();
        tx.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
        assert!(!free_body(algo, &[], &[], &[tx]));
    }
}
