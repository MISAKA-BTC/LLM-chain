# TB1担当への引き継ぎ　2026-12-20

## そのまま渡せる指示

TB1担当がここから統合、残実装、検証、公開Testnet12の更新を一元管理する。下記の実装コミットをTB1の最新作業へマージし、**次回の通常Fenceで、今回の統合対象のうちEVMのPQ化だけを除いた全項目を有効にする**。実装のマージと公開発効を分ける。欠けている通常経路・移行・検証もこの作業に含め、残件を黙って次のFenceへ送らない。未採択の合意値や資産保全上の不合格が残る場合は候補固定前に具体的な判断点と影響を報告し、解消して同一候補で進める。検証不足のまま発効日だけを先に固定しない。

EVM本体、既存取引、残高、nonce、入出金、旧履歴は維持する。EVMの新PQ移行・鍵登録強制・署名切替を公開で発効させない。UTXO・市場署名のML-DSA-87と、EVMから独立したネイティブAccountの対象は残す。今回の変更はTestnet12の発効範囲に適用する。Mainnetの最終要件の撤回、Mainnet発効、実資金操作は含まない。MODEL_RULE_UPDATEとGenesisからの全Work再実行は将来候補のまま。既設QF1のREVIEW_HOLD、MAD2限定初回発効点を流用しない。

## マージ元と作業場所

- 取り込み元は `codex/mainnet-market-optimization` の実装先端 `d1d60494bb5a9a9a2fe5383684dacd59815c5558`。下記の手順では、この引継書だけを追加した直後のコミットまで取り込む。作業場所は `/Users/wata/.codex/worktrees/mainnet-initial-1220/market`。
- `codex/mainnet-initial-1220` の `9d5ade68d93c30545c37bd149706f56112a2c486` は上記の祖先。別マージ、個別cherry-pickは不要。設計は `dc61764c97` と後続修正に準拠。旧6分版は履歴互換専用。
- 受け側は `/Users/wata/.codex/worktrees/t12-feedback-1216/MISAKA-testnet` の `codex/t12-feedback-1216`。事前確認時は `df09a44755a0da0fb5fcbdbc4d530101609efa8a`。ここに固定して巻き戻さない。未コミットのRFC-0007、ADR-0007、RFC-0020を確認した。担当が作業を保存した最新コミットを使い、他の作業をstash、reset、上書きしない。
- 上記2点の共通祖先は `7c4b7c7ddd2ac8172ca257546fba7502de418a36`。実装側固有59件、TB1側固有26件。実装差分162ファイル。git merge-treeの内容競合はPLANS.mdだけ。受け側の更新後に再検査する。

### TB1側で実行

受け側の保全後、ビルド中のcheckoutは動かさず、新しい統合worktreeで開始する。最初のブロックは読取と衝突予測のみ。srcの親が実装先端と一致し、追加がこの文書1件だけであることを確認して次へ進む。merge-treeの終了1は競合を示す。

```sh
cd /Users/wata/.codex/worktrees/t12-feedback-1216/MISAKA-testnet
implementation=d1d60494bb5a9a9a2fe5383684dacd59815c5558
src=$(git log -1 --format=%H --diff-filter=A codex/mainnet-market-optimization -- docs/maintenance/tb1-next-fence-1220.md)
git show --stat "$src"
test "$(git rev-parse "$src^")" = "$implementation"
dst=$(git rev-parse codex/t12-feedback-1216)
git status --short --branch
git merge-base --is-ancestor 9d5ade68d93c30545c37bd149706f56112a2c486 "$src"
git merge-base "$dst" "$src"
git diff --stat "$dst...$src"
git merge-tree --write-tree --name-only "$dst" "$src"
```

```sh
integration="$(dirname "$PWD")/tb1-next-fence-1220"
git worktree add -b codex/tb1-next-fence-1220 "$integration" "$dst" &&
  cd "$integration" && git merge --no-ff --no-commit "$src"
git status --short
git diff --name-only --diff-filter=U
```

1. PLANS.mdにはTB1の世代・費用・署名済み取引の復旧記録とMainnet初回実装の両方を残し、本指示を次回Testnet12の対象として先頭に記す。GOALS.mdとRFC-0020も手で照合。片側の一括採用は禁止。
2. 自動マージされた `consensus/src/pipeline/virtual_processor/processor/template.rs` はTB1のROLE共同搬送、重複・古い支払いの除外、競合時の繰延べと、市場の予約、取消優先、Mass・検証枠が同時に働くか確認。TB1の復旧、原期限、支出journalを保持。RPC op 227/243、paramsのidentity・validation、fork_id_v1、MinimalGC2、common_admission、UTXO検証、journal・undo/redoも照合する。
3. 解決したファイルだけをgit addし、`git ls-files -u` が空、`git diff --cached --check` と `python3 -B docs/maintenance/check_design_docs.py` の結果を確認。マージをコミットし双方が祖先であることを確認。未解決の接続を続けて修正。TB1側が進んだ場合は再統合と影響範囲の再検査後に固定し、受け側へfast-forwardできる形にする。

## 同一候補へ接続する対象

