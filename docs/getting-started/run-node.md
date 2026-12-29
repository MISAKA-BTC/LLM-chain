# Testnet-12 · Run a node / 公開ノードの起動と照合

[Download / 取得](#download) · [Start / 起動](#start) · [Verify / 同期確認](#verify) · [Upgrade / 更新](#upgrade) · [Help / 困ったとき](#help)

Run the Bash blocks in order on Linux x86-64 with glibc 2.39+. Use a fresh directory as an ordinary user. Keep your node running while checking sync from a second terminal. The example needs no wallet, payment or pool. Do not expose RPC to the public internet.

[Linux x86-64 参加用 TB1 RC7](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-tb1-37616-rc7) のノードとCLIは [`db4f2a9bfc`](https://github.com/MISAKA-BTC/LLM-chain/commit/db4f2a9bfcea702452f8a15139e3a2b182710bae) からビルドしました。[配布物一覧とSHA256](../operations/releases/testnet12-linux-x86_64.json) を参照してください。DNS SeederはRC3の `d5390e9316250a653c6dcc225e08e7c2f62485cf` を継続使用し、クラス宣言は従来と同じです。RC7専用の `profile.json` に切り替えてください。

**動作環境**　ノード `kaspad` とCLI `misaka` はLinux x86-64、glibc 2.39以上が必要です。`uname -m` と `getconf GNU_LIBC_VERSION` で確認してください。[ソースからのビルド手順](build.md)も参照できます。

RC7の発効点は選択DAA 37,616です。公開4台の切替と同期を確認しました。TB1役務の再開、空DBからの全履歴同期、有償ClaimのG14検証とFinalは未確認です。 既存ノードは[手順4](#upgrade)を先に確認してください。

**Sync with RC7.** The four managed peers have switched. Stop your node cleanly and back it up before upgrading. Use the node, CLI and profile together. The previous RC6 enrollment window closed unused. Keep signing and payments disabled during synchronization.

<a id="download"></a>

## 1. Download and verify / 配布物を検証する

Bash、curl、GNU coreutils、tar、gzip、Python 3を使います。GitHubへのログインは不要です。一般ユーザーで新しい作業場所を選び、以下を同じBashで実行してください。エラーが出たら起動せず、確認に失敗したファイルを再取得します。

```bash
set -euo pipefail
for cmd in curl sha256sum tar gzip basename chmod getconf uname python3
do
  command -v "$cmd" >/dev/null || { echo "Missing command: $cmd" >&2; exit 1; }
done
uname -m
getconf GNU_LIBC_VERSION
python3 --version
```

表示が `x86_64` と `glibc 2.39` 以上であることを確認してから次へ進みます。必要なコマンドが足りない場合は、利用するLinuxのパッケージ管理ツールで導入してから再確認してください。

```bash
set -euo pipefail
mkdir testnet12-tb1-37616-rc7
cd testnet12-tb1-37616-rc7
base=https://github.com/MISAKA-BTC/LLM-chain/releases/download/testnet12-tb1-37616-rc7
for file in SHA256SUMS kaspad misaka misaka-dnsseeder profile.json release.json class-declarations.tar.gz
do
  curl --fail --location --retry 3 --proto '=https' --proto-redir '=https' --output "$file" "$base/$file"
done
echo '220222233fa21aa09a328f4bca771846aef66e23817a8a5261c1214428523bca  SHA256SUMS' | sha256sum -c -
sha256sum -c SHA256SUMS
tar -xzf class-declarations.tar.gz
(cd declarations && sha256sum -c SHA256SUMS)
chmod u+x kaspad misaka misaka-dnsseeder
test "$(./misaka --version)" = 'misaka 1.1.0 db4f2a9bfcea702452f8a15139e3a2b182710bae'
test "$(./kaspad --version)" = 'kaspad 1.1.0 db4f2a9bfcea702452f8a15139e3a2b182710bae'
```

ノードとCLIの両方でビルド元の40桁のコミットを照合します。

| ファイル | SHA-256 |
| --- | --- |
| `SHA256SUMS` | `220222233fa21aa09a328f4bca771846aef66e23817a8a5261c1214428523bca` |
| `class-declarations.tar.gz` | `1eba32c028ec2c07637b9867b8dad5dee208ca6853ef6830c3dceddc370159f3` |
| `kaspad` | `0ddaad47cd8fa715d226e62a11b97c80d79467edd3485d80fc74304035bfa901` |
| `misaka` | `0954d7efbace0f0b74a029468d8576d403cc18c0d0e71b800283772b2fcfd114` |
| `misaka-dnsseeder` | `008ef51cbc4cc1c025ee18d574afddf3653dfebec12b404085b1793d2112fd6e` |
| `profile.json` | `ada4a510b498659b9906c5a56ed060f7bdc12aaa50c3309c1da43141ca92d328` |
| `release.json` | `ed0bcd7b5357ee37f2f64914491baf530424a89b5d115eefcf6648ffd85d1a9a` |

<a id="start"></a>

## 2. Start / 新規ノードを起動する

Run this block from the release directory. Keep this terminal open. Only skip `mkdir data` when restarting this same installation.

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

<a id="verify"></a>

## 3. Check sync / 同期状態を確認する

In a second terminal, open the RC7 directory. Python 3 reads the local JSON WebSocket on port 26314. Check for `testnet-12`, `isSynced=True`, `pruningImportStable=True` and all three IDs below. A successful connection alone does not mean sync has finished.

別の端末で、先ほど作った `testnet12-tb1-37616-rc7` に移動します。Python 3の標準ライブラリだけを使う確認ツールを取得し、ハッシュ照合後に読み取り専用の問い合わせを実行します。秘密鍵の入力は不要です。

```bash
set -euo pipefail
curl -fsSL --proto '=https' --proto-redir '=https' -o misaka_wrpc_json.py https://raw.githubusercontent.com/MISAKA-BTC/LLM-chain/db4f2a9bfcea702452f8a15139e3a2b182710bae/scripts/drills/misaka_wrpc_json.py
```

**Repeatable sync check / 繰り返し使える同期確認**　初回も再確認時も以下を実行してください。接続直後に状態が揃わない場合は、ノードを動かしたまま時間を置き、このブロックだけを再実行します。ファイルの再取得は不要です。ハッシュが違う場合は実行を止め、配布元を確認してください。

```bash
set -euo pipefail
echo '257a78875237f8f8b6298ba3837a5dc9d736bbca5d10815f419d5b41a8f8b5f1  misaka_wrpc_json.py' | sha256sum -c - &&
python3 -I - <<'PY'
import runpy
from contextlib import closing
client = runpy.run_path('misaka_wrpc_json.py')['WsRpc']
with closing(client(host='127.0.0.1', port=26314)) as rpc:
    info = rpc.call('getInfo')
    dag = rpc.call('getBlockDagInfo')
    status = rpc.call('getPalwNodeStatus')
for row, keys in [(info, ['isSynced', 'isUtxoIndexed']),
                  (dag, ['network', 'virtualDaaScore']),
                  (status, ['pruningImportStable', 'genesisHash', 'consensusParamsId',
                            'consensusScheduleId', 'producerState', 'producerReason'])]:
    for key in keys:
        print(key, row.get(key), sep='=')
expected = {'genesisHash': 'a27f8f44fe4d91a5bed940be9dbd6d260ccb95cc00d948b1c08ddb6bd1a5f02542a6cf35c7a4d959ba4863ac1557861671763e5cc22937c697870283a8ca1f23', 'consensusParamsId': '26d73ba0fff2cf38c3ef16de16188bd053b14ab951d4b4d019a8c7edcf373578', 'consensusScheduleId': '99ce068606b894324178df04f1b3fc2415e7c28425aaf560db061e6d58f0b1dd'}
if dag.get('network') != 'testnet-12' or any(status.get(k) != v for k, v in expected.items()):
    raise SystemExit('Check the network and the RC7 profile before continuing.')
if info.get('isSynced') is not True or status.get('pruningImportStable') is not True:
    raise SystemExit('Sync in progress. Check again later.')
print('RC7 network and sync checks passed.')
PY
```

`isSynced=True` と `pruningImportStable=True` を確認し、下表のネットワークと3つの識別子を照合します。`virtualDaaScore` は進行する値です。過去の観測DAAと一致させる必要はありません。

起動ログ、`getPalwNodeStatus`、`getInfo` と `getBlockDagInfo` を確認します。公開用 profile の適用後に次の値を照合します。リポジトリの [release.json](../../release.json) は旧構成の識別子を収録しています。

| 項目 | RC7の期待値 |
| --- | --- |
| Network | `testnet-12` |
| Genesis | `a27f8f44fe4d91a5bed940be9dbd6d260ccb95cc00d948b1c08ddb6bd1a5f02542a6cf35c7a4d959ba4863ac1557861671763e5cc22937c697870283a8ca1f23` |
| Consensus params | `26d73ba0fff2cf38c3ef16de16188bd053b14ab951d4b4d019a8c7edcf373578` |
| Consensus schedule | `99ce068606b894324178df04f1b3fc2415e7c28425aaf560db061e6d58f0b1dd` |
| 既存の役務・受付の発効 | DAA 24,618 |
| MAD2 初回登録の発効境界 | DAA 32,101 |
| TB1 T12-EDGE-316-v1 | selected DAA 36,205 |
| TB1 復旧契約 | selected DAA 37,616 |

識別子が異なる場合や同期未完了の場合は署名・送信を開始しません。同じ選択ブロックを固定して親、DAA、Blue、PALWとUTXOのcommitmentを照合します。[切替時の4台記録](../evidence/palw/testnet12-candidate-2b67d21/public-fleet-after-cutover.json)と[12月13日の再観測](../evidence/palw/testnet12-staged-preflight-29226.json)は過去の観測点です。現在の先端や将来の発効親に指定しないでください。

<a id="upgrade"></a>

## 4. Upgrade / 既存ノードを更新する

RC3・RC4・RC5・RC6から更新する場合は、署名・送信を止めてからノードを正常終了し、プロセスが終了したことを確認します。DB、鍵、設定、起動引数、署名・支払記録、旧バイナリを退避してください。新しいディレクトリでRC7を検証し、既存のデータ保存先と起動引数を照合します。新しい実行ファイルとRC7の `--override-params-file` を組み合わせ、`--appdir` は停止したノードの保存先に合わせます。古い設定IDを含むチェックポイントを指定している場合は、DAAとブロックを検証した上で手順3の新しいIDに合わせます。同じDBを2プロセスで開かないでください。再起動後は手順3を繰り返します。役務を運用している方は[移行・復元手順](../operations/releases/release-process.md)も確認してください。

旧版のままでは発効後に新設定のピアと接続できません。RC6で停止した場合もDBやピア履歴は削除せず、RC7の設定で選択枝と同期状態を再確認してください。旧版への自動復帰は避けてください。

**TB1役務を担当する場合**　旧設定に結び付いた委任は新設定で使用できず、起動時に拒否されることがあります。既存の義務・証拠と署名記録を保全し、役務の移行手順を確認してから切り替えてください。一般参加者が復旧取引に署名する必要はありません。

<a id="help"></a>

## 5. Troubleshooting / 困ったとき

| 状況 | 確認すること |
| --- | --- |
| `GLIBC_2.39` が見つからない | 対応するLinux環境か[ソースビルド](build.md)を使います。システムのglibcを手動で置き換えないでください。 |
| ハッシュやコミットが違う | 実行を止めてRC7の7ファイルを再確認します。別の版の設定やリポジトリ直下のファイルを混ぜないでください。 |
| 同期中に `different genesis, consensus params, or isolated profile` が出る | RC7の設定IDと相手の切替状況を確認します。DBやピア履歴を削除せず、同じ設定のピアで同期を再確認します。 |
| DNS Seederを解決できない | 手順2の両方の `--addpeer` と外向きTCP 26311を確認します。RPCを外部に開く必要はありません。 |
| `Connection refused` | ノードが起動中か、JSON RPCが `127.0.0.1:26314` で待ち受けているか確認します。Borsh用の26313ではこのツールを使えません。 |
| `isSynced=False` | 接続先とDAAの変化を確認し、同期が進む間は待ちます。DBの削除や鍵の再作成は不要です。 |
| 宣言の対象クラスが見つからない | 初回同期中に発生した例があります。同期後に3件のIDと登録状態を照合し、拒否が続く場合は採掘を開始しません。 |
| `HOLDING`、`FrozenClass`、`mining_authorization=denied` | 同期状態、対象モデルの認可と役務の状況を別々に確認します。[採掘・検証の参加条件](mining.md)を満たすまで署名や送信を控えます。 |

解決しない場合は[Issues](https://github.com/MISAKA-BTC/LLM-chain/issues)にOS・CPU、glibcとノードの版、発生時刻とタイムゾーン、同期状態、DAA、該当するエラー行を添えてください。鍵、シード、認証情報、署名済み取引、個人情報を含むログは掲載しないでください。
