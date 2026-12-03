# testnet-12 の同期・再起動・reorg・IBD

## 共通の観測点

主担当が各ノードの JSON wRPC にローカル転送を用意する。順序は IBM node0（26314）、Seat 5（26344）、Seat 7（26354）、Host 95（35354）。既存の転送を使える。転送先は各ホストの loopback。管理対象 4 PID の /proc/<pid>/exe の SHA256 と systemctl のサービス名・起動時刻を記録する。

同じ selected branch 上で安定した最近の実ブロックを一つ選ぶ。getPalwStateCarriage は先端から 4,000 DAA を越える古い点や pruning 済み状態を提供できない場合がある。次を変更前と候補の確認時に実行する。

```sh
python3 scripts/drills/palw_fleet_pin.py --block "$BLOCK" --ports 26314 26344 26354 35354
```

結果には 4 種類の peer ID、それぞれの import epoch、genesis・params・schedule、選択親・PALW commitment・UTXO commitment が入る。getPalwStateCarriage はそのノードで選択親の状態を復元し、子ヘッダー commitment と一致することを確認してから stateRoot を返す。ヘッダーの PALW commitment と内部 stateRoot は表現が異なる場合があるので別々に比較する。全ノードからの読取り後、pin の選択状態と import 世代を再確認する。これは指定点の一致を測る。実支払の内訳、資産総量、現在の先端同士の差、過去のブロック全体の再検証には各々別の証跡が必要。

## 初回TB1復旧の発効境界

実装統合と明示的なビルド許可が揃った時点で、上の4台照合に `--initial-recovery-boundary` を付けて実行する。出力の `initialRecoveryBoundary` は4台の最大virtual DAAに512を加えた共通の発効DAAを示す。観測結果を保存し、その整数を候補設定と署名依頼の両方に固定する。過去の観測値は算定入力に使わない。試験・4台配備に間に合わない場合は公開を進めず、境界と変更済みの署名対象を再審査する。

## IBM配布候補の固定と照合

実装の統合とビルド許可後、固定したclean checkoutで `PIN` に採択対象の40桁commitを設定する。IBMの検証済みtoolchain、target、既存feature、target-dirを使用する。通常ノード・運用CLI向けのCargo対象指定は以下のとおり。隔離試験専用のfeatureは公開配布条件と分ける。

```bash
set -euo pipefail
[[ "$PIN" =~ ^[0-9a-f]{40}$ && "$(git rev-parse HEAD)" == "$PIN" ]]
[[ -z "$(git status --porcelain --untracked-files=normal)" ]]
RUSTY_KASPA_EXPECTED_COMMIT="$PIN" cargo build --locked --release --timings -p kaspad --bin kaspad -p misaka-cli --bin misaka
```

`BIN_DIR` は当該target・profileの成果物ディレクトリ、`EVIDENCE` はcheckout外の今回の記録先とする。CLIの長形式バージョンと実行可能な鍵照合経路、ノードの埋め込みcommitを照合し、各成果物のdigestを個別に記録する。

```bash
set -euo pipefail
[[ "$("$BIN_DIR/misaka" --version | awk '{print $NF}')" == "$PIN" ]]
"$BIN_DIR/misaka" mining prepare-tb1-keys --help | grep -F -- '--existing-only'
grep -aqF -- "$PIN" "$BIN_DIR/kaspad"
(cd "$BIN_DIR" && sha256sum kaspad misaka) > "$EVIDENCE/SHA256SUMS"
```

## 配備・restart

1. 最終候補の commit・embedded commit・digest、4台の現行サービス、appdir、DBと設定、署名journal、モデルartifact、空き容量を記録する。旧バックアップのmanifestと整合点も確認する。テスト用コピーと DB を共有する稼働プロセスを作らない。
2. 実ロールアウトは前段の回帰・隔離再生を通した同一バイナリを使う。各サービスの実パスと appdir を確認し、正常停止した定点コピーまたは一貫したsnapshotを取る。署名者を二重に起動しない。保存済みexposure・vote journalを同じ席のまま開く。監視プロセスとリレーの役割を保つ。
3. 新PID・digest・P2Pの実ピアと同期を確認する。前後で同一の pin を上記スクリプトで比較し、既受理 claim の元期限・未決義務・責任lot、未消費/消費済みTicket、報酬UTXO・POSITION balancesを別途照合する。新しい実受賞があれば、その効果を含む選択子でも記録する。

