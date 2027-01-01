//! Producer-side W12 Original routing only. The selected native packet,
//! fee quote and independent work draw are mandatory outside this reader.
use super::{Moe2AwardReference, OriginalTemplateRole, Transaction, local_original_template_role};
use crate::{
    Hash64,
    block::BlockTemplate,
    coinbase::{coinbase_payload_extra_data, palw_coinbase_marker},
    merkle::calc_hash_merkle_root,
    pow_layer0::is_palw_attempt_algo_id,
    subnets::SUBNETWORK_ID_NATIVE,
};

/// No Original means another producer path may own this candidate. Never
/// reinterpret a partial or mixed Original as an idle SCHEDULE opportunity.
pub fn requested(txs: &[Transaction]) -> Result<Option<Hash64>, &'static str> {
    use OriginalTemplateRole::*;
    if !txs.iter().any(|tx| local_original_template_role(tx) == Some(Original)) {
        return Ok(None);
    }
    let mut seen = [false; 4];
    for tx in txs {
        if tx.subnetwork_id == SUBNETWORK_ID_NATIVE && tx.payload.is_empty() {
            continue;
        }
        let index = match local_original_template_role(tx) {
            Some(Original) => 0,
            Some(Reference) => 1,
            Some(Producer) => 2,
            Some(Supplier) => 3,
            None => return Err("W12 Original conflicts with another carrier"),
        };
        if std::mem::replace(&mut seen[index], true) || !tx.id_is_current() {
            return Err("duplicate or stale W12 Original member");
        }
    }
    if !seen.into_iter().all(|v| v) {
        return Err("incomplete W12 Original group");
    }
    let reference = Moe2AwardReference::from_transactions(txs).map_err(|e| e.reason())?;
    if reference.claim == Hash64::default() {
        return Err("empty W12 Original Claim");
    }
    Ok(Some(reference.claim))
}

/// Check the actual unsigned body after projection retry. No marker
/// insertion is permitted here or after the pre-PoW input is captured.
pub fn check_pre_draw(template: &BlockTemplate) -> Result<(), &'static str> {
    let block = &template.block;
    let Some((coinbase, rest)) = block.transactions.split_first() else { return Err("missing candidate coinbase") };
    let Some(claim) = requested(rest)? else { return Ok(()) };
    if !coinbase.is_coinbase()
        || !coinbase.id_is_current()
        || !is_palw_attempt_algo_id(block.header.pow_algo_id)
        || !block.header.palw_commitment.is_empty()
        || block.header.version != crate::header::GC2_HEADER_VERSION
        || block.header.gc2_extension.security_parent != template.selected_parent_hash
        || template.miner_data.extra_data.as_slice() != claim.as_byte_slice()
        || coinbase_payload_extra_data(&coinbase.payload).and_then(palw_coinbase_marker) != Some(claim.as_bytes())
        || block.header.hash_merkle_root != calc_hash_merkle_root(block.transactions.iter())
    {
        return Err("W12 Original lacks its exact pre-draw Claim marker or selected body");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        block::MutableBlock,
        coinbase::{COINBASE_PAYLOAD_FIXED_PREFIX_LEN, MinerData},
        header::{GC2_HEADER_VERSION, Header},
        mldsa87_primitives::p2pkh_mldsa87_spk,
        pow_layer0::{POW_ALGO_ID_HEARTBEAT_V1, POW_ALGO_ID_PALW_COMMITTED_V2, POW_ALGO_ID_PALW_EXEC_V3},
        subnets::{SUBNETWORK_ID_COINBASE, SUBNETWORK_ID_PALW_LIFECYCLE},
    };

    // Only exercise the local pre-draw binding. These frames cannot
    // stand in for a funded packet, a valid work draw or an admission.
    fn candidate() -> BlockTemplate {
        let h = Hash64::from_u64_word;
        let claim = h(1);
        let reference = Moe2AwardReference { claim, attempt: [2; 32], close: h(3), slot: 0, reservation: h(4) };
        let mut bytes = vec![0; COINBASE_PAYLOAD_FIXED_PREFIX_LEN];
        bytes.extend_from_slice(claim.as_byte_slice());
        let lifecycle = |payload| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
        let txs = vec![
            Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_COINBASE, 0, bytes),
            lifecycle(super::super::TAG.to_vec()),
            lifecycle(reference.encode().to_vec()),
            lifecycle(super::super::PRODUCER_TAG.to_vec()),
            lifecycle(super::super::FUNDED_TAG.to_vec()),
            Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]),
        ];
        let mut header = Header::from_precomputed_hash(Hash64::default(), vec![h(5)]);
        header.version = GC2_HEADER_VERSION;
        header.gc2_extension.security_parent = h(5);
        header.hash_merkle_root = calc_hash_merkle_root(txs.iter());
        header.pow_algo_id = POW_ALGO_ID_PALW_COMMITTED_V2;
        let miner = MinerData::new(p2pkh_mldsa87_spk(&[9; 64]), claim.as_bytes().to_vec());
        BlockTemplate::new(MutableBlock::new(header, txs), miner, false, vec![], 0, 10, h(5), vec![], vec![], vec![])
    }

    #[test]
    fn w12_attempt_needs_one_indivisible_group_or_no_original() {
        let mut t = candidate();
        let rest = &mut t.block.transactions;
        assert_eq!(requested(&rest[1..]).unwrap(), Some(Hash64::from_u64_word(1)));
        assert_eq!(requested(&rest[2..]).unwrap(), None);
        for i in 1..=4 {
            rest.push(rest[i].clone());
            assert!(requested(&rest[1..]).is_err());
            rest.pop();
            if i > 1 {
                let row = rest.remove(i);
                assert!(requested(&rest[1..]).is_err());
                rest.insert(i, row);
            }
        }
        rest[2].payload[8] ^= 1;
        assert!(requested(&rest[1..]).is_err());
        rest[2].finalize();
        assert!(check_pre_draw(&t).is_err());
    }

    #[test]
    fn w12_attempt_rechecks_coinbase_body_and_parent_before_the_draw() {
        let mut t = candidate();
        check_pre_draw(&t).unwrap();
        t.block.header.pow_algo_id = POW_ALGO_ID_HEARTBEAT_V1;
        assert!(check_pre_draw(&t).is_err());
        t.block.header.pow_algo_id = POW_ALGO_ID_PALW_EXEC_V3;
        check_pre_draw(&t).unwrap();
        t.block.header.palw_commitment.push(1);
        assert!(check_pre_draw(&t).is_err());
        t.block.header.palw_commitment.clear();
        t.selected_parent_hash = Hash64::from_u64_word(8);
        assert!(check_pre_draw(&t).is_err());
        let mut t = candidate();
        t.block.transactions[1].payload.push(1);
        t.block.transactions[1].finalize();
        assert!(check_pre_draw(&t).is_err());
        let mut t = candidate();
        t.block.transactions[0].payload.pop();
        t.block.transactions[0].finalize();
        t.block.header.hash_merkle_root = calc_hash_merkle_root(t.block.transactions.iter());
        assert!(check_pre_draw(&t).is_err());
        let mut t = candidate();
        t.miner_data.extra_data.clear();
        assert!(check_pre_draw(&t).is_err());
    }
}
