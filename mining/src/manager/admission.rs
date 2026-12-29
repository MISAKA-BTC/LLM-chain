//! Sources of inputs checked without the pool lock. A ledger publication
//! alone does not identify an unconfirmed parent (or its signature).
use super::*;
use crate::mempool::errors::RuleResult;
use parking_lot::RwLockWriteGuard;

pub(super) struct Sources {
    parents: Vec<Option<Arc<Transaction>>>,
    generation: Option<u64>,
    waiting: Option<VerificationPermit>,
}

impl Sources {
    pub(super) fn capture(pool: &Mempool, consensus: &dyn ConsensusApi, tx: &Transaction) -> Self {
        Self {
            parents: tx.inputs.iter().map(|input| pool.pooled_witness(&input.previous_outpoint.transaction_id).cloned()).collect(),
            generation: consensus.palw_producer_read_generation_v1(),
            waiting: None,
        }
    }

    pub(super) fn holding(mut self, waiting: Option<VerificationPermit>) -> Self {
        self.waiting = waiting;
        self
    }

    fn current(&self, pool: &Mempool, consensus: &dyn ConsensusApi, tx: &Transaction) -> bool {
        pool_view::same_parents(pool, tx, &self.parents) && self.generation == consensus.palw_producer_read_generation_v1()
    }

    /// This is also the batch path. A child that initially lacked its
    /// parent may now spend the parent inserted earlier in this very batch.
    /// Recheck only the affected row, in topological order. Never repeat a
    /// successful insertion, admission charge, or an already attempted RBF.
    pub(super) fn finish(
        self,
        pool: &mut RwLockWriteGuard<'_, Mempool>,
        consensus: &dyn ConsensusApi,
        mut tx: MutableTransaction,
        mut result: RuleResult<()>,
        policy: (Priority, Orphan, RbfPolicy),
        origin: Option<(&LocalTransactionSubmissionGuard, LocalTransactionSubmissionPin)>,
        readmission: Option<&mut selected_acceptance::Readmission>,
    ) -> MiningManagerResult<TransactionPostValidation> {
        let (priority, orphan, rbf_policy) = policy;
        if let Some(retry) = readmission {
            // The replay pin below owns the generation check. An unreadable
            // publication must stop the page, not rotate a single parent.
            if !pool_view::same_parents(pool, &tx.tx, &self.parents) {
                // Selected replay owns its deadline, page and reservations.
                // Do not release and reacquire its writer beyond the deadline.
                retry.parents_changed = true;
                return Err(MiningManagerError::LocalSubmissionWithheld("market input source changed".into()));
            }
        } else if !self.current(pool, consensus, &tx.tx) {
            // An unavailable publication cannot downgrade a versioned read
            // to the legacy path. Preserve local capacity refusals as well.
            if let Err(error) = &result
                && error.is_local_native_retry_v1()
            {
                return Err(MiningManagerError::MempoolError(error.clone()));
            }
            if let Some((_, pin)) = &origin {
                pin(consensus).map_err(MiningManagerError::LocalSubmissionWithheld)?;
            }
            let threshold = pool.refresh_admission_inputs(&mut tx, rbf_policy)?;
            let refreshed = Self::capture(pool, consensus, &tx.tx);
            if self.generation.is_some() && refreshed.generation.is_none() {
                return Err(MiningManagerError::LocalSubmissionWithheld("transaction publication unavailable".into()));
            }
            let args = TransactionValidationArgs::new(threshold);
            let (verdict, authorization) = RwLockWriteGuard::unlocked(pool, || {
                let verdict = validate_mempool_transaction(consensus, &mut tx, &args);
                let authorization = origin.as_ref().map(|(check, _)| check(consensus)).transpose();
                (verdict, authorization)
            });
            result = verdict;
            if let Some(pin) = authorization.map_err(MiningManagerError::LocalSubmissionWithheld)? {
                pin(consensus).map_err(MiningManagerError::LocalSubmissionWithheld)?;
            }
            if !refreshed.current(pool, consensus, &tx.tx) {
                return Err(MiningManagerError::LocalSubmissionWithheld("transaction input sources still changing".into()));
            }
        }
        if let Some((_, pin)) = origin {
            pin(consensus).map_err(MiningManagerError::LocalSubmissionWithheld)?;
        }
        let mut waiting = self.waiting;
        if matches!(&result, Err(RuleError::RejectMissingOutpoint)) && orphan == Orphan::Allowed
            && let Some(permit) = &mut waiting
        {
            permit.keep_orphan()?;
        }
        Ok(pool.post_validate_and_insert_transaction(consensus, result, tx, priority, orphan, rbf_policy, waiting)?)
    }
}
