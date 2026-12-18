# Testnet-12 公開ノードの起動と照合

[Linux x86-64 参加用 MAD2 RC3](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-mad2-32101-rc3) は [`d5390e9316`](https://github.com/MISAKA-BTC/LLM-chain/commit/d5390e9316250a653c6dcc225e08e7c2f62485cf) から作成しました。Pre-release を指定してください。[配布物一覧とSHA256](../operations/releases/testnet12-linux-x86_64.json) からも取得できます。

**RC3の動作環境**　参加用ノード `kaspad` とCLI `misaka` はLinux x86-64、glibc 2.39以上が必要です。ダウンロード前に `uname -m` と `getconf GNU_LIBC_VERSION` で確認してください。古いglibcやmuslの環境では、対応する環境を用意するか、[ソースからのビルド手順](build.md)を参照してください。

**MAD2の発効境界はDAA 32,101です。** 公開4台で同じRC3の設定を使い、選択DAA 32,114で境界通過を確認しました。旧通常版の設定では接続できません。RC3の実行ファイル3点は同一ですが、profile.json・release.json・SHA256SUMS が変わりました。既存のDBと鍵を保管し、新規参加は以下の7ファイルを同じリリースから取得してください。空DBからの全履歴同期と通常のLLM採掘・有償Claimは検証中です。同期と状態の照合が済むまで署名や送金を控えてください。

12月18日のRC2空DB試験で、下記の公開ピア2台への接続と初回同期の開始を確認しました。起動直後には、未同期の台帳に Qwen2.5-1.5B 2K（`7d7e3d05…`）の登録が見つからず宣言が拒否されました。同期後に対象IDと宣言の受理を確認するまで、このモデルの採掘を開始しないでください。

## 1. 配布物を検証する

GitHub CLI、Bash、GNU coreutils と tar がある環境で実行します。新規の作業用ディレクトリを使います。検査に失敗した場合はその場で中止してください。

```bash
set -euo pipefail
mkdir testnet12-mad2-32101-rc3
cd testnet12-mad2-32101-rc3
gh release download testnet12-mad2-32101-rc3 --repo MISAKA-BTC/LLM-chain
echo '13e0dd383e732eb9aa916ef0f08dcb02654187b5b337f85cf5d0142db0c78012  SHA256SUMS' | sha256sum -c -
sha256sum -c SHA256SUMS
tar -xzf class-declarations.tar.gz
(cd declarations && sha256sum -c SHA256SUMS)
chmod u+x kaspad misaka misaka-dnsseeder
```

| ファイル | SHA-256 |
| --- | --- |
| `SHA256SUMS` | `13e0dd383e732eb9aa916ef0f08dcb02654187b5b337f85cf5d0142db0c78012` |
| `class-declarations.tar.gz` | `1eba32c028ec2c07637b9867b8dad5dee208ca6853ef6830c3dceddc370159f3` |
| `kaspad` | `9404b82b9a66935441be6f0829adb6f0311486d1808d5bde588654c0050031b9` |
| `misaka` | `55b1fb79a579ca15d85da555faebd41939b55f797a1d3fb13d0f725765c7c441` |
| `misaka-dnsseeder` | `008ef51cbc4cc1c025ee18d574afddf3653dfebec12b404085b1793d2112fd6e` |
| `profile.json` | `4c0b41eb0a59eef38c841be0a83dd270a967b6b1af5f452c9c0c94091021a9ed` |
| `release.json` | `706af6a39ed4db5d5d5843407142670c78d873bf0d93cc9ed4090aad91cf50eb` |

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
  --disable-upnp --nogrpc --evm-rpc-listen=127.0.0.1:0 \
  --addpeer=169.58.232.113:26311 --addpeer=169.58.39.220:26311 \
  --override-params-file="$PWD/profile.json" "${args[@]}" \
  --rpclisten-json=127.0.0.1:26314 --rpclisten-borsh=127.0.0.1:26313
```

試験環境でDNSシードを解決できなかったため、公開P2P接続先を2件指定しています。接続成功だけでは同期完了を確認できません。初回起動で宣言の対象クラスが見つからない場合も、同期後に各IDの登録を照合してください。RPC はローカルに限定します。クラス宣言とモデルの重みは別ファイルです。採掘・完全再実行には照合済みのモデル資材、選出・割当、担保などの[参加条件](mining.md)が必要です。上の例では採掘・署名・支払いを設定しません。

停止には同じ端末で Ctrl+C を使い、終了を確認します。再起動時は同じディレクトリに移動し、既存の `data` を残して `mkdir data` の行だけ省きます。

## 3. 同期後に確認する

起動ログ、`getPalwNodeStatus`、`getInfo` と `getBlockDagInfo` を確認します。公開用 profile の適用後に次の値を照合します。リポジトリの [release.json](../../release.json) は旧構成の識別子を収録しています。

| 項目 | 公開4台の値 |
| --- | --- |
| Network | `testnet-12` |
| Genesis | `a27f8f44fe4d91a5bed940be9dbd6d260ccb95cc00d948b1c08ddb6bd1a5f02542a6cf35c7a4d959ba4863ac1557861671763e5cc22937c697870283a8ca1f23` |
| Consensus params | `16c4e75434e577f7668aea6c1a14b3e974b1c02d523a34d5728c12c2567afa5c` |
| Consensus schedule | `dc53cf7b750edc2a8a871fd59fdc00bfd572d06a567f5b3a72e6e9ef1d264bcd` |
| 既存の役務・受付の発効 | DAA 24,618 |
| MAD2 初回登録の発効境界 | DAA 32,101 |

識別子が異なる場合や同期未完了の場合は署名・送信を開始しません。同じ選択ブロックを固定して親、DAA、Blue、PALWとUTXOのcommitmentを照合します。[切替時の4台記録](../evidence/palw/testnet12-candidate-2b67d21/public-fleet-after-cutover.json)と[12月13日の再観測](../evidence/palw/testnet12-staged-preflight-29226.json)は過去の観測点です。現在の先端や将来の発効親に指定しないでください。
