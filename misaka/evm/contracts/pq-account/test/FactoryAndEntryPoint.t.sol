// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {Test} from "forge-std/Test.sol";
import {MisakaPqSmartAccount} from "../src/MisakaPqSmartAccount.sol";
import {MisakaPqAccountFactory} from "../src/MisakaPqAccountFactory.sol";
import {MisakaPqEntryPoint} from "../src/MisakaPqEntryPoint.sol";

contract MockF003True {
    fallback(bytes calldata) external returns (bytes memory) {
        return abi.encode(true);
    }
}

contract CallTarget {
    uint256 public lastValue;

    function ping(uint256 x) external payable returns (uint256) {
        lastValue = msg.value;
        return x + 1;
    }
}

contract FactoryAndEntryPointTest is Test {
    address internal constant F003 = address(0x0000000000000000000000000000000000F003);

    MisakaPqAccountFactory internal factory;
    MisakaPqEntryPoint internal entryPoint;
    CallTarget internal target;

    bytes32 internal constant VAULT_HI = bytes32(uint256(0xCCCC));
    bytes32 internal constant VAULT_LO = bytes32(uint256(0xDDDD));
    bytes32 internal constant RP_HI = bytes32(uint256(0xAAAA)); // operational root
    bytes32 internal constant RP_LO = bytes32(uint256(0xBBBB));
    uint64 internal constant VERSION = 1;

    bytes internal pubkey = new bytes(2592);
    bytes internal sig = new bytes(4627);

    function setUp() public {
        entryPoint = new MisakaPqEntryPoint();
        factory = entryPoint.factory();
        target = new CallTarget();
        vm.etch(F003, address(new MockF003True()).code);
    }

    function _cfg(uint256 index) internal pure returns (MisakaPqAccountFactory.AccountConfig memory) {
        return MisakaPqAccountFactory.AccountConfig({
            vaultOwnerPayloadHi: VAULT_HI,
            vaultOwnerPayloadLo: VAULT_LO,
            operationalRootPayloadHi: RP_HI,
            operationalRootPayloadLo: RP_LO,
            accountVersion: VERSION,
            accountIndex: index
        });
    }

    // --- Factory ---

    function test_getAddress_matches_deployment() public {
        address predicted = factory.getAddress(_cfg(0));
        address deployed = factory.createAccount(_cfg(0));
        assertEq(deployed, predicted, "deployed at predicted CREATE2 address");
        assertTrue(predicted.code.length > 0, "code present");
        // the account carries the root identity it was salted with.
        MisakaPqSmartAccount a = MisakaPqSmartAccount(payable(deployed));
        assertEq(a.operationalRootPayloadHi(), RP_HI);
        assertEq(a.operationalRootPayloadLo(), RP_LO);
        assertEq(a.accountVersion(), VERSION);
    }

    function test_createAccount_is_idempotent() public {
        address a1 = factory.createAccount(_cfg(0));
        address a2 = factory.createAccount(_cfg(0));
        assertEq(a1, a2, "second create returns the same address (no revert)");
    }

    function test_distinct_index_distinct_address() public view {
        address a0 = factory.getAddress(_cfg(0));
        address a1 = factory.getAddress(_cfg(1));
        assertTrue(a0 != a1, "account_index changes the address");
    }

    // --- EntryPoint ---

    function _executeRootCall() internal view returns (bytes memory) {
        return abi.encodeWithSelector(
            MisakaPqSmartAccount.executeRoot.selector,
            address(target),
            uint256(0),
            abi.encodeWithSelector(CallTarget.ping.selector, uint256(1)),
            uint64(0),
            type(uint64).max,
            uint64(0),
            pubkey,
            sig,
            uint256(0)
        );
    }

    function test_entrypoint_deploy_then_execute() public {
        address acct = factory.getAddress(_cfg(7));
        assertEq(acct.code.length, 0, "not yet deployed");

        bytes memory initCode =
            abi.encodePacked(address(factory), abi.encodeWithSelector(factory.createAccount.selector, _cfg(7)));
        MisakaPqEntryPoint.UserOp[] memory ops = new MisakaPqEntryPoint.UserOp[](1);
        ops[0] = MisakaPqEntryPoint.UserOp({account: acct, initCode: initCode, callData: _executeRootCall()});

        // A random relayer submits; it has no authority — the account self-validates.
        vm.prank(address(0xBEEF));
        entryPoint.handleOps(ops);

        assertTrue(acct.code.length > 0, "EntryPoint deployed the account via initCode");
        assertEq(MisakaPqSmartAccount(payable(acct)).rootNonce(), 1, "root op executed through the EntryPoint");
    }

    function test_entrypoint_forward_to_deployed() public {
        address acct = factory.createAccount(_cfg(0)); // pre-deployed
        MisakaPqEntryPoint.UserOp[] memory ops = new MisakaPqEntryPoint.UserOp[](1);
        ops[0] = MisakaPqEntryPoint.UserOp({account: acct, initCode: "", callData: _executeRootCall()});
        entryPoint.handleOps(ops);
        assertEq(MisakaPqSmartAccount(payable(acct)).rootNonce(), 1, "forwarded to a deployed account");
    }

    function test_entrypoint_undeployed_no_initcode_reverts() public {
        address acct = factory.getAddress(_cfg(9)); // not deployed
        MisakaPqEntryPoint.UserOp[] memory ops = new MisakaPqEntryPoint.UserOp[](1);
        ops[0] = MisakaPqEntryPoint.UserOp({account: acct, initCode: "", callData: _executeRootCall()});
        vm.expectRevert("EP: invalid initCode length");
        entryPoint.handleOps(ops);
    }

    function _op(address acct, bytes memory init, bytes memory data)
        internal
        pure
        returns (MisakaPqEntryPoint.UserOp[] memory ops)
    {
        ops = new MisakaPqEntryPoint.UserOp[](1);
        ops[0] = MisakaPqEntryPoint.UserOp({account: acct, initCode: init, callData: data});
    }

    function test_removed_selectors_at_account_and_relay() public {
        address acct = factory.createAccount(_cfg(0));
        vm.deal(acct, 1 ether);
        // Frozen ABI selectors for old grant, revoke, policy and execution paths.
        bytes4[9] memory retired = [
            bytes4(0xb32d9862),
            0x7b82f836,
            0xac1cf3cd,
            0xae17dcba,
            0x1fa5d6a4,
            0x859fca06,
            0x3401cde8,
            0x4458d119,
            0x962df780
        ];
        for (uint256 i; i < retired.length; ++i) {
            bytes memory data = abi.encodePacked(retired[i], new bytes(640));
            (bool ok,) = acct.call(data);
            assertFalse(ok);
            MisakaPqEntryPoint.UserOp[] memory ops = _op(acct, "", data);
            vm.expectRevert("EP: only executeRoot");
            entryPoint.handleOps(ops);
        }
        assertEq(acct.balance, 1 ether);
        assertEq(MisakaPqSmartAccount(payable(acct)).rootNonce(), 0);
    }

    function test_relay_rejects_foreign_deployment_and_replaced_code() public {
        address other = new MisakaPqAccountFactory().createAccount(_cfg(1));
        MisakaPqEntryPoint.UserOp[] memory ops = _op(other, "", _executeRootCall());
        vm.expectRevert("EP: unrecognized account");
        entryPoint.handleOps(ops);
        address acct = factory.createAccount(_cfg(1));
        vm.etch(acct, address(target).code);
        assertFalse(factory.isAccount(acct));
        ops[0].account = acct;
        vm.expectRevert("EP: unrecognized account");
        entryPoint.handleOps(ops);
        vm.expectRevert("Factory: unrecognized code");
        factory.createAccount(_cfg(1));
    }

    function test_relay_only_deploys_declared_config_via_fixed_factory() public {
        address acct = factory.getAddress(_cfg(9));
        bytes memory create = abi.encodeCall(factory.createAccount, (_cfg(9)));
        bytes memory init = abi.encodePacked(address(factory), create);
        MisakaPqEntryPoint.UserOp[] memory ops =
            _op(acct, abi.encodePacked(address(target), create), _executeRootCall());
        vm.expectRevert("EP: unknown factory");
        entryPoint.handleOps(ops);
        ops[0].initCode = abi.encodePacked(init, hex"00");
        vm.expectRevert("EP: invalid initCode length");
        entryPoint.handleOps(ops);
        ops[0].initCode = abi.encodePacked(address(factory), abi.encodeCall(factory.getAddress, (_cfg(9))));
        vm.expectRevert("EP: invalid deploy selector");
        entryPoint.handleOps(ops);
        ops[0].initCode = init;
        ops[0].account = factory.getAddress(_cfg(10));
        vm.expectRevert("EP: account address mismatch");
        entryPoint.handleOps(ops);
        assertEq(acct.code.length, 0);
        assertFalse(factory.isAccount(acct));
    }

    function test_prior_deployment_preserves_signed_operation_and_rejects_wrong_config() public {
        address acct = factory.getAddress(_cfg(6));
        bytes memory init = abi.encodePacked(address(factory), abi.encodeCall(factory.createAccount, (_cfg(6))));
        MisakaPqEntryPoint.UserOp[] memory ops = _op(acct, init, _executeRootCall());
        factory.createAccount(_cfg(6));
        entryPoint.handleOps(ops);
        assertEq(MisakaPqSmartAccount(payable(acct)).rootNonce(), 1);
        ops[0].initCode = abi.encodePacked(address(factory), abi.encodeCall(factory.createAccount, (_cfg(7))));
        vm.expectRevert("EP: account address mismatch");
        entryPoint.handleOps(ops);
        assertEq(MisakaPqSmartAccount(payable(acct)).rootNonce(), 1);
        assertFalse(factory.isAccount(factory.getAddress(_cfg(7))));
    }

    function test_invalid_batch_rolls_back_deployment_and_registration() public {
        address acct = factory.getAddress(_cfg(6));
        bytes memory init = abi.encodePacked(address(factory), abi.encodeCall(factory.createAccount, (_cfg(6))));
        MisakaPqEntryPoint.UserOp[] memory ops = new MisakaPqEntryPoint.UserOp[](2);
        ops[0] = MisakaPqEntryPoint.UserOp(acct, init, _executeRootCall());
        ops[1] = MisakaPqEntryPoint.UserOp(acct, "", hex"4458d119");
        vm.expectRevert("EP: only executeRoot");
        entryPoint.handleOps(ops);
        assertFalse(factory.isAccount(acct));
        assertEq(acct.code.length, 0);
    }
}