## 有償Original・G14・Finalの本文指定

`mining paid-hex64` の要求JSONでは、`close_block` と各段階の `original_block` に既存のRPC block JSONのパス、または `{"block_hash":"<128桁hex>"}` を指定できる。後者は指定した選択枝の保持本文を照合し、未保持の場合はオンラインNodeから同じhashの本文を取得する。保持資料の破損はエラーとして扱う。G14には当該ClaimのOriginal収録blockと認証済みEXEC closeを指定する。

有償登録の出力には `registrationKey`、`difficultySnapshot`、33 byteのbig-endian閾値 `targetHex`、`ticketQualifiedPanel` が含まれる。Miner・Panelの出力では、選択枝で受理された登録から同じ4項目を読み取る。同一slotの登録と実計算を照合し、Ticketの数値をこの閾値と厳密な小なりで比較する。落選結果の `transactions` は空になる。

## 隔離 reorg と IBD

- 同じ候補を使い、停止整合コピーを別 appdir、別P2P/RPC、公開ピアから隔離したネットワークで起動する。隔離では席・TB1・BFT署名鍵と本番journalを起動対象から外す。検証元は保存済みの実分岐ブロックと対応する共通祖先・採択済み新枝を持つアーカイブ。現行ネットに枝を送出しない。
- 舊枝を持つノードが新枝を選択する前後で getVirtualChainFromBlock の removedChainBlockHashes、addedChainBlockHashes、acceptedTransactionIds、共通祖先、両先端を保存する。removed が空なら reorg は未実証。両枝の対象claim・債務・旧期限、取り消された支払い、再適用されたTicket・市場残高を、その枝を直接リプレイした参照ノードと照合する。
- 空の**隔離appdir**を使う Pruned と Archival がアーカイブから同期し、元データと同じ pin のヘッダー・復元内部root・UTXOを返すことを確認する。受理・削除済取引、Pruned import epoch、pruning point、未決 Original の資料要求への有効な応答を保存する。新規作成したデータベースの場所と同期経路も記録する。古い Hotfix の IBD 証跡は比較対象として扱う。
- 保持期限内の実 Original を持つ Pruned コピーを通常停止後に再開し、既に sink が一致する Archival peer から cache refill を完了できるか確認する。資料の body hash、claim の対応、再取得後の正規応答が必要。対象となる Original が 0 件なら、同期・restart 合格と、この資料経路の未確認を別に記録する。
- 4 ノード比較ツールは四つの独立した RPC 入口を必要とする。隔離環境の二台比較では、同じノードを重複指定せず、各プロセスの getBlock と getPalwStateCarriage から同じ値を直接照合する。元の DB や既存の署名履歴に巻き戻した古いコピーを上書きしない。

公開候補の全4台配備、候補での再起動・実 reorg・Pruned IBD、新しい実支払いは、主担当が各実行log・ID・照合結果を記録した時点で完了する。

## 保存した実分岐からの隔離試験（2026-12-02）

Seat 5 の履歴作業ルートは
`/root/Documents/Codex/2026-12-01/bmr1-release-p4-fault-ibd-1`。
`replay/wal-image/misaka-testnet-12/datadir` は DAA 22,919 の親で、全ファイルが
`evidence/checkpoint-files.sha256` と一致した。manifest 自身の SHA256 は
`c1b37dfabe1eef9a73cd4382bd6d52c800616608e78f4f34f584577c17ab8de6`。
旧 `run_history_ibd.sh`、`run_pair_ibd.sh` は前回の証跡と DB に書くため、新規試験には以下の専用ドライバを使う。

### Seat 5 で実 heartbeat を再生して restart する

