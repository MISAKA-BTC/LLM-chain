// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

/// Fresh deployment only. The root, vault and ERC-1271 preimages are unchanged.
/// Existing deployments keep their own bytecode, storage and CREATE2 addresses.
contract MisakaPqSmartAccount {
    // --- F003 (ML-DSA-87 verify precompile) ---
    address internal constant F003 = address(0x0000000000000000000000000000000000F003);
    uint8 internal constant F003_VERSION_PREA_ROOT = 0x02;
    bytes internal constant OP_DOMAIN = "MISAKA_PQ_EXECUTE_ROOT_V1";
    /// Vault-Owner op preimage domain (distinct from OP_DOMAIN so a vault signature can
    /// never be replayed as an executeRoot op, and vice versa).
    bytes internal constant VAULT_DOMAIN = "MISAKA_PQ_VAULT_ADMIN_V1";
    uint8 internal constant VAULT_OP_ROTATE = 0;
    uint8 internal constant VAULT_OP_FREEZE = 1;
    uint8 internal constant VAULT_OP_UNFREEZE = 2;
    bytes4 internal constant ERC1271_MAGIC = 0x1626ba7e;
    bytes4 internal constant ERC1271_INVALID = 0xffffffff;
    /// Fixed gas added to the account-measured execution gas when reimbursing a relayer
    /// (§16.3), approximating the unmeasured intrinsic + calldata + EntryPoint-dispatch
    /// + the reimbursement transfer itself. The signed `maxRelayerFee` is the HARD cap,
    /// so this approximation can never cause an overpayment beyond what the op authorized.
    uint256 internal constant FEE_OVERHEAD_GAS = 40_000;

    // --- root identity ---
    /// Vault Owner: the IMMUTABLE, offline COLD recovery anchor (64-byte ML-DSA-87
    /// address payload). Authorizes operational-root ROTATION, FREEZE and UNFREEZE
    /// via `vaultExecute` — NOT day-to-day ops. Set once at deploy.
    bytes32 public immutable vaultOwnerPayloadHi;
    bytes32 public immutable vaultOwnerPayloadLo;
    uint64 public immutable accountVersion;

    // --- mutable ---
    bytes32 public operationalRootPayloadHi;
    bytes32 public operationalRootPayloadLo;
    /// Strictly-increasing root operation counter (replay + reentrancy guard).
    uint64 public rootNonce;
    /// Strictly-increasing Vault-Owner operation counter (rotate/freeze/unfreeze).
    uint64 public vaultNonce;
    uint64 public rootEpoch;
    bool public frozen;

    event RootExecuted(uint64 indexed nonce, address indexed target, uint256 value, bool success);
    event OperationalRootRotated(uint64 indexed newRootEpoch);
    event FrozenSet(bool frozen);

    constructor(
        bytes32 vaultOwnerPayloadHi_,
        bytes32 vaultOwnerPayloadLo_,
        bytes32 operationalRootPayloadHi_,
        bytes32 operationalRootPayloadLo_,
        uint64 accountVersion_
    ) {
        vaultOwnerPayloadHi = vaultOwnerPayloadHi_;
        vaultOwnerPayloadLo = vaultOwnerPayloadLo_;
        operationalRootPayloadHi = operationalRootPayloadHi_;
        operationalRootPayloadLo = operationalRootPayloadLo_;
        accountVersion = accountVersion_;
    }

    receive() external payable {}

    // ------------------------------------------------------------------ root path

    /// The exact bytes the ML-DSA root signature commits to (via F003's internal
    /// keyed-BLAKE2b-512). Fixed widths so an off-chain signer reproduces it
    /// byte-for-byte: domain ‖ chainId(32) ‖ account(20) ‖ version(8) ‖ nonce(8) ‖
    /// validAfter(8) ‖ validUntil(8) ‖ maxRelayerFee(32) ‖ target(20) ‖ value(32) ‖
    /// callData. `maxRelayerFee` is signed so a relayer can never claim a fee the user
    /// did not authorize for THIS op.
    function _opPreimage(
        address target,
        uint256 value,
        bytes calldata callData,
        uint64 validAfterBlock,
        uint64 validUntilBlock,
        uint64 nonce,
        uint256 maxRelayerFee
    ) internal view returns (bytes memory) {
        return abi.encodePacked(
            OP_DOMAIN,
            uint256(block.chainid),
            address(this),
            accountVersion,
            nonce,
            validAfterBlock,
            validUntilBlock,
            maxRelayerFee,
            target,
            value,
            callData
        );
    }

    function _verify(bytes32 hi, bytes32 lo, bytes calldata pk, bytes calldata sig, bytes memory preimage)
        internal
        view
        returns (bool)
    {
        bytes memory input = abi.encodePacked(F003_VERSION_PREA_ROOT, hi, lo, pk, sig, preimage);
        (bool ok, bytes memory result) = F003.staticcall(input);
        return ok && result.length == 32 && abi.decode(result, (uint256)) == 1;
    }

    /// Execute one root operation authorized by an ML-DSA-87 signature (F003 v0x02).
    function executeRoot(
        address target,
        uint256 value,
        bytes calldata callData,
        uint64 validAfterBlock,
        uint64 validUntilBlock,
        uint64 nonce,
        bytes calldata publicKey,
        bytes calldata signature,
        uint256 maxRelayerFee
    ) external returns (bytes memory) {
        uint256 gasStart = gasleft();
        require(!frozen, "PQ: account frozen");
        require(nonce == rootNonce, "PQ: bad nonce");
        require(block.number >= validAfterBlock && block.number <= validUntilBlock, "PQ: outside validity window");
        require(publicKey.length == 2592 && signature.length == 4627, "PQ: bad key/sig length");

        bytes memory preimage =
            _opPreimage(target, value, callData, validAfterBlock, validUntilBlock, nonce, maxRelayerFee);
        require(
            _verify(operationalRootPayloadHi, operationalRootPayloadLo, publicKey, signature, preimage),
            "PQ: ml-dsa root auth failed"
        );

        rootNonce = nonce + 1; // effects before interaction (replay + reentrancy guard)

        (bool success, bytes memory result) = target.call{value: value}(callData);
        require(success, "PQ: target call reverted");
        emit RootExecuted(nonce, target, value, success);
        _reimburseRelayer(gasStart, maxRelayerFee);
        return result;
    }

    // ---------------------------------------------------------------- vault owner

    /// The bytes the Vault-Owner ML-DSA signature commits to (via F003's keyed
    /// BLAKE2b). Distinct VAULT_DOMAIN ⇒ a vault signature can never be replayed as
    /// an executeRoot op. Fixed widths so an off-chain signer reproduces it exactly.
    function _vaultPreimage(uint8 opType, bytes32 newRootHi, bytes32 newRootLo, uint64 vNonce)
        internal
        view
        returns (bytes memory)
    {
        return abi.encodePacked(
            VAULT_DOMAIN, uint256(block.chainid), address(this), accountVersion, vNonce, opType, newRootHi, newRootLo
        );
    }

    /// The vault can rotate the operational root or freeze and unfreeze the account.
    /// It remains available while the account is frozen.
    function vaultExecute(
        uint8 opType,
        bytes32 newRootHi,
        bytes32 newRootLo,
        uint64 vNonce,
        bytes calldata publicKey,
        bytes calldata signature
    ) external {
        require(vNonce == vaultNonce, "PQ: bad vault nonce");
        require(publicKey.length == 2592 && signature.length == 4627, "PQ: bad key/sig length");

        bytes memory preimage = _vaultPreimage(opType, newRootHi, newRootLo, vNonce);
        require(
            _verify(vaultOwnerPayloadHi, vaultOwnerPayloadLo, publicKey, signature, preimage),
            "PQ: ml-dsa vault auth failed"
        );

        vaultNonce = vNonce + 1; // effects before any state change

        if (opType == VAULT_OP_ROTATE) {
            require(newRootHi != bytes32(0) || newRootLo != bytes32(0), "PQ: zero operational root");
            operationalRootPayloadHi = newRootHi;
            operationalRootPayloadLo = newRootLo;
            rootEpoch += 1;
            emit OperationalRootRotated(rootEpoch);
        } else if (opType == VAULT_OP_FREEZE) {
            frozen = true;
            emit FrozenSet(true);
        } else if (opType == VAULT_OP_UNFREEZE) {
            frozen = false;
            emit FrozenSet(false);
        } else {
            revert("PQ: unknown vault op");
        }
    }

    /// Only a fixed-size operational-root public key and ML-DSA-87 signature are admissible.
    function isValidSignature(bytes32 hash, bytes calldata signature) external view returns (bytes4) {
        if (frozen || signature.length != 2592 + 4627) return ERC1271_INVALID;
        bytes memory preimage = abi.encodePacked("MISAKA_PQ_ERC1271_V1", uint256(block.chainid), address(this), hash);
        bool valid =
            _verify(operationalRootPayloadHi, operationalRootPayloadLo, signature[:2592], signature[2592:], preimage);
        return valid ? ERC1271_MAGIC : ERC1271_INVALID;
    }

    /// Reimburse only within the signed cap and the remaining account balance.
    function _reimburseRelayer(uint256 gasStart, uint256 maxRelayerFee) internal returns (uint256 fee) {
        if (maxRelayerFee == 0) {
            return 0;
        }
        uint256 cost = (gasStart - gasleft() + FEE_OVERHEAD_GAS) * tx.gasprice;
        fee = cost < maxRelayerFee ? cost : maxRelayerFee;
        // Best-effort: cap at the remaining balance so an op that legitimately spends
        // the account down to < fee (its own signed value-forward) is NOT bricked at the
        // fee step. Never exceeds the signed cap; underpays only when funds ran out.
        uint256 bal = address(this).balance;
        if (fee > bal) {
            fee = bal;
        }
        if (fee == 0) {
            return 0;
        }
        (bool ok,) = tx.origin.call{value: fee}("");
        require(ok, "PQ: relayer reimbursement failed");
    }
}
