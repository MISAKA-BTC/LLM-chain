//! Launch-only authorization at the EVM call-frame boundary.
mod holdings;
pub use holdings::SelectedAccounts;

use kaspa_consensus_core::{
    evm::{
        EvmAddress, MISAKA_WITHDRAW_PRECOMPILE,
        model_market::{MISAKA_MODEL_WRITER, is_facade_shaped},
    },
    palw_kernel_route_v1::PalwKernelRouteStateV1,
};
use revm::{
    Database, FrameOrResult, FrameResult,
    handler::register::EvmHandler,
    interpreter::{CallOutcome, CallScheme, CreateOutcome, Gas, InstructionResult, InterpreterResult, opcode},
    primitives::{Address, B256, Bytes, EVMError, KECCAK_EMPTY},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Review covers the runtime code, including immutable admin and implementation
/// literals. A mutable administrator or mutable implementation is ineligible.
/// Each delegate is reviewed separately and its code hash is checked at call time.
#[derive(Debug)]
pub struct FixedContract {
    pub code_hash: B256,
    pub delegates: BTreeSet<Address>,
}

pub type FixedContracts = BTreeMap<Address, FixedContract>;

/// Reject ambiguous manifests before exposing any asset-capable call frame.
pub fn reviewed_contracts(pins: &[kaspa_consensus_core::pq_accounts::ContractPin]) -> Option<FixedContracts> {
    let mut contracts = FixedContracts::new();
    for pin in pins {
        let address = Address::from(pin.address);
        let hash = B256::from(pin.runtime_hash);
        let delegates: BTreeSet<_> = pin.delegates.iter().copied().map(Address::from).collect();
        if hash == B256::ZERO
            || hash == KECCAK_EMPTY
            || delegates.len() != pin.delegates.len()
            || kaspa_consensus_core::pq_accounts::protocol_address(pin.address)
            || contracts.insert(address, FixedContract { code_hash: hash, delegates }).is_some()
        {
            return None;
        }
    }
    contracts.values().all(|c| c.delegates.iter().all(|d| contracts.contains_key(d))).then_some(contracts)
}

fn refused(gas_limit: u64) -> InterpreterResult {
    InterpreterResult { result: InstructionResult::Revert, output: Bytes::new(), gas: Gas::new(gas_limit) }
}

fn native_door(address: Address) -> bool {
    let address = EvmAddress::from_bytes(address.into_array());
    address == MISAKA_WITHDRAW_PRECOMPILE || address == MISAKA_MODEL_WRITER || is_facade_shaped(&address)
}

pub(crate) fn eligible(
    registry: &PalwKernelRouteStateV1,
    contracts: &FixedContracts,
    address: Address,
    code_hash: B256,
) -> std::io::Result<bool> {
    if code_hash == KECCAK_EMPTY {
        return Ok(!contracts.contains_key(&address) && registry.pq_address_bound(address.into_array())?);
    }
    Ok(code_hash != B256::ZERO && contracts.get(&address).is_some_and(|pin| pin.code_hash == code_hash))
}

pub(crate) trait AssetContext {
    fn authority(&self) -> Option<&crate::executor::PqExecutionAuthority<'_>>;
}

impl AssetContext for Option<&crate::executor::PqExecutionAuthority<'_>> {
    fn authority(&self) -> Option<&crate::executor::PqExecutionAuthority<'_>> {
        *self
    }
}

impl AssetContext for (Option<&crate::executor::PqExecutionAuthority<'_>>, crate::mldsa_verify::work::Work) {
    fn authority(&self) -> Option<&crate::executor::PqExecutionAuthority<'_>> { self.0 }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum ExecutionMode {
    Persistent,
    ReadOnlySimulation,
}

pub(crate) fn register<DB: Database, EXT: AssetContext>(
    handler: &mut EvmHandler<'_, EXT, DB>,
    market: Option<crate::model_market::MarketHandlers>,
) {
    register_for_mode(handler, market, ExecutionMode::Persistent);
}