以下の `CHECKOUT` は検証ツールを含む checkout の絶対パス、`BIN`、`SHA`、`PIN` は主担当が確認した候補実行ファイルの絶対パス、SHA256、40 桁のビルド元 commit とする。チェックポイントは単独で約 6.44 GB。作業ディスクの事前条件は入力の論理長に 14 GiB を加えた空き容量。起動前に元DBのLOCKが使われていないことを確認する。

```bash
HIST=/root/Documents/Codex/2026-12-01/bmr1-release-p4-fault-ibd-1
BASE="$HIST/replay/wal-image/misaka-testnet-12/datadir"
mapfile -d '' locks < <(find "$BASE" -name LOCK -print0)
test "${#locks[@]}" -gt 0
if fuser -s "${locks[@]}"; then exit 1; fi
sudo unshare --net bash -ec 'ip link set lo up; exec bash "$@"' isolated \
  "$CHECKOUT/scripts/drills/palw_checkpoint_candidate.sh" "$HIST" "$BIN" "$SHA" "$PIN" /var/tmp
```

合格時には新しい `/var/tmp/palw-candidate.*/` のフルパスが表示される。
実 heartbeat `a65ac1e5…` を提出し、旧ClaimのFinalとPanel exposure、同じ子の再提出前後の状態、永続tip・delta・152,302 UTXOの再計算を検査する。再現時の総額は 1,007,724,449,593,467,540 sompi。子選択後の停止済み `replay/candidate/misaka-testnet-12/datadir` が次の試験の正規枝入力になる。

### IBM で古い実分岐を選択したコピーから P2P で合流する

IBM の `/root/.t12r-b0/misaka-testnet-12/datadir.pre-resync-1793439634462` は既存の退避DB。物理使用量は 10,322,223,104 B、調査時に三つの RocksDB LOCK の利用プロセスはなかった。consensus-001 の CURRENT は MANIFEST-576746。最後に見つかった PALW tip WAL が指すブロックは DAA 18,433 の `24161fc7…` で、現行ノードへの読み取りでも本体を取得した。現行選択枝への RPC 差分は削除1件、初回ページ追加1,800件、共通親は `f7d4e8c7…`。このWALは途中の記録だった。退避元は当時の b0-restore-plan.json の originalForkDatabase と一致し、全ファイルのdigestを照合した隔離コピーを起動すると、接続前の getBlockDagInfo は DAA 18,441、sink 7632e597… を返した。再試験ではこの復元tipを固定し、接続前の再現、接続後の選択枝からの除去、正規枝との状態一致をそれぞれ検査する。

正規枝入力を Seat 5 から IBM へコピーする場合は、Mac の bash で次を実行する。`RUN` は直前に成功した新候補の Seat 5 作業ディレクトリ名（例のプレースホルダを置換）とする。正規枝の試験プロセスが停止し、端末に PASS が返ったことを確認してから転送する。コピー対象はその隔離試験の datadir だけ。

```bash
set -euo pipefail
[[ $RUN =~ ^palw-candidate\.[a-zA-Z0-9]+$ ]]
TRANSFER=$(ssh misaka-ibm 'mktemp -d /var/tmp/palw-canonical.XXXXXXXX')
[[ $TRANSFER =~ ^/var/tmp/palw-canonical\.[a-zA-Z0-9]+$ ]]
ssh -i ~/.ssh/claude_key root@5.104.81.23 \
  "tar -C /var/tmp/$RUN/replay/candidate/misaka-testnet-12 -cf - datadir" \
  | ssh misaka-ibm "tar -C $TRANSFER -xf -"
echo "$TRANSFER/datadir"
```

IBM では `SOURCE_DB` に転送先の表示パスを設定する。2026-12-02 調査時の /var/tmp 空きは約54.2 GB。ドライバは複製と同期用の余裕を見積もり、実行中も空き12 GiBを下回ると両方の隔離ノードを終了する。それぞれの試験は別々に実行し、開始時に残容量を再計測する。ドライバと `misaka_wrpc_json.py`、`palw_fleet_pin.py`、`protected_claim_observation.py` は同じ scripts/drills ディレクトリから実行する。

