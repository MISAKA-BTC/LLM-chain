// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {MisakaPqSmartAccount} from "./MisakaPqSmartAccount.sol";

/// CREATE2 for fresh root accounts. The exact creation code is part of the address.
/// Pin the deployed runtime including constructor-specific immutables.
contract MisakaPqAccountFactory {
    bytes internal constant SALT_DOMAIN = "MISAKA_PQ_ACCOUNT_V1";

    mapping(address => bytes32) private deployedCodeHash;

    function isAccount(address account) public view returns (bool) {
        return account.code.length != 0 && deployedCodeHash[account] == account.codehash;
    }

    event AccountCreated(
        address indexed account,
        bytes32 vaultOwnerPayloadHi,
        bytes32 operationalRootPayloadHi,
        uint64 accountVersion,
        uint256 accountIndex
    );

    /// A PQ account's root identity (the account constructor args) + sub-account index.
    struct AccountConfig {
        bytes32 vaultOwnerPayloadHi;
        bytes32 vaultOwnerPayloadLo;
        bytes32 operationalRootPayloadHi;
        bytes32 operationalRootPayloadLo;
        uint64 accountVersion;
        uint256 accountIndex;
    }

    /// Deploy (or return the existing) PQ account for the given identity.
    function createAccount(AccountConfig calldata cfg) external returns (address account) {
        bytes32 salt = _salt(cfg);
        account = _computeAddress(salt, cfg);
        if (account.code.length > 0) {
            require(isAccount(account), "Factory: unrecognized code");
            return account;
        }
        MisakaPqSmartAccount deployed = new MisakaPqSmartAccount{salt: salt}(
            cfg.vaultOwnerPayloadHi,
            cfg.vaultOwnerPayloadLo,
            cfg.operationalRootPayloadHi,
            cfg.operationalRootPayloadLo,
            cfg.accountVersion
        );
        require(address(deployed) == account, "Factory: address mismatch");
        deployedCodeHash[account] = account.codehash;
        emit AccountCreated(
            account, cfg.vaultOwnerPayloadHi, cfg.operationalRootPayloadHi, cfg.accountVersion, cfg.accountIndex
        );
    }

    /// The deterministic address an account WOULD have (deployed or not).
    function getAddress(AccountConfig calldata cfg) external view returns (address) {
        return _computeAddress(_salt(cfg), cfg);
    }

    function _salt(AccountConfig calldata cfg) internal pure returns (bytes32) {
        return keccak256(
            abi.encodePacked(
                SALT_DOMAIN,
                cfg.vaultOwnerPayloadHi,
                cfg.vaultOwnerPayloadLo,
                cfg.operationalRootPayloadHi,
                cfg.operationalRootPayloadLo,
                cfg.accountVersion,
                cfg.accountIndex
            )
        );
    }

    function _computeAddress(bytes32 salt, AccountConfig calldata cfg) internal view returns (address) {
        bytes32 initCodeHash = keccak256(
            abi.encodePacked(
                type(MisakaPqSmartAccount).creationCode,
                abi.encode(
                    cfg.vaultOwnerPayloadHi,
                    cfg.vaultOwnerPayloadLo,
                    cfg.operationalRootPayloadHi,
                    cfg.operationalRootPayloadLo,
                    cfg.accountVersion
                )
            )
        );
        return address(uint160(uint256(keccak256(abi.encodePacked(bytes1(0xff), address(this), salt, initCodeHash)))));
    }
}
