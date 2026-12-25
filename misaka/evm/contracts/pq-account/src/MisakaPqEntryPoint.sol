// SPDX-License-Identifier: MIT
pragma solidity 0.8.28;

import {MisakaPqSmartAccount} from "./MisakaPqSmartAccount.sol";
import {MisakaPqAccountFactory} from "./MisakaPqAccountFactory.sol";

/// Relays root calls only to accounts deployed by this EntryPoint's fixed factory.
/// F003 authorization, nonce consumption and the signed fee cap remain account-side.
/// This deployment check does not replace the chain's code and owner policy.
contract MisakaPqEntryPoint {
    MisakaPqAccountFactory public immutable factory = new MisakaPqAccountFactory();

    struct UserOp {
        address account;
        /// Optional for deployed accounts. Otherwise factory(20) followed by createAccount(config).
        bytes initCode;
        bytes callData;
    }

    event OpHandled(address indexed account, bool deployed);

    function handleOps(UserOp[] calldata ops) external {
        for (uint256 i; i < ops.length; i++) {
            UserOp calldata op = ops[i];
            require(op.callData.length >= 4, "EP: calldata too short");
            require(bytes4(op.callData[:4]) == MisakaPqSmartAccount.executeRoot.selector, "EP: only executeRoot");
            bool deploy = op.account.code.length == 0;
            // The same CREATE2 may have completed between signature and delivery.
            // A supplied deployment must still identify this exact factory and account.
            if (deploy || op.initCode.length != 0) {
                require(op.initCode.length == 24 + 6 * 32, "EP: invalid initCode length");
                require(address(bytes20(op.initCode[:20])) == address(factory), "EP: unknown factory");
                require(bytes4(op.initCode[20:24]) == factory.createAccount.selector, "EP: invalid deploy selector");
                MisakaPqAccountFactory.AccountConfig memory cfg =
                    abi.decode(op.initCode[24:], (MisakaPqAccountFactory.AccountConfig));
                require(factory.createAccount(cfg) == op.account, "EP: account address mismatch");
            }
            require(factory.isAccount(op.account), "EP: unrecognized account");
            (bool ok,) = op.account.call(op.callData);
            require(ok, "EP: op reverted");
            emit OpHandled(op.account, deploy);
        }
    }
}