```bash
OLD_DB=/root/.t12r-b0/misaka-testnet-12/datadir.pre-resync-1793439634462
OLD_TIP=7632e597321fcdecbe5fba0fabd06a4227898cc258a64fb7328ecf048cb416f26ab4d3d242abaaa4fd4ad8d532b639c7d1f6786e99e19582eb1a4e12412cf42a
CHILD=a65ac1e5cb0f9c4d57faacc22ca4abe1ed8011b0b938a7bb48e6375d02150c19a8e509bbed8e943129915d930e56c7861277ec009ac087ae972aba782fbd1f8d
run_peer_test() {
  sudo unshare --net bash -ec 'ip link set lo up; exec python3 -B "$@"' isolated \
    "$CHECKOUT/scripts/drills/palw_isolated_peer_history.py" \
    --binary "$BIN" --sha256 "$SHA" --commit "$PIN" --source-db "$SOURCE_DB" \
    --pin "$CHILD" --scratch /var/tmp "$@"
}
run_peer_test --old-db "$OLD_DB" --old-tip "$OLD_TIP"
```

出力は新規 `/var/tmp/palw-peer-history.*/` に保存する。入力DBのLOCK検査とファイルmanifest照合後に、双方を新しいappdirで起動する。受信側の旧sinkを観測してから配信側を起動し、loopbackだけで接続する。両系の同一pinのPALW・UTXO・内部root、同じ最終区間の受理トランザクションIDと順序を確認する。受信側で事前購読した選択枝の変更通知に旧tipが含まれ、pruning import世代が維持されていることも要求する。
`before.json`、`observed-removal.json`、`reorg-first-page.json`、`accepted.json`、`verified.json`、両ノードのlogと入力manifestを保存する。
`removedChainBlockHashes` が空の場合、または旧sinkが初期観測と異なる場合は失敗になる。

### genesis からの Pruned / Archival IBD

同じIBM用変数と関数により、毎回空の受信appdirで個別実行する。

```bash
run_peer_test
run_peer_test --archival
```

受信側の初期sinkはgenesis、配信側は同じ停止済み実チェックポイントの独立コピー。Archival では genesis・親・子の実本体も検査する。全履歴のbody保存、保持期限内Originalのcold refill、実TicketやPOSITION取引の会計には対象別の追加証跡が要る。配信元の履歴保存範囲や公開ルールにより genesis 起点で同期できない場合は、そのモードの試験を未達として経過ログを保存する。

### DAA 22,920 の稼働チェーンとの照合

4台のHotfixノードに対し、同一ブロックの選択親、ヘッダーのPALW・UTXO commitment、親のstate carriage、受理取引IDを照合した。[照合基準](../evidence/palw/testnet12-22920-peer-history-reference.json)を使い、reorg・pruned IBD・archival IBDの各実行結果を個別に比較する。`RUN_DIR` は各実行の出力ディレクトリ。終了済みの実行でリポジトリのルートから次を実行する。

```bash
jq -en --slurpfile ref docs/evidence/palw/testnet12-22920-peer-history-reference.json \
  --slurpfile result "$RUN_DIR/verified.json" --slurpfile interval "$RUN_DIR/accepted.json" '
  $ref[0] as $r | $interval[0] as $i |
  $result[0].final == $r.reference and
  $i.removedChainBlockHashes == [] and $i.addedChainBlockHashes == [$r.reference.block] and
  [$i.acceptedTransactionIds[] | select(.acceptingBlockHash == $r.reference.block)] == [$r.accepted]'
```

公開Finalを照合する際は、Final準備結果の `result.marker` とClaim IDを保存する。全ノードの選択枝に共通する最近のブロックを指定し、通常CLIの `mining review-g14-claim --pinned-block BLOCK --claim CLAIM --final-marker MARKER` で `stateParent`、`palwCommitment`、`parentStateRoot` と `publicFinalReceipt` を比較する。後者は台帳に収録されたFinalのDAA、G14承認block、担当者、duty、Miner bond、支払先を返す。Courtが再実行済みと判定した段階でも、指定markerのFinal receiptがなければこの照会は失敗する。

