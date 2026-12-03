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

In the launch candidate, funded lifecycle payloads are processed in UTXO acceptance order. Rotation and emergency recovery require a matching existing owner and policy generation. Ordinary-block enrollment is still closed while the exact-branch vacancy check for prior EVM and native rights is being integrated. The virtual deposit-lock index alone describes the current virtual UTXO set and cannot establish vacancy on a different branch.
