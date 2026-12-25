// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {Test} from "forge-std/Test.sol";
import {MisakaPqSmartAccount} from "../src/MisakaPqSmartAccount.sol";

/// Mock F003 returning ABI `true` (32 bytes, last byte 0x01). Stateless so it is
/// safe under STATICCALL and works when `vm.etch`'d to 0x…F003.
contract MockF003True {
    fallback(bytes calldata) external returns (bytes memory) {
        return abi.encode(true);
    }
}

/// Mock F003 returning ABI `false`.
contract MockF003False {
    fallback(bytes calldata) external returns (bytes memory) {
        return abi.encode(false);
    }
}

/// A target the account calls; records the last call + can force a revert.
contract ExactF003 {
    bytes32 immutable expected;

    constructor(bytes memory input) {
        expected = keccak256(input);
    }

    fallback(bytes calldata input) external returns (bytes memory) {
        return abi.encode(keccak256(input) == expected);
    }
}

contract CallTarget {
    uint256 public lastValue;
    bool public shouldRevert;

    function ping(uint256 x) external payable returns (uint256) {
        lastValue = msg.value;
        require(!shouldRevert, "target revert");
        return x + 1;
    }

    function setRevert(bool r) external {
        shouldRevert = r;
    }

    receive() external payable {}
}