## 初回TB1の旧席による認可

旧計画の席順は0＝IBM、1＝5.104、2＝169.58、3＝Host95。各端末の既設 `/root/t12-committee` にある席別の公開鍵を元planと照合済み。後継候補のBond順は別の割当になる。[旧席の公開鍵照合](../evidence/palw/testnet12-tb1-predecessor-custody.json)

日程・容量・境界を採択して同一の署名packetとassignment IDを固定した後、各旧席は自身の同期ノードに対し、通常CLIで次を実行する。従来の世代署名journalを使用した席はその保管ディレクトリを引き続き使用する。各端末に既設の `seat<番号>-*.secret.json` を直接利用でき、既存の `signing.seed` または `committee-seat.json` があれば従来どおり優先する。

```bash
misaka --network testnet-12 mining authorize-tb1-recovery \
  --local-rpc-port "$JSON_RPC_PORT" --custody "$CUSTODY" --seat "$OLD_SEAT" \
  --review-packet "$REVIEW_PACKET" --approved-assignment "$ASSIGNMENT" \
  --output-signature "$DETACHED_SIGNATURE"
```

集約者は旧席番号と署名を対応付け、`tb1_common_recovery_request.py --check-signatures` で照合する。異なる3席以上が揃えば同じ本文と `--carrier-out` で証明書を作成できる。

## 初回TB1でBond所有者と役務鍵の保管先が異なる場合

旧4席中3席が後継計画を認可する前に、各後継候補端末で用意した4種の公開鍵を、operator順のBond・席に結び付けてレビューする。鍵保管先はその候補の運営者が定める。初回復旧の収録後、4台で同じ後継計画と `dutyAssignment` を確認してから次の手順を使用する。席番号はこの割当内の番号で、Bond outpointのindexは別の値である。

testnet-12の後継候補では、Bond `:7` と `:6` の所有者端末は169.58、`:0` はIBM、`:5` は5.104。候補 `:6` の役務鍵所持署名はHost95で作成し、その公開資料を169.58で確認する。各所有者端末の `/etc/misaka/t12/t12-bond-<index>.key` は16進形式のまま指定できる。署名時は当該割当に実際に選ばれた席とBondを再照合する。[4台で照合した候補と保管先](../evidence/palw/testnet12-tb1-successor-public/bond-owner-review.json)

1. 役務鍵を保管する端末で、署名対象の割当を含む選択状態を確認し、4種の役務鍵の所持署名を作成する。

   ```bash
   misaka --network testnet-12 --rpc "$WRPC" mining prove-tb1-keys \
     --pinned-block "$SINK" --assignment "$ASSIGNMENT" --seat "$SEAT" \
     --custody "$CUSTODY" --output-proofs "$PROOFS"
   ```

2. 公開資料 `$PROOFS` をBond所有者に渡す。所有者は既存の書き込み可能な署名履歴ディレクトリを `OWNER_JOURNAL` に指定する。再試行でも同じ履歴を使う。同じ割当・席を自ノードで確認し、Bond所有者署名と別の手数料UTXOで、通常の鍵登録packetを作成する。

   ```bash
   misaka --network testnet-12 --rpc "$WRPC" mining bind-tb1-keys \
     --pinned-block "$SINK" --assignment "$ASSIGNMENT" --seat "$SEAT" \
     --owner-seed "$OWNER_SEED" --proofs-file "$PROOFS" --owner-journal "$OWNER_JOURNAL" \
     --funding "$FUNDING_JSON" --output-packet "$PACKET"
   ```

3. 送信時は `mining submit-paid-hex64 --packet "$PACKET"` が現在のテンプレートで登録を再照合する。受理した選択blockと席の登録を確認する。実役務の秘密鍵とstorage.keyは役務端末に、Bond所有者の秘密鍵は所有者端末に保持する。
