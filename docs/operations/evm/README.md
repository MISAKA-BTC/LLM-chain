# operations / evm

文書の適用版・対象・採用状態を確認してください。配置は採用・有効化ではありません。

[総合入口](../../README.md) / [状態](../../STATUS.md)。

## 資料

- [connecting-ethereum-tooling.md](connecting-ethereum-tooling.md)
- [misaka-evm-flat-backend-runbook-v0.1.md](misaka-evm-flat-backend-runbook-v0.1.md)

### Offline preparation of a native PQ policy

Use `misaka wallet auth prepare manifest.json` to obtain the signing digest and signature contexts for enrollment, rotation, or emergency recovery. Confirm the network domain and the prior generation and commitment against the selected branch. The CLI operates offline and takes these inputs from the manifest.

An enrollment manifest has the following fields. Replace the placeholders with the kernel policy network domain and the 64-byte payload of the original native address, both in hex.

```json
{
  "operation": "register",
  "network_domain": "<128 hex digits>",
  "owner": "<128 hex digits>",
  "new_keys": "keys.bin",
  "require_both_for_spend": true
}
```

Public key files contain the binary ML-DSA-87 public key followed by the independent SLH-DSA-SHAKE-256s public key. Paths in the manifest resolve relative to that file. For `rotate` or `recover`, add a `prior` object with `generation`, `key_commitment`, `require_both_for_spend` and the old public key file path in `keys`. Emergency recovery preserves the spending policy.

Sign the 64 decoded digest bytes with the exact context strings returned by `prepare`. For enrollment, both enrolling keys sign. For rotation, both prior keys authorize and both new keys sign for possession. Emergency recovery uses the previously enrolled SLH key for authorization and both new keys for possession. In every dual signature file, place the ML signature first and the SLH signature second, in binary.

`misaka wallet auth assemble manifest.json --authorization auth.bin` verifies the signatures and prints the carrier payload in hex. Add `--possession possession.bin` for rotation or recovery. Assembly does not establish on-chain acceptance. Activation, address vacancy, the selected-branch policy and emergency freeze state are consensus checks.

In the launch candidate, funded lifecycle payloads are processed in UTXO acceptance order. Rotation and emergency recovery require a matching existing owner and policy generation. On an enabled profile, first enrollment also requires vacancy at the selected parent and during acceptance. EVM account state, native legacy POSITION and pending market settlements, system addresses, reviewed contracts and unspent bridge locks reserve their addresses. The node reconstructs deposit rights using the guarded virtual UTXO base and the selected-branch diff. A pending lock or settlement can be checked again in a later block after the original obligation clears.

The launch profile must also reserve legacy addresses with outstanding rights held in contract storage, including allowances and orders. Its sorted reservation list excludes both PQ enrollment and contract creation at those addresses. Before activation the migration inventory must be reconciled to the selected branch.

For legacy Solidity balances and allowances, run the offline reconciliation against a canonical Borsh `EvmStateSnapshot` and the EVM state root independently read from the selected block's verified execution header:

```sh
cargo run --locked -p kaspa-evm --example pq_legacy_mapping_inventory -- snapshot.borsh "$EVM_STATE_ROOT" layouts.txt openings.txt
```

Each reviewed layout line contains the runtime code hash, a 32-byte base slot, and its reviewed type. Use `address` for an address-keyed balance, `allowance` for a nested owner/spender allowance, `uint256` for a fixed scalar without address rights, and `addressValue` for a fixed slot containing one right holder. Fixed slots take no opening keys. Verify those interpretations against the deployed code and storage layout. Each opening line contains the contract address, base slot and the address keys in outer-to-inner order. Supply full-width hexadecimal words and addresses. Historical events and source records can supply candidate keys. The tool derives their Solidity storage slots, checks every nonzero slot against the authenticated snapshot and prints the deduplicated addresses in order only after complete coverage. Preserve its exit status and the selected block hash with the result.

Unknown layouts, including packed order records and proxy-specific layouts, need their own reviewed decoder. An unresolved slot causes failure. The output covers the supplied EVM storage and must be reconciled with EVM accounts, native POSITION, outstanding settlements and bridge locks for the same branch before preparing a public profile.

### Native UTXO signatures after enrollment

Use `misaka wallet auth spend spend.json` to prepare a detached signature. The JSON contains `network_domain`, the stable `owner`, a `policy` object with the same fields as the rotation manifest's `prior`, the native `transaction`, the ordered UTXO `entries` and the zero-based `input_index`. Obtain the prior outputs and active policy from the same selected branch. The input must set `sig_op_count` to one for the ordinary policy or two for the dual policy. Check the outputs, fee and outpoints before signing the printed 64-byte digest with its exact context. Pass `--authorization FILE` to verify the detached signature and print the witness for that input. For dual policy the file contains ML-DSA-87 followed by SLH-DSA-SHAKE-256s.

The witness starts with `LMCUTXO1` and opens both public keys. The native SIGHASH_ALL digest covers the spent output (including the full refund lock for a bridge refund), all output amounts and scripts, and the transaction payload. Its authorization also commits to the network, owner and current policy generation. The verifier resolves the selected-parent registry again at acceptance, including when another branch already checked the transaction's scripts. The refund deadline, fee, mass and maturity checks still apply.

At the PQ activation DAA, a native input with the exact 37,083-byte dual witness and two declared signature operations receives a dedicated size allowance. Other inputs retain the configured signature-script limit. The mempool applies the same witness shape at the virtual DAA. Block mass and cryptographic verification still apply. A freeze also stops ordinary ML-DSA funding inputs. Recovery payload verification by itself does not fund a post-freeze carrier. An independently authorized recovery transport remains a launch prerequisite.

At a pruning point with native spends, input validation uses the key generation at its selected parent. The point's own PALW snapshot may already contain later rotations or a freeze. For those spends the node first checks for a retained snapshot of the exact selected parent, then uses local chain history if needed. It verifies the reconstructed state against the pruning-point header using the commitment format at that parent. If local history is missing, the receiver requests the exact parent using the bounded compressed snapshot channel (protocol 107 or later). A donor can reverse the single pruning-point delta from its captured snapshot and check the result against its header. The receiver verifies the parent identity and commitment under its own rules, then uses the recovered registry only to validate spends inside the original UTXO import session. A donor missing the necessary delta can decline the request. UTXO import verifies them against the staged UTXO table before replacing the virtual view. A coinbase-only body has no input authorizations. Row-stream snapshot reception checks the witnessed PALW root and the restored state's collection inventory; the registry carries the complete owner, key generation, key commitment, signature policy and any scheduled freeze. Public cold bootstrap with a spend at the pruning point still requires end-to-end verification.
