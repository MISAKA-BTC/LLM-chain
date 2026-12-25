# PREA root account for isolated verification

This source is for fresh isolated deployments only. See [RFC-0001 §10.5](../../../../docs/rfc/0001-principles-and-governance.md) and [RFC-0020 §11](../../../../docs/rfc/0020-devnet-release-and-migration.md). No public activation or contract migration is implied.

## Supported calls

- `executeRoot` checks the operational ML-DSA-87 key through F003 version 2, the signed call, validity window, nonce and fee cap. The root operation domain remains `MISAKA_PQ_EXECUTE_ROOT_V1`.
- `vaultExecute` rotates the operational root or changes the frozen flag using the immutable vault owner's key and the separate `MISAKA_PQ_VAULT_ADMIN_V1` domain.
- `isValidSignature` accepts only a 2,592-byte operational public key and 4,627-byte signature over the existing ERC-1271 preimage. A frozen account returns the invalid magic value. Session signatures and the former tagged envelopes have no dispatch path.
- `handleOps` relays only `executeRoot`. Use the EntryPoint's `factory()` for address calculation and deployment. A supplied deployment must identify that factory, its exact create selector and the matching configuration even if another party already deployed the account. The factory records each deployed runtime hash, including constructor-specific immutables. Batch failure rolls back the whole transaction.

The new creation code changes CREATE2 addresses. Derive the new address before signing. Existing deployments, including funds, pending grants and authorizations, require their original history and an explicit migration inventory. Do not replace their code or assume they are covered by the new checks. The previous source and test fixtures are available at Git commit `4bcb37eecc96efa4e06bca711c460fbc85ebe7bb`.

The CLI feature `prea` provides `misaka prea sign-root` without the legacy EOA signing dependencies. The existing `evm-send` feature also includes this command. An unscheduled F003 gate refuses signing. The CLI checks the network and DAA. It cannot attest that an address is an approved deployment.

This template exercises the existing F003 preimages. It does not implement ordinary Account/EVM Falcon-padded-512 transactions, high-protection dual signatures, a chain-wide approved-code registry or owner migration. Persistent CREATE and CREATE2 remain subject to the node's stricter policy. Eligibility of callees, relayer reimbursements, permit and bridge authorization must be checked by the chain before activation.

## Local tests

Use solc 0.8.28 with the checked-in Foundry profile and forge-std v1.9.4. Run `./build.sh` for the first setup or `forge test --offline -vv` when the pinned dependencies are installed. Foundry mocks the F003 precompile. Tests compare the complete input for root, vault and ERC-1271, check the old selector and envelope refusals, and cover deterministic deployment, relaying and rollback.

From the repository root, run `python3 -B scripts/verify/t13-route-audit.py --forge` to compare compiled selectors. The CLI test `sign_root_output_verifies_through_real_f003` checks the signer against the Rust F003 implementation. These separate checks do not exercise the full chain.