| 対象 | 実装入口、残作業、合格条件 |
|---|---|
| TB1・ROLE・MAD2 | TB1側の最新の復旧・世代交代・支払元分離・重複防止を維持。4席と署名済み取引の再編、費用・役務、次世代への移行、既存BFT決定と全7モデルの採掘認可を照合。既決案件を再送しない。 |
| 初回資本配賦 | `bond capital-preflight`、`assign-capital --continuity`、op 227。発効前後で全対象の重み、枠、予約、不足を比較。所有者が許した総額・配賦先のみで再計画し、不足時は署名保留。部分成立、先行配賦、再編で再試算し既受理Job・Claimを保護。 |
| 低活動時の成熟・拘束回復 | `mining mine-paid-series` のfollow-onから独立原資・通常役務・元契約の認証を経て成熟、決済、予約解放まで完走させる。現状はGC2の保留・再開検査まで。最終Job後の資金循環、応答消失、再起動・再編時の一回性を実証。Heartbeat・経過時間だけで成熟不可。旧債務は支払先・残高・原期限・責任を保存。 |
| 上場と通常市場 | BFT採択後のListing発効を市場別の起点とし、15合意分×40回、単一価格・数量比例。第40回の清算と全残余解放後、10合意時間で空のCLOBへ。価格・同値FIFO、ブロック内取消優先、部分約定・板維持。旧注文を転用しない。MOE3内部購入・永久LP、実準備金と資産保存を確認。既存・genesis市場は移行規則を固定し、起動時に時計を初期化しない。 |
| 最適化8項目 | ネイティブ実行、価格別差分集計、決定論的清算、署名成功キャッシュ、所有者別予約、DB一括更新、メモリ・CPU・検証量上限、PALW併走。実測前に合格値を固定し、同一機材・入力で最適化前後と実推論への影響を計測。必要スペックを上げない。 |
| MDC-24 | 上場・連続板の確定かつ成熟した適格売買Burnを一度だけ計上。80%、120合意秒、24時間分散、最大5倍、連続30日上限、未消化失効を検査。再編時のCredit・発行・予約、旧発行残高の移行を照合。共謀、価格操作、検閲、報酬目的再編の正常参加との差と既知の増益例を再評価し、数値・経済条件を候補固定前に採択する。 |
| 同期・資産保護 | RFC-0018の認証済み信頼起点、Pruned／ArchivalのIBD、旧DB途中更新・再起動・再編・復元後のroot、残高、原期限、未決資料、二重払い防止。信頼する過去状態と自分で検証する範囲を参加手順に明記。 |

### 先に解消する接続上の注意

- `consensus/core/src/config/params/pq_fence.rs` は `APPROVED_T12_PQ_FENCE = None`。現行の一括切替は `evm_pq_launch` と `t12_pq_rules` を連動させる。**一括PQ切替を有効にしない**。Falconの設定だけを空にしてもEVMのPQ切替を防げない。ネイティブAccountで独立発効が必要な処理は、版付きの非EVM規則に分離し、共有の検証条件を緩めず実装する。新旧のウォレット、RPC、mempool、テンプレート、ブロック実行、復元で既存EVMの署名受付・残高・nonceが変わらず、新PQ専用取引が発効しないことを境界前後に検査する。
- v6は新設の隔離paid Devnet、MinimalGC2のArchival経路で準備した。公開既存DB向けの移行と発効設定、両同期の接続が必要。隔離版の750秒での受付停止は認証済み乱数がない場合の挙動。600秒・750秒の区切り、ランダム終了の供給源と欠落処理、価格帯、薄い板、容量・料金、MDCの成熟・起算・上限を公開用に決める。合成入力、隔離用ID・鍵・時計、Devnet専用ノードを公開配備しない。
- この資料作成時点でローカル回帰、試験DB、部分負荷、発効前の隔離4台再開の記録あり。v6の全40回から連続板、実推論併走、決済・再編・両IBDを同じ公開候補で実証していない。実装先端のMac隔離時計付きdevビルドは終了0（304.73秒、activeclock2.log）。この版での発効試験は未実施。実装側の隣の `../checks/clock-work` は未完成の隔離Falcon試験で、マージ対象外。公開設定・鍵・DB・プロセスは本作業では変更していない。

## Fence前後の実行順

1. TB1担当が正規選択枝、稼働版、DB、未決契約・支払予約、4台の状態と復旧点を採取。旧確定履歴を再生し、新旧の受付・適用境界と世代を固定。採択済みのパラメータ、paramsId、scheduleId、前身、Fence条件を一つの表にする。非合意の改善は同梱し、別Fenceを増やさない。
2. 統合コミット、Cargo.lock、toolchain、features、ビルド先、ディスク余力を固定。`utils/tests/build_commit.py` で40桁を照合し、型検査・対象回帰・隔離4台で境界直前、境界、直後、再編と再適用を確認。Linux配布版は固定ソースごとに一括作成し、AGENTS.mdのビルド先ノード停止・復帰、埋込commit・SHA256確認を守る。
3. 通常は正規selected DAA＋100を基準に全4台の準備時間を確保し、既存の発効規則に沿って同一Fenceを設定。古いログのDAAやBlueを転記しない。発効前の不一致は配備を止めて原因を解消。発効後の障害時は二重署名・二重送信を止め、台帳とjournalを保全し、非互換な旧版へ戻さない。
4. 公開4台で同一の確定対象と認証済み親を比較。ブロック、DAA、状態root、UTXO、役務、受賞、決済、モデル別市場段階、注文、価格、数量、手数料、予約、返金、Burn、Credit、発行残高、EVM据置を記録。通常の有償Jobから次Jobまでと、実際のListingから10合意時間後の切替まで追跡する。発効通過と実動合格は別々に記録する。
5. PLANS.md・GOALS.mdに採択、実装、隔離検査、公開Testnet発効と実証、Mainnet判定を分け、両親commit、最終版、実行物、profile、実行コマンド、結果、未達と証跡を残す。

[初回要件・各試験の限界](mainnet-initial-1220.md) · [v6の検査・照合手順](listing-clob-1220.md) · [容量検査の実測](../evidence/palw/mainnet-v6-capacity-1220.json) · [公開側運用](testnet12-public-cycles-1217.md)
