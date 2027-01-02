//! Keep the corrected unsigned candidate across ordinary losing draws.
//! This owns one existing BlockTemplate allocation; it stores no execution
//! material or own-work signature. Normal admission still checks every new signed pass.
use kaspa_consensus_core::{
    block::{BlockTemplate, PalwTemplateProjectionBudgetV1},
    hashing::{HasherExtensions, header::pre_pow_hash_64, tx::hash as transaction_hash},
    palw_attempt_v2::PALW_TICKET_NONCE_BUCKET_LOG2,
};
use kaspa_hashes::{Hash64, HasherBase};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scope {
    parent: Hash64,
    daa: u64,
    blue: u64,
}

impl Scope {
    fn of(template: &BlockTemplate) -> Self {
        Self { parent: template.selected_parent_hash, daa: template.block.header.daa_score, blue: template.block.header.blue_score }
    }
}

/// Capture the ordinary fresh input before any projection rewrites roots or
/// coinbase. Compare future fresh inputs to this value, never to corrected roots.
/// The streaming full transaction hash includes signatures and Mass, not just IDs.
fn original_context(template: &BlockTemplate) -> Hash64 {
    let mut h = kaspa_hashes::BlockPrePowHash64::new();
    h.update(b"MISAKA/local/producer-projection-context/v1");
    h.update(pre_pow_hash_64(&template.block.header));
    h.update(template.selected_parent_hash);
    h.write_len(template.block.transactions.len());
    for transaction in &template.block.transactions {
        h.update(transaction_hash(transaction));
    }
    h.update(template.miner_data.script_public_key.version.to_le_bytes());
    h.write_var_bytes(template.miner_data.script_public_key.script());
    h.write_var_bytes(&template.miner_data.extra_data);
    h.finalize()
}

#[derive(Default)]
pub(super) struct ProjectionRetryV1 {
    scope: Option<Scope>,
    original_context: Option<Hash64>,
    pending: Option<BlockTemplate>,
    pub(super) budget: PalwTemplateProjectionBudgetV1,
}

impl ProjectionRetryV1 {
    pub(super) fn select(&mut self, fresh: BlockTemplate) -> Result<BlockTemplate, String> {
        let scope = Scope::of(&fresh);
        if self.scope != Some(scope) {
            // Only a different accepted view opens a new ordinary allowance.
            self.pending = None;
            self.original_context = None;
            self.scope = Some(scope);
            self.budget = PalwTemplateProjectionBudgetV1::default();
        }
        if !self.budget.has_signed_pass_v1() {
            return Err("producer full projection allowance exhausted for this parent/clock; awaiting a new scope".into());
        }
        let context = original_context(&fresh);
        if self.original_context != Some(context) {
            // A changed source, exact signed body or DAG input discards the old
            // candidate but cannot renew this parent/clock's remaining work.
            self.pending = None;
            self.original_context = Some(context);
        }
        Ok(self.pending.take().unwrap_or(fresh))
    }

    pub(super) fn hold_unsigned(&mut self, mut template: BlockTemplate) -> Result<(), String> {
        if self.scope != Some(Scope::of(&template)) || self.original_context.is_none() {
            return Err("projected candidate changed its original parent/clock".into());
        }
        template.block.header.palw_commitment.clear();
        template.block.header.nonce = 0;
        template.block.header.finalize();
        self.pending = Some(template);
        Ok(())
    }
}

// Local scheduling only. Keep a small recent set so switching A -> B -> A
// does not replay A's first inference. No job, body or signing authority is
// cached. Eviction or process restart can forget a cursor, never a budget.
const RECENT_TEMPLATES: usize = 64;
const BUCKET_COUNT: u64 = 1u64 << (64 - PALW_TICKET_NONCE_BUCKET_LOG2);

#[derive(Default)]
pub(super) struct DrawCursors {
    recent: std::collections::VecDeque<(Hash64, u64)>,
}