/// Logic tests for `executeRoot` with F003 MOCKED (real ML-DSA verify is exercised
/// by the Rust end-to-end test against an F003-activated harness — Foundry cannot
/// run the lattice precompile). Covers: happy path + value forward + nonce bump,
/// replay, wrong nonce, validity window, ML-DSA-false, inert-F003, target revert.
contract MisakaPqSmartAccountTest is Test {
    address internal constant F003 = address(0x0000000000000000000000000000000000F003);

    MisakaPqSmartAccount internal account;
    CallTarget internal target;

    bytes32 internal constant VAULT_HI = bytes32(uint256(0x7777));
    bytes32 internal constant VAULT_LO = bytes32(uint256(0x8888));
    bytes32 internal constant RP_HI = bytes32(uint256(0x1111)); // operational root
    bytes32 internal constant RP_LO = bytes32(uint256(0x2222));
    uint64 internal constant VERSION = 1;

    // The mock F003 ignores these; the REAL key/sig binding is the Rust e2e's job.
    bytes internal pubkey = new bytes(2592);
    bytes internal sig = new bytes(4627);

    function setUp() public {
        account = new MisakaPqSmartAccount(VAULT_HI, VAULT_LO, RP_HI, RP_LO, VERSION);
        target = new CallTarget();
        vm.deal(address(account), 100 ether);
    }

    function _etchTrue() internal {
        vm.etch(F003, address(new MockF003True()).code);
    }

    function _etchFalse() internal {
        vm.etch(F003, address(new MockF003False()).code);
    }

    function _exec(uint64 nonce) internal returns (bytes memory) {
        return account.executeRoot(
            address(target),
            1 ether,
            abi.encodeWithSelector(CallTarget.ping.selector, uint256(41)),
            0,
            type(uint64).max,
            nonce,
            pubkey,
            sig,
            0
        );
    }

    function test_executeRoot_happy_path() public {
        _etchTrue();
        assertEq(account.rootNonce(), 0);
        bytes memory ret = _exec(0);
        assertEq(abi.decode(ret, (uint256)), 42, "target returned x+1");
        assertEq(account.rootNonce(), 1, "nonce incremented");
        assertEq(target.lastValue(), 1 ether, "value forwarded");
    }

    function test_replay_same_nonce_reverts() public {
        _etchTrue();
        _exec(0);
        vm.expectRevert("PQ: bad nonce");
        _exec(0); // nonce is now 1; replaying 0 must fail
    }

    function test_wrong_nonce_reverts() public {
        _etchTrue();
        vm.expectRevert("PQ: bad nonce");
        _exec(5);
    }

    function test_outside_window_reverts() public {
        _etchTrue();
        vm.roll(1000);
        vm.expectRevert("PQ: outside validity window");
        account.executeRoot(address(target), 0, "", 0, 10, 0, pubkey, sig, 0);
    }

    function test_ml_dsa_false_reverts() public {
        _etchFalse();
        vm.expectRevert("PQ: ml-dsa root auth failed");
        _exec(0);
    }

    function test_inert_f003_reverts() public {
        // No code at F003 (inert): staticcall returns empty ⇒ the auth require fails.
        vm.expectRevert("PQ: ml-dsa root auth failed");
        _exec(0);
    }

    function test_target_revert_bubbles() public {
        _etchTrue();
        target.setRevert(true);
        vm.expectRevert("PQ: target call reverted");
        _exec(0);
    }

    function test_root_vault_and_erc1271_preimages_are_distinct_and_exact() public {
        bytes memory root = abi.encodePacked(
            "MISAKA_PQ_EXECUTE_ROOT_V1",
            uint256(block.chainid),
            address(account),
            VERSION,
            uint64(0),
            uint64(0),
            type(uint64).max,
            uint256(0),
            address(target),
            uint256(1 ether),
            abi.encodeCall(CallTarget.ping, (41))
        );
        bytes memory prefix = abi.encodePacked(hex"02", RP_HI, RP_LO, pubkey, sig);
        vm.etch(F003, address(new ExactF003(bytes.concat(prefix, root))).code);
        _exec(0);
        assertEq(account.rootNonce(), 1);
        bytes32 h = keccak256("domain");
        assertEq(account.isValidSignature(h, bytes.concat(pubkey, sig)), bytes4(0xffffffff));
        bytes memory erc = abi.encodePacked("MISAKA_PQ_ERC1271_V1", uint256(block.chainid), address(account), h);
        vm.etch(F003, address(new ExactF003(bytes.concat(prefix, erc))).code);
        assertEq(account.isValidSignature(h, bytes.concat(pubkey, sig)), bytes4(0x1626ba7e));
        vm.expectRevert("PQ: ml-dsa vault auth failed");
        _vault(1, 0, 0, 0);
        bytes memory vault = abi.encodePacked(
            hex"02",
            VAULT_HI,
            VAULT_LO,
            pubkey,
            sig,
            "MISAKA_PQ_VAULT_ADMIN_V1",
            uint256(block.chainid),
            address(account),
            VERSION,
            uint64(0),
            uint8(1),
            bytes32(0),
            bytes32(0)
        );
        vm.etch(F003, address(new ExactF003(vault)).code);
        _vault(1, 0, 0, 0);
        assertTrue(account.frozen());
    }

    function test_old_erc1271_envelopes_and_ec_signatures_are_invalid() public {
        _etchTrue();
        bytes32 digest = keccak256("old");
        assertEq(account.isValidSignature(digest, new bytes(65)), bytes4(0xffffffff));
        assertEq(account.isValidSignature(digest, bytes.concat(hex"53", new bytes(12 * 32))), bytes4(0xffffffff));
        assertEq(account.isValidSignature(digest, bytes.concat(pubkey, sig, hex"00")), bytes4(0xffffffff));
    }

    function test_noncanonical_precompile_return_fails_closed() public {
        vm.mockCall(F003, hex"02", abi.encode(uint256(257)));
        vm.expectRevert("PQ: ml-dsa root auth failed");
        _exec(0);
        vm.expectRevert("PQ: ml-dsa vault auth failed");
        _vault(1, 0, 0, 0);
        assertEq(account.isValidSignature(0, bytes.concat(pubkey, sig)), bytes4(0xffffffff));
        assertEq(account.rootNonce(), 0);
        assertEq(account.vaultNonce(), 0);
    }

    function test_erc1271_root_only() public {
        bytes memory s = abi.encodePacked(pubkey, sig); // 2592 + 4627
        _etchTrue();
        assertEq(account.isValidSignature(keccak256("hello"), s), bytes4(0x1626ba7e), "root sig valid via F003");
        _etchFalse();
        assertEq(account.isValidSignature(keccak256("hello"), s), bytes4(0xffffffff), "F003 false -> invalid");
        // wrong length -> invalid (and a 65-byte secp256k1 session sig is never 1271-valid).
        assertEq(account.isValidSignature(keccak256("hello"), hex"1234"), bytes4(0xffffffff), "bad length -> invalid");
    }

    function test_erc1271_root_blocked_while_frozen() public {
        bytes memory s = abi.encodePacked(pubkey, sig); // 2592 + 4627 root sig shape
        bytes32 h = keccak256("hello");
        _etchTrue();
        assertEq(account.isValidSignature(h, s), bytes4(0x1626ba7e), "root sig valid before freeze");
        _vault(1, bytes32(0), bytes32(0), 0); // FREEZE
        assertTrue(account.frozen());
        assertEq(account.isValidSignature(h, s), bytes4(0xffffffff), "QR-H08: root 1271 invalid while frozen");
        _vault(2, bytes32(0), bytes32(0), 1); // UNFREEZE
        assertFalse(account.frozen());
        assertEq(account.isValidSignature(h, s), bytes4(0x1626ba7e), "root sig valid again after unfreeze");
    }

    // ------------------------------------------------- vault owner: rotation/freeze

    function _vault(uint8 opType, bytes32 hi, bytes32 lo, uint64 vNonce) internal {
        account.vaultExecute(opType, hi, lo, vNonce, pubkey, sig); // mock F003 ignores key/sig
    }

    function test_freeze_and_unfreeze_operational_root() public {
        _etchTrue();
        _vault(1, 0, 0, 0);
        vm.expectRevert("PQ: account frozen");
        _exec(0);
        _vault(2, 0, 0, 1);
        _exec(0);
        assertEq(account.rootNonce(), 1);
    }

    function test_vault_rotation_changes_root() public {
        _etchTrue();
        _vault(0, bytes32(uint256(0x9999)), bytes32(uint256(0xAAAA)), 0);
        assertEq(account.rootEpoch(), 1);
        assertEq(account.operationalRootPayloadHi(), bytes32(uint256(0x9999)));
        assertEq(account.vaultNonce(), 1);
    }

    function test_vault_bad_nonce_reverts() public {
        _etchTrue();
        vm.expectRevert("PQ: bad vault nonce");
        _vault(1, bytes32(0), bytes32(0), 5);
    }

    function test_vault_auth_false_reverts() public {
        _etchFalse();
        vm.expectRevert("PQ: ml-dsa vault auth failed");
        _vault(1, bytes32(0), bytes32(0), 0);
    }

    function test_vault_rotate_zero_root_reverts() public {
        _etchTrue();
        vm.expectRevert("PQ: zero operational root");
        _vault(0, bytes32(0), bytes32(0), 0);
    }

    function test_vault_unknown_op_reverts() public {
        _etchTrue();
        vm.expectRevert("PQ: unknown vault op");
        _vault(9, bytes32(0), bytes32(0), 0);
    }

    function test_vault_can_rotate_while_frozen() public {
        _etchTrue();
        _vault(1, bytes32(0), bytes32(0), 0); // FREEZE
        assertTrue(account.frozen());
        // Anti-lockout: the Vault Owner can still ROTATE (and UNFREEZE) while frozen.
        _vault(0, bytes32(uint256(0x9999)), bytes32(uint256(0xAAAA)), 1); // ROTATE
        assertEq(account.rootEpoch(), 1, "rotated while frozen");
        assertTrue(account.frozen(), "still frozen after rotate");
    }
    // ----------------------------------------------- relayer fee reimbursement (§16.3)

    function test_executeRoot_reimburses_relayer_capped() public {
        _etchTrue();
        address relayer = address(0xCAFE);
        uint256 maxFee = 1000; // wei
        vm.txGasPrice(1e12); // true cost exceeds the cap
        bytes memory cd = abi.encodeWithSelector(CallTarget.ping.selector, uint256(1));
        uint256 before = relayer.balance;
        vm.prank(relayer, relayer); // msg.sender == tx.origin == relayer
        account.executeRoot(address(target), 0, cd, 0, type(uint64).max, 0, pubkey, sig, maxFee);
        assertEq(relayer.balance - before, maxFee, "root op reimburses relayer, capped at maxRelayerFee");
        assertEq(account.rootNonce(), 1, "op still executed");
    }

    function test_executeRoot_zero_fee_no_payment() public {
        _etchTrue();
        address relayer = address(0xCAFE);
        vm.txGasPrice(1e12);
        bytes memory cd = abi.encodeWithSelector(CallTarget.ping.selector, uint256(1));
        uint256 before = relayer.balance;
        vm.prank(relayer, relayer);
        account.executeRoot(address(target), 0, cd, 0, type(uint64).max, 0, pubkey, sig, 0);
        assertEq(relayer.balance, before, "no fee when maxRelayerFee == 0");
    }

    /// An op whose own value-forward drains the account below the fee is NOT bricked at
    /// the fee step — reimbursement is best-effort (capped at the remaining balance).
    function test_executeRoot_self_draining_op_not_bricked_by_fee() public {
        _etchTrue();
        address relayer = address(0xCAFE);
        vm.txGasPrice(1e12); // a fee would be due, but the op forwards the whole balance
        bytes memory cd = abi.encodeWithSelector(CallTarget.ping.selector, uint256(1));
        vm.prank(relayer, relayer);
        // forward the full 100 ether to the (payable) target, leaving nothing for the fee
        account.executeRoot(address(target), 100 ether, cd, 0, type(uint64).max, 0, pubkey, sig, 1 ether);
        assertEq(account.rootNonce(), 1, "op executed despite no balance left for the fee");
        assertEq(target.lastValue(), 100 ether, "value forwarded");
    }
}
