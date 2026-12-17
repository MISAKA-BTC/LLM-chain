# Release process

> **適用時期の現行方針（2026-10-17 文書化）:** RFC-0003 の画像・動画と RFC-0004 のモデル改善は **mainnet 後へ延期・当面無効**。初期 mainnet の必須実装・提供・有効化に含めず、mainnet 開始による自動有効化もしない。共有のテキスト・固定登録・検証・会計は維持する。過去の Status・実装・試験・全面有効化計画はこの範囲の有効化承認ではない。[正式な範囲・無効化要求・再開条件](../../governance/post-mainnet-scope.md)。今回 node コードは変更しておらず、runtime の無効化は未確認。
> 旧「全 RFC 完成」条件から延期範囲の肯定的完成・性能評価を外す。ただし対象経路の閉鎖確認、共有コードがテキスト・合意・認証・会計・回復に及ぼす問題は免除しない。

## Testnet12 の移行と復元

2026年12月13日現在の[公開配布物と実効設定](../../getting-started/run-node.md)を基準にします。[次版の発効条件](release-notes-pending.md)が成立するまで、稼働版とその設定を維持します。

1. 更新前に4台の同じ選択点を固定し、genesis、params、schedule、親、DAA、Blue、PALW・UTXO commitment、未決義務を記録します。署名処理を停止し、各台の正常停止後にDB、設定、起動引数、旧バイナリ、鍵、署名・支出記録、期限付き資料と予約を保全します。鍵と非公開の記録は配布物に含めません。
2. 複製で旧版復元と候補への移行を確認します。再起動、再編、Pruned・Archivalの初回同期、元契約の再生、未決Court・担保・報酬を照合します。旧版との混在可否も確認します。
3. 確定したソース、配布物と設定のSHA-256、発効親と境界、復旧可能範囲を同じリリース記録に固定します。配備後は実行中のバイナリと設定、同期、選択枝と状態を4台で再確認します。発効前後の観測は分けます。
4. 不一致時は署名と送信を止め、対象台の状態と証跡を保全します。旧版の検証可能範囲内に限って対応する停止時コピーを復元します。新規則の適用後は対応版で正規履歴を再同期します。古い署名記録で上書きせず、送信結果不明の取引はTxID・UTXOと選択枝で確認します。

### 配布中の testnet12-palw-24618 の起動確認

[配布物の照合と展開](../../getting-started/run-node.md)を済ませた Linux x86-64 で、リポジトリ直下から実行します。配布物のディレクトリを `DIST` に指定します。起動前に配布版の SHA-256 を確認してください。

```bash
python3 scripts/release/misaka-release-smoke.py \
  --kaspad "${DIST:?}/kaspad" --profile-dir "$DIST" \
  --release-json docs/evidence/palw/testnet12-palw-24618-profile.json \
  --platform linux-x86_64 --out "$DIST/t12-24618-identity.json"
```

[この版専用の照合値](../../evidence/palw/testnet12-palw-24618-profile.json)は公開4台のネットワーク識別子と配布中の外部設定・クラス宣言3件のハッシュを固定しています。検査は一時ディレクトリで起動し、起動ログのネットワーク、合意パラメータとスケジュールの識別子を照合して終了します。[Linuxの照合結果](../../evidence/palw/testnet12-palw-24618-linux-identity.json)の最終境界は DAA 24,618 です。genesis、初回同期、報酬決済、次の境界の発効は別途確認します。次版にこの照合値を転用しません。

## 配布パイプラインの設計と過去の手順

以下の汎用パイプラインの説明には提案と過去の実績が含まれます。公開Testnet12の同梱物と有効な識別子は対象タグの配布記録で確認してください。

## 1. Versions (proposed)

| tag | meaning |
|---|---|
| `v0.9.0-rc.N` | release candidate. Consensus is frozen. After `rc.1`, a consensus rule changes only to fix a Critical safety issue, and that change is a new `rc.N+1` |
| `v1.0.0` | the mainnet release. Genesis and parameters are final |
| `testnet-main-<sha>` | legacy testnet builds (testnet-11 and earlier), kept for history |

