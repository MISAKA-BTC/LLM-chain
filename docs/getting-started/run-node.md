# Testnet-12 公開ノードの起動と照合

2026年12月13日時点の公開4台に対応する配布物は [`testnet12-palw-24618`](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-palw-24618) です。GitHubでは **Pre-release** と表示されます。自動選択の Latest は別の版を返すことがあります。ソースは `2b67d21d62e08d232139eed1afa4c9e1469e9e29`、対象は Linux x86-64 です。新しい候補の発効状況は[更新記録](../operations/releases/release-notes-pending.md)で確認してください。

> **新規同期に既知の障害があります。** 12月13日の空DB試験では公開2台に接続できましたが、初回同期中に受信上限を超え、DAA 0 で停止しました。以下は配布物と起動設定の確認用です。既存DBを消さず、同期完了と台帳の照合まで署名・送金を保留してください。[実測と更新状況](../operations/releases/release-notes-pending.md)

## 1. 配布物を検証する

GitHub CLI、Bash、GNU coreutils と tar がある環境で実行します。新規の作業用ディレクトリを使います。検査に失敗した場合はその場で中止してください。

```bash
set -euo pipefail
mkdir testnet12-palw-24618
cd testnet12-palw-24618
gh release download testnet12-palw-24618 --repo MISAKA-BTC/LLM-chain \
  -p kaspad -p profile.json -p class-declarations.tar.gz -p SHA256SUMS
echo '734b961dbd9f9ad115aeca8c73264dbfc56da3c5ec8efef633300a8c9c6884ac  SHA256SUMS' | sha256sum -c -
sha256sum -c SHA256SUMS
tar -xzf class-declarations.tar.gz
(cd declarations && sha256sum -c SHA256SUMS)
chmod u+x kaspad
```

| ファイル | SHA-256 |
| --- | --- |
| `kaspad` | `145099f419dcf57e74d34d84bc2fb0c23a0a0e4899b79007f63b1def8572d05a` |
| `profile.json` | `39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9` |
| `class-declarations.tar.gz` | `1eba32c028ec2c07637b9867b8dad5dee208ca6853ef6830c3dceddc370159f3` |

## 2. 新規ノードを起動する

同じディレクトリで実行します。この例は未使用の保存先を作ります。既存の運用ノードの更新には[移行・復元手順](../operations/releases/release-process.md)を使ってください。

```bash
set -euo pipefail
mkdir data
args=()
for file in declarations/*.declaration
do
  id=$(basename "$file" .declaration)
  [[ "$id" =~ ^[0-9a-f]{128}$ ]]
  args+=("--palw-class-carriage=$id:$PWD/$file")
done
[[ ${#args[@]} -eq 3 ]]
./kaspad --testnet --netsuffix=12 --utxoindex --appdir="$PWD/data" \
  --addpeer=169.58.232.113:26311 --addpeer=169.58.39.220:26311 \
  --override-params-file="$PWD/profile.json" "${args[@]}" \
  --rpclisten-json=127.0.0.1:26314 --rpclisten-borsh=127.0.0.1:26313
```

試験環境でDNSシードを解決できなかったため、公開P2P接続先を2件指定しています。接続成功だけでは同期完了を確認できません。初回起動で宣言の対象クラスが見つからない場合も、同期後に各IDの登録を照合してください。RPC はローカルに限定します。クラス宣言とモデルの重みは別ファイルです。採掘・完全再実行には照合済みのモデル資材、選出・割当、担保などの[参加条件](mining.md)が必要です。上の例では採掘・署名・支払いを設定しません。

## 3. 同期後に確認する

起動ログ、`getPalwNodeStatus`、`getInfo` と `getBlockDagInfo` を確認します。公開用 profile の適用後に次の値を照合します。リポジトリの [release.json](../../release.json) は旧構成の識別子を収録しています。

| 項目 | 公開4台の値 |
| --- | --- |
| Network | `testnet-12` |
| Genesis | `a27f8f44fe4d91a5bed940be9dbd6d260ccb95cc00d948b1c08ddb6bd1a5f02542a6cf35c7a4d959ba4863ac1557861671763e5cc22937c697870283a8ca1f23` |
| Consensus params | `448983ffa0f2894f09516b529a3734fdaeea071d888859185d5a0ef7d146623d` |
| Consensus schedule | `771fa22b4d09b7c2d1de5065a973bf7c68645aaa81a38d879cbb9f4eeb551669` |
| 既存の役務・受付の発効 | DAA 24,618 |

識別子が異なる場合や同期未完了の場合は署名・送信を開始しません。同じ選択ブロックを固定して親、DAA、Blue、PALWとUTXOのcommitmentを照合します。[切替時の4台記録](../evidence/palw/testnet12-candidate-2b67d21/public-fleet-after-cutover.json)と[12月13日の再観測](../evidence/palw/testnet12-staged-preflight-29226.json)は過去の観測点です。現在の先端や将来の発効親に指定しないでください。