pub(crate) fn register_for_mode<DB: Database, EXT: AssetContext>(
    handler: &mut EvmHandler<'_, EXT, DB>,
    market: Option<crate::model_market::MarketHandlers>,
    mode: ExecutionMode,
) {
    // Shanghai SELFDESTRUCT transfers value outside the CALL hook and can
    // destroy reviewed code. The launch ruleset disables it in all frames.
    handler.instruction_table.insert(opcode::SELFDESTRUCT, |interp, _| {
        interp.instruction_result = InstructionResult::OpcodeNotFound;
    });
    let prev_create = handler.execution.create.clone();
    handler.execution.create = Arc::new(move |ctx, inputs| {
        let auth = ctx.external.authority().ok_or_else(|| EVMError::Custom("missing PQ frame authority".into()))?;
        // A runtime pin does not authorize constructor code or its initial storage.
        // This covers internal CREATE and CREATE2 even with zero endowment.
        if mode == ExecutionMode::Persistent {
            return Ok(FrameOrResult::Result(FrameResult::Create(CreateOutcome::new(refused(inputs.gas_limit), None))));
        }
        let nonce = ctx.evm.load_account(inputs.caller)?.info.nonce;
        let address = inputs.created_address(nonce);
        let occupied = auth.legacy_reserved.binary_search(&address.into_array()).is_ok()
            || auth.fixed_contracts.contains_key(&address)
            || kaspa_consensus_core::pq_accounts::protocol_address(address.into_array())
            || address.into_array() == kaspa_consensus_core::evm::WMISAKA_ADDRESS.as_bytes()
            || auth.registry.pq_address_bound(address.into_array()).map_err(|e| EVMError::Custom(e.to_string()))?
            || !ctx.evm.load_account(address)?.info.balance.is_zero();
        if occupied || !inputs.value.is_zero() {
            return Ok(FrameOrResult::Result(FrameResult::Create(CreateOutcome::new(refused(inputs.gas_limit), None))));
        }
        prev_create(ctx, inputs)
    });
    let prev_call = handler.execution.call.clone();
    handler.execution.call = Arc::new(move |ctx, inputs| {
        let auth = ctx.external.authority().ok_or_else(|| EVMError::Custom("missing PQ frame authority".into()))?;
        let contracts = &auth.fixed_contracts;
        let registry = auth.registry;
        let sender = inputs.caller;
        let target = inputs.target_address;
        let code = inputs.bytecode_address;
        let delegate = target != code || matches!(inputs.scheme, CallScheme::DelegateCall | CallScheme::CallCode);
        let door = native_door(code);
        let mut permitted = true;
        // EC signature recovery and alt_bn128 operations are unavailable even via
        // delegatecall, whose code address differs from its storage context.
        if matches!(code.as_slice(), [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1 | 6 | 7 | 8]) {
            permitted = false;
        }
        if door && inputs.transfers_value() && code.into_array() != MISAKA_WITHDRAW_PRECOMPILE.as_bytes() {
            permitted &= market.as_ref().is_some_and(|m| {
                m.fences().evm_active && (code.into_array() == MISAKA_MODEL_WRITER.as_bytes() || m.facade_v2(&code).is_some())
            });
        }
        if delegate && (mode == ExecutionMode::Persistent || contracts.contains_key(&target) || door) {
            permitted &= !door && contracts.get(&target).is_some_and(|c| c.delegates.contains(&code)) && contracts.contains_key(&code);
        }
        for address in [target, code] {
            if let Some(pin) = contracts.get(&address) {
                permitted &= pin.code_hash != KECCAK_EMPTY
                    && pin.code_hash != B256::ZERO
                    && ctx.evm.load_account(address)?.info.code_hash == pin.code_hash;
            }
        }
        // Zero-value CALL can still mutate storage or grant authority. Only the
        // isolated eth_call simulator may run unreviewed code. Reserved protocol
        // addresses must not fall through to legacy bytecode when a hook is off.
        if mode == ExecutionMode::Persistent && !contracts.contains_key(&code) {
            let hash = ctx.evm.load_account(code)?.info.code_hash;
            let bytes = code.into_array();
            permitted &= hash == KECCAK_EMPTY
                && code != Address::ZERO
                && (kaspa_consensus_core::pq_accounts::protocol_address(bytes)
                    || registry.pq_address_bound(bytes).map_err(|e| EVMError::Custom(e.to_string()))?);
        }
        if inputs.transfers_value() || (door && !inputs.is_static) {
            let mut check_account = |address: Address| -> Result<bool, EVMError<DB::Error>> {
                let hash = ctx.evm.load_account(address)?.info.code_hash;
                eligible(registry, contracts, address, hash).map_err(|e| EVMError::Custom(e.to_string()))
            };
            permitted &= check_account(sender)?;
            if inputs.transfers_value() && !door {
                permitted &= check_account(target)?;
            }
        }
        if !permitted {
            return Ok(FrameOrResult::Result(FrameResult::Call(CallOutcome::new(
                refused(inputs.gas_limit),
                inputs.return_memory_offset.clone(),
            ))));
        }
        prev_call(ctx, inputs)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        executor::PqExecutionAuthority,
        sim::{EthCall, EthCallEnv, simulate_call_with_authority},
    };
    use kaspa_consensus_core::{
        evm::{EvmAccountSnapshot, EvmStateSnapshot, EvmU256},
        palw_kernel_route_v1::palw_kernel_route_policy_v1,
    };
    use kaspa_hashes::{EvmH256, Hash64};

    #[test]
    fn protected_calls_use_runtime_hash_and_pq_asset_rules() {
        let genesis = Hash64::from_u64_word(1);
        let mut registry = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(genesis, genesis), None, Default::default());
        let owner = Hash64::from_u64_word(7);
        let sender = kaspa_consensus_core::pq_accounts::internal_address(genesis, owner);
        let key = [b"PQ/account/v1/".as_slice(), sender.as_slice()].concat();
        registry.aux.insert((212, key), borsh::to_vec(&(owner, 0u64, genesis, false)).unwrap());
        let address = Address::with_last_byte(0x31);
        let code = vec![opcode::STOP];
        let hash = revm::primitives::keccak256(&code);
        let target = EvmAddress::from_bytes(address.into_array());
        let mut snapshot = EvmStateSnapshot {
            accounts: vec![EvmAccountSnapshot {
                address: target,
                nonce: 1,
                balance: EvmU256::default(),
                code_hash: EvmH256::from_bytes(hash.0),
                code,
                storage: vec![],
            }],
        };
        snapshot.accounts.push(EvmAccountSnapshot {
            address: EvmAddress::from_bytes(sender),
            nonce: 1,
            balance: EvmU256::from_u128(100),
            code_hash: EvmH256::from_bytes(KECCAK_EMPTY.0),
            code: vec![],
            storage: vec![],
        });
        snapshot.accounts.sort_by_key(|row| row.address.as_bytes());
        let mut auth = PqExecutionAuthority {
            falcon: None,
            legacy_reserved: &[],
            registry: &registry,
            genesis,
            slh_verify_gas: std::num::NonZeroU64::new(500_000).unwrap(),
            fixed_contracts: Arc::new(BTreeMap::new()),
        };
        let env = EthCallEnv::default();
        let call = EthCall { to: Some(target), ..Default::default() };
        let run = |auth: &PqExecutionAuthority, call: &EthCall| {
            simulate_call_with_authority(&snapshot, &env, call, Some(auth)).unwrap().success
        };
        // Read-only inspection is allowed, but the persistent rules used by
        // block execution and gas estimates reject even a zero-value CALL.
        assert!(run(&auth, &call));
        assert!(crate::sim::estimate_gas_with_authority(&snapshot, &env, &call, Some(&auth)).is_err());
        assert!(crate::sim::estimate_gas(&snapshot, &env, &call).is_ok());
        let create = EthCall { from: EvmAddress::from_bytes(sender), to: None, data: vec![opcode::STOP], ..Default::default() };
        assert!(run(&auth, &create));
        assert!(crate::sim::estimate_gas_with_authority(&snapshot, &env, &create, Some(&auth)).is_err());
        assert!(crate::sim::simulate_call(&snapshot, &env, &create).unwrap().success);
        let payment = EthCall { from: EvmAddress::from_bytes(sender), value: EvmU256::from_u128(1), ..call.clone() };
        assert!(!run(&auth, &payment));
        assert!(crate::sim::estimate_gas_with_authority(&snapshot, &env, &payment, Some(&auth)).is_err());
        let mut pins = BTreeMap::new();
        pins.insert(address, FixedContract { code_hash: B256::ZERO, delegates: Default::default() });
        auth.fixed_contracts = Arc::new(pins);
        assert!(!run(&auth, &call));
        Arc::get_mut(&mut auth.fixed_contracts).unwrap().get_mut(&address).unwrap().code_hash = hash;
        assert!(run(&auth, &call));
        assert!(run(&auth, &payment));
        let gas = crate::sim::estimate_gas_with_authority(&snapshot, &env, &payment, Some(&auth)).unwrap();
        assert!(run(&auth, &EthCall { gas_limit: gas, ..payment }));
        let verify = EthCall {
            to: Some(kaspa_consensus_core::evm::MISAKA_MLDSA_VERIFY_PRECOMPILE),
            data: vec![crate::mldsa_verify::F003_SLH_VERSION],
            gas_limit: 800_000,
            ..call.clone()
        };
        auth.slh_verify_gas = std::num::NonZeroU64::new(900_000).unwrap();
        assert!(!run(&auth, &verify));
        auth.slh_verify_gas = std::num::NonZeroU64::new(600_000).unwrap();
        let outcome = simulate_call_with_authority(&snapshot, &env, &verify, Some(&auth)).unwrap();
        assert!(outcome.success && outcome.gas_used >= 600_000);
        assert_eq!(outcome.output, vec![0; 32]);
        let classical = EthCall { to: Some(EvmAddress::from_bytes(Address::with_last_byte(1).into_array())), ..call };
        assert!(!run(&auth, &classical));
    }
}