A consensus rule change after `rc.1` is recorded in [mainnet-readiness.md](mainnet-readiness.md)
with its fence height and the finding that forced it, and the soak clock restarts.

## 2. Cutting a release (maintainers)

1. Everything is green on the commit: `bash scripts/ci-gates.sh` locally and the `Tests` workflow
   in CI.
2. **`release.json` declares the release's identity**: the network, the consensus params
   fingerprint and schedule id every binary must print, the genesis, and whether consensus is
   frozen. It is the only place the workflow reads these from. When a re-pin moves the
   fingerprint, or the release targets another network (`testnet-12` → `mainnet`), this file
   changes in the same PR. A stale value fails the release: every platform's smoke start compares
   what its binary prints against the file.
3. **Dry-run the release on that exact commit.** Run *Build and upload assets* from the Actions tab
   (`workflow_dispatch`) on the branch that holds the commit. It runs every job below and
   publishes nothing. The files are named `dryrun-<run number>` and kept as workflow artifacts.
   The `verify` job then checks them the way a user would. Tag only a commit whose dry run is
   green, and put the dry run's link in the release notes.
4. Make a **signed, annotated tag** (`git tag -s`, or SSH signing with `gpg.format ssh`), and
   push it:

   ```bash
   git tag -s v0.9.0-rc.1 -m "v0.9.0-rc.1"
   git push origin v0.9.0-rc.1
   ```

5. Publish a GitHub release for the tag, with **pre-release** ticked for an RC. Publishing starts
   `deploy.yaml`:

   | job | produces |
   |---|---|
   | `build` (x86_64 Linux, static musl) | `rusty-kaspa-<tag>-linux-amd64.zip`, `components-x86_64-unknown-linux-musl.json` |
   | `build` (ARM64 Linux, glibc ≥ 2.39) | `rusty-kaspa-<tag>-linux-arm64.zip`, `components-aarch64-unknown-linux-gnu.json` |
   | `build` (x86_64 Windows) | `rusty-kaspa-<tag>-win64.zip`, `components-x86_64-pc-windows-msvc.json` |
   | `build` (ARM64 macOS) | `rusty-kaspa-<tag>-osx.zip`, `components-aarch64-apple-darwin.json` |
   | `build-wasm` | `kaspa-wasm32-sdk-<tag>.zip` |
   | `sign` | `RELEASE-INFO.json`, `SHA256SUMS`, `SHA256SUMS.sigstore.json`, `misakas-<tag>.spdx.json`, and a provenance attestation for every file |
   | `verify` | nothing. It downloads the release from a clean runner and checks the signature, every checksum and every attestation |

   Every `build` leg smoke-starts its own `kaspad` on the network in `release.json`
   (`scripts/release/misaka-release-smoke.py`), and fails unless the binary prints the declared
   fingerprint and schedule id. `sign` writes `RELEASE-INFO.json` from what the binaries printed
   (`scripts/release/misaka-release-info.py`), and fails if two platforms printed different identities.
   The run's summary page shows the same table.

   Nothing reaches the GitHub release until `sign` has passed. Then all of it is uploaded at
   once. `sign` needs every build leg, so if one platform fails, nothing is signed or published.
   Fix the leg and re-run the failed jobs. The source archives come from GitHub's own release
   page.

