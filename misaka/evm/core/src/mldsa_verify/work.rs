//! F003 work belongs to a transaction, outside revm's child checkpoints.
//! Existing envelopes have no signed limits. Observations of those calls
//! cannot reserve capacity or change their original receipt.
use crate::{EvmExecError, executor::PqExecutionAuthority};
use kaspa_consensus_core::pq_accounts::auth_limits::{Block, Execution, Scheme, Usage};
use revm::{
    Database,
    handler::register::EvmHandler,
    interpreter::{InstructionResult, InterpreterResult},
    primitives::{Bytes, EVMError},
};
use std::sync::Arc;

#[derive(Debug, Default)]
pub(crate) struct Work {
    reservation: Option<Execution>,
    used: Usage,
    exceeded: bool,
}

impl Work {
    pub(crate) fn begin(reservation: Option<Execution>) -> Self {
        Self { reservation, ..Self::default() }
    }

    // The original source block includes native and system work. Check
    // the selected EVM stream separately before touching any signature,
    // including candidates later skipped by gas, nonce or duplication.
    pub(crate) fn check_block<'a>(
        pq: Option<&PqExecutionAuthority<'_>>,
        daa: u64,
        system: &[kaspa_consensus_core::evm::EvmSystemOp],
        raws: impl Iterator<Item = &'a [u8]>,
    ) -> Result<(), EvmExecError> {
        let Some(pq) = pq else { return Ok(()) };
        let mut block = Block::default();
        // Replay the accepting block's own operations before its selected
        // candidates. Existing operations are signature-free. The exhaustive
        // core match is the same one used by source/template admission.
        for op in system {
            block.reserve_system(op).map_err(Self::invalid)?;
        }
        block.reserve_selected_evm_stream(raws, pq.genesis, daa).map_err(Self::invalid)
    }

    fn invalid(e: std::io::Error) -> EvmExecError {
        EvmExecError::InvalidTx(e.to_string())
    }

    // Re-read a single permit from the same immutable bytes. The block
    // check above is final and no subsequent result can release capacity.
    pub(crate) fn selected(pq: Option<&PqExecutionAuthority<'_>>, daa: u64, raw: &[u8]) -> Result<Self, EvmExecError> {
        let Some(pq) = pq else { return Ok(Self::default()) };
        Ok(Self::begin(Block::default().reserve_selected_evm(raw, pq.genesis, daa).map_err(Self::invalid)?))
    }

    pub(crate) fn usage(&self) -> Usage {
        self.used
    }

    pub(crate) fn charge(&mut self, slh: bool, bytes: usize) -> bool {
        if self.exceeded {
            return false;
        }
        let scheme = if slh { Scheme::SlhShake256s } else { Scheme::MlDsa87 };
        if let Some(limit) = &mut self.reservation
            && limit.charge(scheme, bytes as u64, true).is_err()
        {
            self.exceeded = true;
            return false;
        }
        // Each call has already paid at least F003_VERIFY_GAS, and input is
        // bounded by EVM memory gas. No size is derived from a declared length.
        let Ok(next) = self.used.add_checked(scheme.internal_cost(bytes as u64)) else {
            self.exceeded = true;
            return false;
        };
        self.used = next;
        true
    }

    fn before_return(&self, depth: u64, result: &mut InterpreterResult) {
        // At depth one the root frame still owns its journal checkpoint.
        // Leave OOG, halt and prior reverts on their original gas paths.
        if depth == 1 && self.exceeded && result.result.is_ok() {
            result.result = InstructionResult::Revert;
            result.output = Bytes::new();
        }
    }

    fn finish(&mut self, success: bool) -> bool {
        if let Some(limit) = self.reservation.take() {
            match limit.finish() {
                Ok(used) => !self.exceeded && used == self.used,
                Err(_) => self.exceeded && !success,
            }
        } else {
            !self.exceeded
        }
    }
}

