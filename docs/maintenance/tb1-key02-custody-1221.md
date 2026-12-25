# Testnet12の後継役務鍵を所有者と運転者が別々に保管する手順

公開用の通常版v3で、選出された同一のROLE席に既存の運転鍵を対応付ける。対象は有限の委任に基づく後継鍵 TB1KEY02 に限る。初回復旧権、採掘認可、モデル採択、支払の権限を付与しない。公開網での稼働は未実証。

## 事前設定

1. 両端で同じ選択台帳、genesis、合意ID、日程、最初の履行対象、世代数、件数、署名量、役務・証拠・保管の期限と上限を照合する。運転者は保存鍵、役務署名鍵、EXEC・PANEL・ROLEの3通信鍵を保持する。担保所有者はその担保の鍵だけを自分の保管域に保持する。
2. 以下のCLIで同じ条件を双方が確認して分担署名する。秘密鍵は各保管先で開き、相手に渡すのは公開部分だけとする。結合後のファイルは双方で検証する。所有者側の専用ディレクトリはHolder直下の `resident-duty-owner/` とする。配布候補 `4f1af9fe9a` では所有者側でも手数料設定が必要。後続の `b491e76306` からは所有者側だけの要求確認・応答は支払元なしで動作する。運転者側の送信には引き続き手数料設定と原資が必要。運転者側はその役務の保管域を使用する。

```sh
misaka palw resident-authority prepare --kind duty-keys --terms TERMS --out PREPARED
misaka palw resident-authority sign-duty-part --prepared PREPARED --role owner --key-file OWNER_KEY --out OWNER_PART
misaka palw resident-authority sign-duty-part --prepared PREPARED --role worker --key-file WORKER_KEY --out WORKER_PART
misaka palw resident-authority combine-duty-parts --prepared PREPARED --owner-part OWNER_PART --worker-part WORKER_PART --out resident-duty-key-policy-v1.json
```

3. 各保管域とその `exchange/` は実ディレクトリにする。両端に同じ検証済みポリシーを置く。各端の `exchange/policy-id` と、所有者の `owner-mode` または運転者の `worker-mode` に同一のポリシーIDを生の64バイトで固定する。運転者側に所有者鍵を置かない。旧原本が不明な案件のモード切替は行わない。
4. 中継には保管域直下の公開交換用ディレクトリだけを、アクセスを制限した経路でマウントする。保管域本体、鍵、署名済み取引の原本、個人別の台帳は共有しない。中継の引数には同じIDを小文字の16進128桁で指定し、件数は委任の上限に合わせる。

```sh
python3 -B scripts/ops/testnet12_tb1_duty_relay.py --worker-root /mnt/worker/exchange --owner-root /mnt/owner/exchange --policy-id "$POLICY_ID" --max-actions "$MAX_BINDINGS" --watch
```

## 通常動作と障害復旧

- 運転者は選択枝と当選席、費用、期限を確認し、意図と運転者の署名済み要求を先に保存する。所有者が待機中でも他の役務は処理する。
- 中継は同じ操作IDの `.request`（TB1KPF01）と `.packet`（TB1KEY02）だけを一方向ずつ転送する。所有者は自分のノードで選出を再計算し、4鍵の署名と委任、選択点、取込世代、候補の変更、原期限を照合する。所有者側で署名原本を保存してから応答する。
- 運転者は要求と応答の対応、所有者を含む署名、元契約、選択枝を検証し、保管域に原本を保存してから通常の支払いと送信へ進む。外部から届いただけの応答は期限後の再送対象にしない。
- 通信断では同一原本から再開する。保存した本文だけがあり署名済み要求がない場合、所有者の署名有無が不明な場合、要求衝突やID不一致がある場合は再署名せず当該案件を保留する。手動削除や鍵の移動で再開しない。

## 検証範囲

`685c1738f2` で remote と kaspad_lib の既存依存を使用した型検査、鍵関連Rust抽出29件、Python中継13件に合格。Rustの試験用要求29,337バイトと応答33,964バイトでPython中継の往復と反復を照合した。試験用鍵のみ使用。実マウント、公開での署名・中継、選出から後継登録までの全工程は未検証。デバッグ用の抽出試験は標準スタックで既存試験と新規試験の双方にスタック超過があり、16 MiBと従来の隔離設定64 MiBで全29件に合格した。公開配布版での消費量は別途確認する。

### 2026-12-26 分離保管の初回検査

所有者と役務が異なる席では、運転側に所有者のseedやowner-modeを置かない。所有者の専用ディレクトリと運転側のHolderルートを各管理者の認証済み経路で区別する。各側で `testnet12_tb1_split_preflight.py inventory owner` または `inventory worker` に絶対パスを渡す。鍵はファイル情報だけを取得する。交換済み・中断済みの記録が残る場合は初回扱いを止め、既存の意図と署名を照合する。

`testnet12_tb1_holder_authority.py --split-inventories` の入力は分離席のbond番号を文字列キーとし、各値に `ownerCustodian`、`roleCustodian` と上記の結果 `owner`、`worker` を指定する。両側の版3方針とmode・exchangeの固定値を、通常のnative検査で再計算した役務権限と照合する。配置の確認後も実鍵所持、交換中継、保管予約とnativeでの受理は未証明。初回費用と継続費用は `--funding-ports` の4台で同時に再照合し、保管検査だけでは署名しない。