6. Update [Current network](https://github.com/MISAKA-BTC/misakas/blob/f839ef0dc0307b58ed6cc280e631b1e1d34f733c/docs/history/documentation/2026-10-17/README.md#current-network--testnet-12) and
   [mainnet-readiness.md](mainnet-readiness.md) in the same PR as the release notes.

`RELEASE-INFO.json` looks like this. Nothing in it is typed into the workflow:

```json
{
  "schema": "misaka/release-info/v1",
  "release_tag": "v0.9.0-rc.1",
  "git_commit": "<sha>",
  "rust_toolchain": "rustc 1.93.0",
  "network": "testnet-12",
  "consensus_frozen": false,
  "consensus_params_fingerprint": "<printed by every platform's kaspad>",
  "consensus_schedule_id": "<printed>",
  "fence_schedule": ["1000"],
  "genesis_declared": "<from release.json>",
  "platforms": ["aarch64-apple-darwin", "aarch64-unknown-linux-gnu", "x86_64-pc-windows-msvc", "x86_64-unknown-linux-musl"],
  "identity_verified_on_every_platform": true
}
```

## 3. Verifying a release (users)

```bash
TAG=v0.9.0-rc.1
gh release download "$TAG" --repo MISAKA-BTC/misakas

# 0. what the release is: network, fingerprint, commit
cat RELEASE-INFO.json

# 1. the checksum file was signed by this repository's release workflow, at a tag
cosign verify-blob SHA256SUMS \
  --bundle SHA256SUMS.sigstore.json \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-identity-regexp '^https://github\.com/MISAKA-BTC/misakas/\.github/workflows/deploy\.yaml@refs/tags/'

# 2. the files you downloaded are the files it lists
sha256sum --check --ignore-missing SHA256SUMS

# 3. (optional) GitHub's provenance attestation for one file
gh attestation verify rusty-kaspa-$TAG-linux-amd64.zip --repo MISAKA-BTC/misakas

# 4. the tag itself is signed
git verify-tag "$TAG"
```

Then start the node and compare its fingerprint and fence schedule with the release notes. A
binary whose signature checks out can still be on the wrong network. Those two lines are the check
that it is on the right one.

## 4. What is not covered yet

- **Reproducible builds are not checked by CI.** The release is signed as built by the workflow.
  Nothing yet rebuilds it independently and compares bytes. testnet-12's local release build did
  match across two checkouts ([t12 launch note](https://github.com/MISAKA-BTC/misakas/blob/f839ef0dc0307b58ed6cc280e631b1e1d34f733c/docs/history/networks/testnet-12/t12-launch-2026-09-25.md)).
- **The ARM64 Linux leg has not run yet.** It is a native glibc build on `ubuntu-24.04-arm`. Its
  first test is the first dry run, not a release.
- **The SBOM describes the source tree** (the Cargo dependency graph), not a scan of each binary.

## 5. T12更新候補の隔離リハーサル

1. 最終ソースの40桁commit、作業ツリーとCargo.lock、toolchain、target、feature、各成果物のSHA-256を記録する。配布用の通常featureでビルドし、Linux x86_64のネイティブ環境で実行する。起動時のgenesis、parameter ID、schedule ID、境界を採択記録と照合し、隔離専用時計・source・試験用資金や容量設定の混入を検査する。
2. 公開T12の保存済み正規履歴を隔離した環境で開く。旧バイナリ・設定・起動引数と更新前の選択tip、DAA、UTXO・PALW・EVMのcommitmentを記録する。元のClaim・Ticket・Court期限と予約、Bond、TB1、MAD2、POSITION、報酬予約を照合する。旧契約の処理に必要なDB、署名journal、share曝露記録を保全する。
3. 同じ履歴で旧版から候補へ切り替え、採択済み境界の直前・境界・直後で新規受付を確認する。既受理の契約は元の版・期限で履行できることを確認する。同じ選択tipで4ノードの資産・未決義務・状態rootを比較し、restart、reorg、pruned・archival IBD後にも照合する。保存履歴が欠落した区間は未検証として記録する。
4. 不一致が出た場合は該当ノードとworkerの署名・送信を停止し、障害発生時点のDB、ログ、署名journalを保全する。境界前は互換性を検証済みの旧版・設定・保存DBから復元し、署名journalとshare曝露記録は最新世代を使う。境界後は発効済み契約を扱える候補で正規履歴を再生する。旧版で境界後のDBを開く場合は、別途検証済みの互換手順を使う。4ノードで選択枝・資産・責任が一致してからworkerを再開する。
5. 更新と復旧の開始・終了tip、試験結果、実行バイナリのSHA-256、発効境界、残存リスクを[PLANS.md](../../../PLANS.md)に記録する。G01〜G15の合格を公開判断の前提とし、公開への配備・発効・署名送信は別途承認を得て行う。