impl DrawCursors {
    pub(super) fn next_bucket(&mut self, pre_pow: Hash64) -> u64 {
        let bucket = match self.recent.iter().position(|(key, _)| *key == pre_pow) {
            Some(i) => self.recent.remove(i).expect("position in recent templates").1,
            None => {
                if self.recent.len() == RECENT_TEMPLATES {
                    self.recent.pop_back();
                }
                0
            }
        };
        // Match the prior walk at the end of the representable nonce space.
        self.recent.push_front((pre_pow, (bucket + 1) % BUCKET_COUNT));
        bucket
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{block::MutableBlock, coinbase::MinerData, header::Header, palw_state_v2::PalwOrderedReplayLimitsV1};

    fn template(root: u64, parent: u64, daa: u64, blue: u64, source: u8) -> BlockTemplate {
        // A local cache/cursor fixture; these header-only values are never
        // submitted, admitted, or evidence of valid own work.
        let parent = Hash64::from_u64_word(parent);
        let mut header = Header::from_precomputed_hash(Hash64::default(), vec![parent]);
        header.utxo_commitment = Hash64::from_u64_word(root);
        header.daa_score = daa;
        header.blue_score = blue;
        header.finalize();
        let miner = MinerData::new(kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&[1; 64]), vec![source]);
        BlockTemplate::new(
            MutableBlock::from_header(header),
            miner,
            false,
            Vec::new(),
            0,
            10,
            parent,
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    #[test]
    fn revisiting_a_template_resumes_even_when_time_or_nonce_changed() {
        let mut cursor = DrawCursors::default();
        let mut a = template(10, 1, 11, 12, 1);
        let b = template(20, 1, 11, 12, 1);
        let key = |t: &BlockTemplate| pre_pow_hash_64(&t.block.header);
        assert_ne!(key(&a), key(&b));
        for n in 0..100 {
            a.block.header.timestamp = n + 10;
            a.block.header.nonce = n;
            assert_eq!(cursor.next_bucket(key(&a)), n);
            assert_eq!(cursor.next_bucket(key(&b)), n);
        }
    }

    #[test]
    fn hot_template_survives_bounded_eviction_and_nonce_does_not_overflow() {
        let mut cursor = DrawCursors::default();
        let hot = Hash64::from_u64_word(1);
        for n in 0..(RECENT_TEMPLATES as u64 * 2) {
            assert_eq!(cursor.next_bucket(hot), n);
            assert_eq!(cursor.next_bucket(Hash64::from_u64_word(n + 2)), 0);
            assert!(cursor.recent.len() <= RECENT_TEMPLATES);
        }
        assert_eq!(cursor.recent.len(), RECENT_TEMPLATES);
        assert_eq!(cursor.next_bucket(Hash64::from_u64_word(2)), 0);
        let mut end = DrawCursors::default();
        end.recent.push_front((hot, BUCKET_COUNT - 1));
        assert_eq!(end.next_bucket(hot), u64::MAX >> PALW_TICKET_NONCE_BUCKET_LOG2);
        assert_eq!(end.next_bucket(hot), 0);
    }

    #[test]
    fn corrected_root_loss_resumes_next_bucket_on_next_poll_with_the_same_budget() {
        let mut retry = ProjectionRetryV1::default();
        let mut cursor = DrawCursors::default();
        let original = retry.select(template(10, 1, 11, 12, 1)).unwrap();
        assert_eq!(cursor.next_bucket(pre_pow_hash_64(&original.block.header)), 0);
        retry.budget.begin_v1(Hash64::from_u64_word(1), 11, 12).unwrap();
        assert_eq!(retry.budget.utxo_allowance_v1(4), 4);
        retry.budget.retain_utxo_v1(3).unwrap();
        let initial = PalwOrderedReplayLimitsV1 { passes: 8, candidate_visits: 100 };
        let remaining = PalwOrderedReplayLimitsV1 { passes: 6, candidate_visits: 70 };
        retry.budget.replay_allowance_v1(initial);
        retry.budget.retain_replay_v1(remaining).unwrap();

        // The first winning draw changed the economic root.
        let mut corrected = template(20, 1, 11, 12, 1);
        corrected.block.header.palw_commitment = vec![7; 64];
        corrected.block.header.nonce = 99;
        retry.hold_unsigned(corrected).unwrap();
        let corrected = retry.select(template(10, 1, 11, 12, 1)).unwrap();
        assert!(corrected.block.header.palw_commitment.is_empty());
        assert_eq!(corrected.block.header.nonce, 0);
        let root = pre_pow_hash_64(&corrected.block.header);
        assert_eq!(cursor.next_bucket(root), 0);

        // Its class/network draw loses: return to the worker's regular tick.
        retry.hold_unsigned(corrected).unwrap();
        let next_poll = retry.select(template(10, 1, 11, 12, 1)).unwrap();
        assert_eq!(next_poll.block.header.utxo_commitment, Hash64::from_u64_word(20));
        assert_eq!(pre_pow_hash_64(&next_poll.block.header), root);
        assert_eq!(cursor.next_bucket(root), 1);
        assert_eq!(retry.budget.utxo_allowance_v1(100), 3);
        assert_eq!(retry.budget.replay_allowance_v1(initial), remaining);

        // A poll/nonce/signature cannot reopen the four signed-pass allowance.
        for _ in 0..3 {
            retry.budget.begin_v1(Hash64::from_u64_word(1), 11, 12).unwrap();
        }
        assert!(!retry.budget.has_signed_pass_v1());
        assert!(retry.select(template(10, 1, 11, 12, 1)).is_err());
    }

    #[test]
    fn a_changed_parent_daa_or_blue_discards_the_old_body_and_opens_a_new_scope() {
        for (parent, daa, blue) in [(2, 11, 12), (1, 12, 12), (1, 11, 13)] {
            let mut retry = ProjectionRetryV1::default();
            retry.select(template(10, 1, 11, 12, 1)).unwrap();
            retry.hold_unsigned(template(20, 1, 11, 12, 1)).unwrap();
            for _ in 0..4 {
                retry.budget.begin_v1(Hash64::from_u64_word(1), 11, 12).unwrap();
            }
            assert!(!retry.budget.has_signed_pass_v1());
            let current = retry.select(template(30, parent, daa, blue, 1)).unwrap();
            assert_eq!(current.block.header.utxo_commitment, Hash64::from_u64_word(30));
            assert!(retry.budget.has_signed_pass_v1());
            for _ in 0..4 {
                retry.budget.begin_v1(Hash64::from_u64_word(parent), daa, blue).unwrap();
            }
            assert!(!retry.budget.has_signed_pass_v1());
        }
    }

    #[test]
    fn changed_source_drops_the_old_packet_without_renewing_the_same_scope_allowance() {
        let mut retry = ProjectionRetryV1::default();
        retry.select(template(10, 1, 11, 12, 1)).unwrap();
        retry.budget.begin_v1(Hash64::from_u64_word(1), 11, 12).unwrap();
        retry.budget.utxo_allowance_v1(4);
        retry.budget.retain_utxo_v1(3).unwrap();
        retry.hold_unsigned(template(20, 1, 11, 12, 1)).unwrap();
        let changed = retry.select(template(30, 1, 11, 12, 2)).unwrap();
        assert_eq!(changed.miner_data.extra_data, vec![2]);
        assert_eq!(changed.block.header.utxo_commitment, Hash64::from_u64_word(30));
        assert_eq!(retry.budget.utxo_allowance_v1(100), 3);
        for _ in 0..3 {
            retry.budget.begin_v1(Hash64::from_u64_word(1), 11, 12).unwrap();
        }
        assert!(!retry.budget.has_signed_pass_v1());
    }

    #[test]
    fn partial_retry_cannot_be_reparented_before_storage() {
        let mut retry = ProjectionRetryV1::default();
        retry.select(template(10, 1, 11, 12, 1)).unwrap();
        assert!(retry.hold_unsigned(template(20, 2, 11, 12, 1)).is_err());
        assert!(retry.hold_unsigned(template(20, 1, 12, 12, 1)).is_err());
        assert!(retry.hold_unsigned(template(20, 1, 11, 13, 1)).is_err());
        assert_eq!(retry.select(template(30, 1, 11, 12, 1)).unwrap().block.header.utxo_commitment, Hash64::from_u64_word(30));
    }

    #[test]
    fn corrected_economic_roots_are_compared_against_the_captured_fresh_context() {
        let mut retry = ProjectionRetryV1::default();
        retry.select(template(10, 1, 11, 12, 1)).unwrap();
        retry.budget.begin_v1(Hash64::from_u64_word(1), 11, 12).unwrap();
        let mut corrected = template(20, 1, 11, 12, 1);
        corrected.block.header.palw_state_root = Hash64::from_u64_word(21);
        corrected.block.header.overlay_commitment_root = Hash64::from_u64_word(22);
        corrected.block.header.evm_commitment_root = Hash64::from_u64_word(23);
        corrected.block.header.accepted_id_merkle_root = Hash64::from_u64_word(24);
        retry.hold_unsigned(corrected).unwrap();
        let selected = retry.select(template(10, 1, 11, 12, 1)).unwrap();
        assert_eq!(selected.block.header.utxo_commitment, Hash64::from_u64_word(20));
        assert_eq!(selected.block.header.palw_state_root, Hash64::from_u64_word(21));
        assert_eq!(selected.block.header.overlay_commitment_root, Hash64::from_u64_word(22));
        retry.hold_unsigned(selected).unwrap();
        let again = retry.select(template(10, 1, 11, 12, 1)).unwrap();
        assert_eq!(again.block.header.accepted_id_merkle_root, Hash64::from_u64_word(24));
    }

    #[test]
    fn changed_signed_body_invalidates_pending_even_if_ids_and_cached_merkle_are_equal() {
        use kaspa_consensus_core::{
            subnets::SUBNETWORK_ID_NATIVE,
            tx::{Transaction, TransactionInput, TransactionOutpoint},
        };
        let packet = |signature| {
            Transaction::new(
                0,
                vec![TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(50), 0), vec![signature], 0, 1)],
                Vec::new(),
                0,
                SUBNETWORK_ID_NATIVE,
                0,
                vec![60],
            )
        };
        let mut fresh = template(10, 1, 11, 12, 1);
        fresh.block.transactions.push(packet(1));
        let id = fresh.block.transactions[0].id();
        let mut retry = ProjectionRetryV1::default();
        let mut corrected = retry.select(fresh).unwrap();
        retry.budget.begin_v1(Hash64::from_u64_word(1), 11, 12).unwrap();
        corrected.block.header.utxo_commitment = Hash64::from_u64_word(20);
        retry.hold_unsigned(corrected).unwrap();

        let mut changed = template(10, 1, 11, 12, 1);
        changed.block.transactions.push(packet(2));
        assert_eq!(changed.block.transactions[0].id(), id);
        // Keep the fixture's cached merkle unchanged: the actual full body still differs.
        let selected = retry.select(changed).unwrap();
        assert_eq!(selected.block.header.utxo_commitment, Hash64::from_u64_word(10));
        assert_eq!(selected.block.transactions[0].inputs[0].signature_script, vec![2]);
        for _ in 0..3 {
            retry.budget.begin_v1(Hash64::from_u64_word(1), 11, 12).unwrap();
        }
        assert!(!retry.budget.has_signed_pass_v1());
    }
}
