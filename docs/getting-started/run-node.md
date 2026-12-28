# Testnet-12 · Run a node / 公開ノードの起動と照合

> [!WARNING]
> **Upgrade on hold / RC6への切替を保留してください。**
> At 08:43 JST on 29 December 2026, all four managed public nodes agreed at selected DAA 37,508 on the previous profile. They passed 37,500 without activating RC6. The two profiles reject each other at this height. Do not start or upgrade with RC6 until a new operator notice. If already on RC6, suspend signing and submissions, preserve the DB and journals, and do not downgrade in place.
>
> 12月29日08:43 JST、管理する公開4台は旧設定のまま選択DAA 37,508に一致しました。RC6の復旧規則はこの4台で発効していません。現在は設定の異なるピアと接続できないため、新規起動と切替を見合わせてください。既にRC6を使用している場合は署名・送信を控え、DB・鍵・署名記録を保全してください。既存DBを旧版で開き直したり削除したりしないでください。

**配布時点の記録です。以下の起動・更新手順は保留中です。**

[Download / 取得](#download) · [Start / 起動](#start) · [Verify / 同期確認](#verify) · [Upgrade / 更新](#upgrade) · [Help / 困ったとき](#help)

Run the Bash blocks in order on Linux x86-64 with glibc 2.39+. Use a fresh directory as an ordinary user. Keep your node running while checking sync from a second terminal. The example needs no wallet, payment or pool. Do not expose RPC to the public internet.

[Linux x86-64 参加用 TB1 RC6](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-tb1-37500-rc6) のノードとCLIは [`134d2ae407`](https://github.com/MISAKA-BTC/LLM-chain/commit/134d2ae407d19554cab1223e64d40a2e7b0b7695) からビルドしました。[配布物一覧とSHA256](../operations/releases/testnet12-linux-x86_64.json) を参照してください。DNS SeederはRC3の `d5390e9316250a653c6dcc225e08e7c2f62485cf` を継続使用し、クラス宣言は従来と同じです。RC6専用の `profile.json` に切り替えてください。

**動作環境**　ノード `kaspad` とCLI `misaka` はLinux x86-64、glibc 2.39以上が必要です。`uname -m` と `getconf GNU_LIBC_VERSION` で確認してください。[ソースからのビルド手順](build.md)も参照できます。

**RC6の発効点は選択DAA 37,500です。** 2026年12月28日23:07 JST時点で公開4台の稼働版は `70eb7e2f36`、選択DAAは37,295でした。RC6は4台に配置済みで、稼働版の切替は未確認です。まず手順1で配布物を検証してください。新規ノードは公開側の切替を確認してから手順2へ進みます。既存ノードは[手順4](#upgrade)も確認してください。切替中は設定IDが異なるピアとの初回同期が進まない場合があります。空DBからの全履歴同期と公開有償Claim・G14 Finalは未実証です。

**Original plan (on hold).** Verify the downloads now. Wait for public peers to switch before starting initial sync. Existing node operators should back up their data and coordinate the upgrade before selected DAA 37,500. At that point RC5 and RC6 profiles reject one another. Keep signing and payments disabled while checking the transition.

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
mkdir testnet12-tb1-37500-rc6
cd testnet12-tb1-37500-rc6
base=https://github.com/MISAKA-BTC/LLM-chain/releases/download/testnet12-tb1-37500-rc6
for file in SHA256SUMS kaspad misaka misaka-dnsseeder profile.json release.json class-declarations.tar.gz
do
  curl --fail --location --retry 3 --proto '=https' --proto-redir '=https' --output "$file" "$base/$file"
done
echo '29677920992f9fc0740438110275095d54202dbce5019dece5a2075c2aae935a  SHA256SUMS' | sha256sum -c -
sha256sum -c SHA256SUMS
tar -xzf class-declarations.tar.gz
(cd declarations && sha256sum -c SHA256SUMS)
chmod u+x kaspad misaka misaka-dnsseeder
test "$(./misaka --version)" = 'misaka 1.1.0 134d2ae407d19554cab1223e64d40a2e7b0b7695'
test "$(./kaspad --version)" = 'kaspad 1.1.0 134d2ae407d19554cab1223e64d40a2e7b0b7695'
```

ノードとCLIの両方でビルド元の40桁のコミットを照合します。

| ファイル | SHA-256 |
| --- | --- |
| `SHA256SUMS` | `29677920992f9fc0740438110275095d54202dbce5019dece5a2075c2aae935a` |
| `class-declarations.tar.gz` | `1eba32c028ec2c07637b9867b8dad5dee208ca6853ef6830c3dceddc370159f3` |
| `kaspad` | `aa46ca0cb220d06bd1d4fbf47adfb98d6bb122a3276058ccc81b9befacfd44df` |
| `misaka` | `1476d7beb619925a46c5fe3bec6fa43a42c3025b49ac5cfa997ea577651c3f77` |
| `misaka-dnsseeder` | `008ef51cbc4cc1c025ee18d574afddf3653dfebec12b404085b1793d2112fd6e` |
| `profile.json` | `58bdd516a64946befc9e801abb4477ff97992e6c6a57a7fec3f32b17931a23f5` |
| `release.json` | `16040d6ab1aa0411ff5e7be3f59903eeeead9956db5864d7825cb16fb8cd4a20` |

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

In a second terminal, open the RC6 directory. Python 3 reads the local JSON WebSocket on port 26314. Check for `testnet-12`, `isSynced=True`, `pruningImportStable=True` and all three IDs below. A successful connection alone does not mean sync has finished.

別の端末で、先ほど作った `testnet12-tb1-37500-rc6` に移動します。Python 3の標準ライブラリだけを使う確認ツールを取得し、ハッシュ照合後に読み取り専用の問い合わせを実行します。秘密鍵の入力は不要です。

```bash
set -euo pipefail
curl -fsSL --proto '=https' --proto-redir '=https' -o misaka_wrpc_json.py https://raw.githubusercontent.com/MISAKA-BTC/LLM-chain/134d2ae407d19554cab1223e64d40a2e7b0b7695/scripts/drills/misaka_wrpc_json.py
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
expected = {'genesisHash': 'a27f8f44fe4d91a5bed940be9dbd6d260ccb95cc00d948b1c08ddb6bd1a5f02542a6cf35c7a4d959ba4863ac1557861671763e5cc22937c697870283a8ca1f23', 'consensusParamsId': 'c69f677de8debded4b28046ae6a22ff37be64a6c676987ff46a030378f37ef46', 'consensusScheduleId': 'f2c2eb2d48a0fce68d5d21739b723247dc9218183fcd51a5018655682899fb70'}
if dag.get('network') != 'testnet-12' or any(status.get(k) != v for k, v in expected.items()):
    raise SystemExit('Check the network and the RC6 profile before continuing.')
if info.get('isSynced') is not True or status.get('pruningImportStable') is not True:
    raise SystemExit('Sync in progress. Check again later.')
print('RC6 network and sync checks passed.')
PY
```

`isSynced=True` と `pruningImportStable=True` を確認し、下表のネットワークと3つの識別子を照合します。`virtualDaaScore` は進行する値です。過去の観測DAAと一致させる必要はありません。

起動ログ、`getPalwNodeStatus`、`getInfo` と `getBlockDagInfo` を確認します。公開用 profile の適用後に次の値を照合します。リポジトリの [release.json](../../release.json) は旧構成の識別子を収録しています。

| 項目 | RC6の期待値 |
| --- | --- |
| Network | `testnet-12` |
| Genesis | `a27f8f44fe4d91a5bed940be9dbd6d260ccb95cc00d948b1c08ddb6bd1a5f02542a6cf35c7a4d959ba4863ac1557861671763e5cc22937c697870283a8ca1f23` |
| Consensus params | `c69f677de8debded4b28046ae6a22ff37be64a6c676987ff46a030378f37ef46` |
| Consensus schedule | `f2c2eb2d48a0fce68d5d21739b723247dc9218183fcd51a5018655682899fb70` |
| 既存の役務・受付の発効 | DAA 24,618 |
| MAD2 初回登録の発効境界 | DAA 32,101 |
| TB1 T12-EDGE-316-v1 | selected DAA 36,205 |
| TB1 復旧契約 | selected DAA 37,500 |

識別子が異なる場合や同期未完了の場合は署名・送信を開始しません。同じ選択ブロックを固定して親、DAA、Blue、PALWとUTXOのcommitmentを照合します。[切替時の4台記録](../evidence/palw/testnet12-candidate-2b67d21/public-fleet-after-cutover.json)と[12月13日の再観測](../evidence/palw/testnet12-staged-preflight-29226.json)は過去の観測点です。現在の先端や将来の発効親に指定しないでください。

<a id="upgrade"></a>

## 4. Upgrade / 既存ノードを更新する

RC3・RC4・RC5から更新する場合は、署名・送信を止めてからノードを正常終了し、プロセスが終了したことを確認します。DB、鍵、設定、起動引数、署名・支払記録、旧バイナリを退避してください。新しいディレクトリでRC6を検証し、既存のデータ保存先と起動引数を照合します。新しい実行ファイルとRC6の `--override-params-file` を組み合わせ、`--appdir` は停止したノードの保存先に合わせます。古い設定IDを含むチェックポイントを指定している場合は、DAAとブロックを検証した上で手順3の新しいIDに合わせます。同じDBを2プロセスで開かないでください。再起動後は手順3を繰り返します。役務を運用している方は[移行・復元手順](../operations/releases/release-process.md)も確認してください。

公開側と切替時期を合わせ、再開案内が出るまで更新は行わないでください。旧設定のまま発効点を越えると新設定のピアとは接続できません。発効後に旧バイナリや停止時のDBへ自動で戻さないでください。

**TB1役務を担当する場合**　旧設定に結び付いた委任は新設定で使用できず、起動時に拒否されることがあります。既存の義務・証拠と署名記録を保全し、役務の移行手順を確認してから切り替えてください。一般参加者が復旧取引に署名する必要はありません。

<a id="help"></a>

## 5. Troubleshooting / 困ったとき

| 状況 | 確認すること |
| --- | --- |
| `GLIBC_2.39` が見つからない | 対応するLinux環境か[ソースビルド](build.md)を使います。システムのglibcを手動で置き換えないでください。 |
| ハッシュやコミットが違う | 実行を止めてRC6の7ファイルを再確認します。別の版の設定やリポジトリ直下のファイルを混ぜないでください。 |
| 同期中に `different genesis, consensus params, or isolated profile` が出る | RC6の設定IDと相手の切替状況を確認します。DBやピア履歴を削除せず、同じ設定のピアで同期を再確認します。 |
| DNS Seederを解決できない | 手順2の両方の `--addpeer` と外向きTCP 26311を確認します。RPCを外部に開く必要はありません。 |
| `Connection refused` | ノードが起動中か、JSON RPCが `127.0.0.1:26314` で待ち受けているか確認します。Borsh用の26313ではこのツールを使えません。 |
| `isSynced=False` | 接続先とDAAの変化を確認し、同期が進む間は待ちます。DBの削除や鍵の再作成は不要です。 |
| 宣言の対象クラスが見つからない | 初回同期中に発生した例があります。同期後に3件のIDと登録状態を照合し、拒否が続く場合は採掘を開始しません。 |
| `HOLDING`、`FrozenClass`、`mining_authorization=denied` | 同期状態、対象モデルの認可と役務の状況を別々に確認します。[採掘・検証の参加条件](mining.md)を満たすまで署名や送信を控えます。 |

解決しない場合は[Issues](https://github.com/MISAKA-BTC/LLM-chain/issues)にOS・CPU、glibcとノードの版、発生時刻とタイムゾーン、同期状態、DAA、該当するエラー行を添えてください。鍵、シード、認証情報、署名済み取引、個人情報を含むログは掲載しないでください。
