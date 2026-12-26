# 公開 Testnet12 の選択履歴を使う隔離用の差分試験

保存済みの RC3 選択履歴をローカルで読み、親子の順序を保って Blue、DAA、時刻の差分を再生する。RPC、ノード起動、署名、日程の変更は行わない。出力は診断専用で、起動許可や公開移行の合格記録には使えない。

リポジトリのルートで実行する。以下は保存済みの734件を使う例。別の履歴を使う場合は、保存時に独立に記録した SHA256 を指定する。

```sh
export PYTHONPATH=scripts/ops:scripts/drills:scripts/drills/tests:scripts
capture=../evidence/resume9/public-final32/chain.json
pin=4f561f1f4c190b7814730f8ceac937af219a1aff14a404e3c0d8fc4a0f48a751
tool=scripts/ops/testnet12_tb1_history_rehearsal.py
python3 -B "$tool" "$capture" --sha256 "$pin"
python3 -B -m unittest test_testnet12_tb1_history_rehearsal test_testnet12_tb1_carrier_screen test_testnet12_tb1_first_window
```

差分を取り出して他の隔離試験と照合する場合は、次のように空の作業ディレクトリを使う。再読込時も元の履歴と SHA256 が必要。単独の fixture は受け付けない。

```sh
out=$(mktemp -d)
python3 -B "$tool" "$capture" --sha256 "$pin" --emit-fixture > "$out/steps.json"
python3 -B "$tool" "$capture" --sha256 "$pin" --check-fixture "$out/steps.json"
```

- `initial` と集計の `first`、`last` は先頭4項目がブロック ID、Blue、DAA、時刻ミリ秒。差分は実際の親子1組に1件。Blue の飛越は補間せず、DAA 据え置きも1辺と数える。時刻は診断専用。
- `projectedHeartbeat` は選択親を単独親、子の DAA を親の virtual DAA と仮定して隔離用 `verify_child` に渡す。全親と全辺の virtual DAA は元の記録にない。algo 8 以外も順序・時計・占有検査には含める。実ブロック本体、受理、予約、合意の再検証は行わない。
- `fixedBlueExecPanel` は G1-316 初回の固定 Blue 境界の有無だけを調べる。`hypotheticalCarrierScreen` は既存の選択辺の仮定で ROLE 第1段階までを含める。両者は同じ起点を使う。155 DAA の初回窓だけで切る試験とは起点数が異なる。
- 上記 SHA256 の例は733辺、Blue 飛越15辺、欠落16スコア、DAA 据え置き366辺、隔離用の親子検査730辺。393起点中73起点で固定境界が欠落する。占有を無視すると393起点が `carrierRoomOnly`、既存取引などとの同居を認めないと393起点が `roleCapacity`。実際の処理容量や成功率は確定しない。

## 同じ配布候補の設定照合

信頼済みのローカル配布候補で、同じ実行ファイルを3回、診断モードで呼び出す。対象は通常Devnet、RC3上書き付きTestnet12、変更なしのMainnet。RC3設定はリポジトリ内の固定資料を使う。Mainnetの起動や接続は行わない。

```sh
python3 -B scripts/ops/testnet12_network_profiles.py "$KASPAD" --sha256 "$EXPECTED_SHA256" --commit "$EXPECTED_FULL_COMMIT"
```

隔離用機能を含む版は拒否する。公開用の合意パラメータ、設定ID、Fence一覧は同じ網の前版と比較する。検査結果は設定の診断に限り、配備許可、合意発効や実台帳の同値性を示さない。

## ROLE の部分再生と配送順の試験

停止済みの隔離8台で、対象の凍結を収録したブロックと検査終点を指定する。終点はその会期で別途確認した選択先の完全なハッシュを使う。例では continuity16 の第2世代で最後に記録した request の親までを調べる。数値 1475 は保存ファイルを引くためだけに使う。

```sh
export PYTHONPATH=scripts/ops:scripts/drills:scripts/drills/tests:scripts
trial=$(cd ../continuity16/isolated-316-19ae && pwd -P)
through=e65c08fc00aa562b22c93a6ab876afe0483dc99b0ca1cb3e770744052eef5410092fd578dd685f02a78123aed0b9ac642ffefef22555b59fa563093480d88f20
python3 -B scripts/ops/testnet12_tb1_role_rehearsal.py "$trial" --freeze-blue 1475 --through "$through"
python3 -B -m unittest test_testnet12_tb1_role_rehearsal
tmp=$(mktemp -d)
rustc --edition=2024 --test scripts/ops/testnet12_tb1_role_route.rs -o "$tmp/role-route"
"$tmp/role-route"
```

- 親を逆にたどり、保存済みの本文と直後の選択子の受理記録から TB1CRF01、TB1SFR01、TB1REL03、TB1CRA01 の順を検査する。最後の親自身にあっても受理子を観測していない取引は数えない。途中の別枝や欠損を補間しない。対象は通常の隔離 TB1 搬送区間であり、未対応の混載取引は拒否する。
- ファイルの個数は停止時に観測した各席の保管状況。秘密資料を開かず、内容や期限内到着を認定しない。担当席に3件あっても台帳の受理がない限り欠落を報告する。次回以降の EdgeDrive は凍結受理から参照受理まで、担当のファイル一覧が変わった時と制御取引受理時に drive/role-delivery-*.json を記録する。観測できなければ null とし、待機、署名、再送、期限変更の入力にしない。
- 配送試験は製品の役務宛先関数を読み込み、ローカルTCPで短い識別子だけを送る。1席欠員と送信失敗を分けて確認する。署名、実負荷、役務の稼働、公開ネットワークの速度を再現しない。公開移行前の連続運転は [RFC-0020](../../docs/rfc/0020-devnet-release-and-migration.md) に従う。

### 資料作成と配送の区別

隔離運転で選択子を観測した後、同じ割当・ROLEラウンド・凍結ブロックについて提出担当が持つ最大4個のファイルと、他3席の自席分各1個のメタデータを確認する。担当は役務席、保存先はその世代の提案の席順から解決する。前の世代の席と混同しない。

- `localFileBySeat` は各席が自席分を持つかを席番号順に記録する。読めない場合は `null`。
- `releaseFileSeats` は提出担当にあるファイルの送信元席一覧。`localOnlySeats` は自席で観測し、提出担当で観測できない席。提出担当の保存先が不明なら両方とも `null`。順次確認なので一時的な差はあり得る。途中のファイルの出現や消失、通信断の原因はこれだけで確定できない。
- `remainingDaaAtNextCandidate` は原期限と次の候補の virtual DAA の差を0で下限処理する。秒換算しない。いずれの値も資格、実行許可、支払い、再送先、試験時計の入力に使わない。
- 停止後の再生では `presenceAtStop` に同じ区別を記録する。停止時に存在するファイルを、過去の観測点で到着済みとみなさない。署名内容、閾値の充足、収録、受理はファイル数から推定しない。