pub(crate) fn install<EXT, DB: Database>(
    handler: &mut EvmHandler<'_, EXT, DB>,
    access: impl Fn(&mut EXT) -> Option<&mut Work> + Copy + 'static,
) {
    // Run before revm commits a successful frame. Changing only the receipt
    // after last_frame_return would retain storage, logs and value transfers.
    macro_rules! wrap {
        ($field:ident) => {{
            let next = handler.execution.$field.clone();
            handler.execution.$field = Arc::new(move |ctx, frame, mut result| {
                if let Some(work) = access(&mut ctx.external) {
                    work.before_return(ctx.evm.journaled_state.depth(), &mut result);
                }
                next(ctx, frame, result)
            });
        }};
    }
    wrap!(call_return);
    wrap!(create_return);
    wrap!(eofcreate_return);

    // A top-level precompile returns immediately, without a call frame.
    let next = handler.execution.last_frame_return.clone();
    handler.execution.last_frame_return = Arc::new(move |ctx, result| {
        if let Some(work) = access(&mut ctx.external)
            && !work.finish(result.interpreter_result().result.is_ok())
        {
            return Err(EVMError::Custom("inconsistent transaction authorization work".into()));
        }
        next(ctx, result)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        evm::F003_VERIFY_GAS,
        pq_accounts::auth_limits::{Declaration, SignedFields},
    };
    use revm::{
        Evm,
        db::InMemoryDB,
        primitives::{AccountInfo, Address, Bytecode, ExecutionResult, TxKind, U256},
    };

    fn permit(n: u64) -> Work {
        let cost = Scheme::MlDsa87.cost().times(n).unwrap();
        let mut raw = Vec::new();
        for field in [cost.checks, cost.auth_bytes, cost.units].repeat(2) {
            raw.extend(field.to_le_bytes());
        }
        let d = Declaration::read(SignedFields::InternalAndF003, &raw).unwrap();
        Work::begin(Some(Block::default().reserve(Scheme::Falcon512.cost(), d).unwrap()))
    }

    #[test]
    fn caught_second_f003_reverts_root_storage_and_logs_but_keeps_nonce_and_gas() {
        let caller = Address::from([0x88; 20]);
        let target = Address::from([0x77; 20]);
        // SSTORE(0,1), LOG0, two empty STATICCALLs ignoring both results.
        let mut bytes = vec![0x60, 1, 0x60, 0, 0x55, 0x60, 0, 0x60, 0, 0xa0];
        for _ in 0..2 {
            bytes.extend([0x60, 0, 0x60, 0, 0x60, 0, 0x60, 0, 0x73]);
            bytes.extend_from_slice(super::super::f003_address().as_slice());
            bytes.extend([0x62, 0x0f, 0x42, 0x40, 0xfa, 0x50]);
        }
        bytes.push(0);
        let code = Bytecode::new_raw(bytes.into());
        let mut db = InMemoryDB::default();
        db.insert_account_info(target, AccountInfo::new(U256::ZERO, 1, code.hash_slow(), code));
        let mut evm = Evm::builder()
            .with_db(db)
            .with_external_context(permit(1))
            .with_spec_id(crate::EVM_SPEC_ID)
            .modify_tx_env(|t| {
                t.caller = caller;
                t.transact_to = TxKind::Call(target);
                t.gas_limit = 2_000_000;
                t.nonce = None;
            })
            .append_handler_register(|h| super::super::register_versioned_verify(h, None, |ctx| Some(ctx)))
            .build();
        let failed = evm.transact_commit().unwrap();
        assert!(matches!(failed, ExecutionResult::Revert { .. }));
        assert!((2 * F003_VERIFY_GAS..2_000_000).contains(&failed.gas_used()));
        assert!(failed.logs().is_empty());
        assert_eq!(evm.db().accounts[&caller].info.nonce, 1);
        assert_eq!(evm.db().accounts[&target].storage.get(&U256::ZERO).copied().unwrap_or_default(), U256::ZERO);
        assert_eq!(evm.context.external.usage(), Scheme::MlDsa87.cost());

        evm.context.external = permit(2);
        let ok = evm.transact_commit().unwrap();
        assert!(ok.is_success());
        assert_eq!(ok.logs().len(), 1);
        assert_eq!(evm.db().accounts[&caller].info.nonce, 2);
        assert_eq!(evm.db().accounts[&target].storage[&U256::ZERO], U256::from(1));
        assert_eq!(evm.context.external.usage(), Scheme::MlDsa87.cost().times(2).unwrap());

        // Direct precompile calls have no root call_return hook.
        evm.context.external = permit(0);
        evm.tx_mut().transact_to = TxKind::Call(super::super::f003_address());
        let direct = evm.transact_commit().unwrap();
        assert!(matches!(direct, ExecutionResult::Revert { .. }));
        assert_eq!(direct.gas_used(), 21_000 + F003_VERIFY_GAS);
        assert_eq!(evm.db().accounts[&caller].info.nonce, 3);
        assert_eq!(evm.context.external.usage(), Usage::default());
    }

    #[test]
    fn replay_keeps_the_full_block_reservation_after_skipped_and_failed_children() {
        let one = Scheme::MlDsa87.internal_cost(8192);
        let per_tx = one.times(8).unwrap();
        let external = Scheme::Falcon512.cost();
        let mut bytes = Vec::new();
        for value in [per_tx.checks, per_tx.auth_bytes, per_tx.units].repeat(2) {
            bytes.extend(value.to_le_bytes());
        }
        let d = Declaration::read(SignedFields::InternalAndF003, &bytes).unwrap();
        for _ in 0..2 {
            let mut block = Block::default();
            for index in 0..8 {
                let mut work = Work::begin(Some(block.reserve(external, d).unwrap()));
                if index == 0 {
                    // Candidate skipped by nonce. No verification ran.
                    continue;
                }
                for _ in 0..7 {
                    assert!(work.charge(false, 8192));
                }
                if index == 1 {
                    // Last attempted child exceeds signed bytes by one.
                    assert!(!work.charge(false, 8193));
                    assert!(!work.charge(false, 8192));
                    assert!(work.finish(false));
                } else {
                    assert!(work.charge(false, 8192));
                    assert_eq!(work.usage(), per_tx);
                    assert!(work.finish(true));
                }
            }
            // The general block meter has room. F003 has already reserved
            // all 64 calls and 524288 bytes, including the first two rows.
            let used = external.add_checked(per_tx).unwrap().times(8).unwrap();
            assert_eq!(block.used(), used);
            assert!(block.reserve(external, d).is_err());
            assert_eq!(block.used(), used);
            block.reserve(external, Declaration::default()).unwrap().finish().unwrap();
        }
    }

    #[test]
    fn discarded_execution_keeps_f003_bytes_and_calls_reserved_for_the_whole_stream() {
        use kaspa_consensus_core::pq_accounts::auth_limits::{BLOCK_MAX, F003_BLOCK_MAX};
        let price = |bytes| {
            let u = Scheme::MlDsa87.internal_cost(bytes);
            let mut fields = Vec::new();
            for n in [u.checks, u.auth_bytes, u.units].repeat(2) {
                fields.extend(n.to_le_bytes());
            }
            Declaration::read(SignedFields::InternalAndF003, &fields).unwrap()
        };
        let outer = Scheme::Falcon512.cost();
        let declared = price(8192);
        let mut evm = Evm::builder()
            .with_db(InMemoryDB::default())
            .with_external_context(Work::default())
            .with_spec_id(crate::EVM_SPEC_ID)
            .modify_tx_env(|t| {
                t.caller = Address::from([0x88; 20]);
                t.transact_to = TxKind::Call(super::super::f003_address());
                t.data = Bytes::from(vec![0; 8192]);
                t.gas_limit = 600_000;
                t.nonce = Some(0);
            })
            .append_handler_register(|h| super::super::register_versioned_verify(h, None, |ctx| Some(ctx)))
            .build();
        for _ in 0..2 {
            let mut block = Block::default();
            let mut attempted = Usage::default();
            for i in 0..64 {
                if i == 63 {
                    // The last call fits the count, but one extra byte
                    // would overflow F003 while the shared budget fits.
                    let before = block.used();
                    assert!(block.reserve(outer, price(8193)).is_err());
                    assert_eq!(block.used(), before);
                }
                evm.context.external = Work::begin(Some(block.reserve(outer, declared).unwrap()));
                // Do not commit the resulting state, just as after a
                // post-execution skip. Nonce zero remains usable.
                let trial = evm.transact().unwrap();
                assert!(trial.result.is_success());
                assert!(trial.result.gas_used() >= F003_VERIFY_GAS);
                attempted = attempted.add_checked(evm.context.external.usage()).unwrap();
                drop(trial);
            }
            assert_eq!(attempted.checks, F003_BLOCK_MAX.checks);
            assert_eq!(attempted.auth_bytes, F003_BLOCK_MAX.auth_bytes);
            assert_eq!(block.used(), outer.times(64).unwrap().add_checked(attempted).unwrap());
            assert!(block.used().add_checked(outer).unwrap().add_checked(Scheme::MlDsa87.cost()).unwrap().fits(BLOCK_MAX));
            assert!(block.reserve(outer, declared).is_err());
        }
    }

    #[test]
    fn legacy_work_is_observed_without_new_limits_and_oog_retains_its_result() {
        let mut legacy = Work::default();
        for _ in 0..9 {
            assert!(legacy.charge(true, 30_000));
        }
        assert_eq!(legacy.usage(), Usage { checks: 9, auth_bytes: 270_000, units: 288 });
        assert!(legacy.finish(true));
        let mut limited = permit(1);
        assert!(!limited.charge(false, 7220));
        assert!(!limited.charge(false, 0));
        let mut result =
            InterpreterResult { result: InstructionResult::OutOfGas, output: Bytes::new(), gas: revm::interpreter::Gas::new(10) };
        limited.before_return(1, &mut result);
        assert_eq!(result.result, InstructionResult::OutOfGas);
        result.result = InstructionResult::Stop;
        limited.before_return(2, &mut result);
        assert_eq!(result.result, InstructionResult::Stop);
        limited.before_return(1, &mut result);
        assert_eq!(result.result, InstructionResult::Revert);
        assert!(limited.finish(false));
    }
}
