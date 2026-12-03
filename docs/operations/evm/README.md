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

### Native UTXO signatures after enrollment

Use `misaka wallet auth spend spend.json` to prepare a detached signature. The JSON contains `network_domain`, the stable `owner`, a `policy` object with the same fields as the rotation manifest's `prior`, the native `transaction`, the ordered UTXO `entries` and the zero-based `input_index`. Obtain the prior outputs and active policy from the same selected branch. The input must set `sig_op_count` to one for the ordinary policy or two for the dual policy. Check the outputs, fee and outpoints before signing the printed 64-byte digest with its exact context. Pass `--authorization FILE` to verify the detached signature and print the witness for that input. For dual policy the file contains ML-DSA-87 followed by SLH-DSA-SHAKE-256s.

The witness starts with `LMCUTXO1` and opens both public keys. The native SIGHASH_ALL digest covers the spent output (including the full refund lock for a bridge refund), all output amounts and scripts, and the transaction payload. Its authorization also commits to the network, owner and current policy generation. The verifier resolves the selected-parent registry again at acceptance, including when another branch already checked the transaction's scripts. The refund deadline, fee, mass and maturity checks still apply.

At the PQ activation DAA, a native input with the exact 37,083-byte dual witness and two declared signature operations receives a dedicated size allowance. Other inputs retain the configured signature-script limit. The mempool applies the same witness shape at the virtual DAA. Block mass and cryptographic verification still apply. A freeze also stops ordinary ML-DSA funding inputs. Recovery payload verification by itself does not fund a post-freeze carrier. An independently authorized recovery transport and pruned-node recovery of the required parent registry remain launch prerequisites.
