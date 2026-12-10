# Mac Studio RDC 統合後の残作業

## 追記：2026年12月10日 16:57 JST の実行準備

通常登録の storage mass 超過に対する修復ソースを確定し、Mac の実行用パスへ新規配置した。`normal_owner_replacement_v2.py`、`prepare_replacement_pacing_plan_v2.py`、`normal_replacement_batch_locks_v11.py` の独立検証は131項目すべて成功。元の owner0 資金受理、失敗したv10バッチ、旧helperは変更していない。

修復は通常の追加資金100,000,000 sompiと、元資金を含む正確な2入力のself-sendを用いる。登録に使う出力は元担保+50,000,000 sompi、手数料上限は従来どおり各5,000,000 sompi。追加額は返却可能な通常残高であり、担保額や報酬制度の変更ではない。実際の未署名見積もり・送信・4台受理は今後の実証である。

現在は別RFC作業のRust資格確認バッチが共通native-validationロックを保持しているため、こちらの実送信・ブロック進行・作業checkoutへの追加コミットを待機している。別プロセスを停止せず、そのsource freezeを維持している。最後に実受理した状態はblue5698 / DAA2848。新owner0の登録署名は未作成である。

後続のhistorical GC2・KEY06・C1接続は310の独立した定義済みケースを通過し、46ケースを実ロードオブジェクトの同一性確認付きで再実行した。これらはソースと合成transportを用いる接続検証であり、実native installation・Claim受理・MOE3決済・POSITION残高一致の証明ではない。初回Gen6には既に固定したplanner v2 / verifier v1 / tail v1を使い、旧scopeのpendingを新しいhelperに付け替えない。

修復配送証跡: `rdc-c462-completion-evidence-20261210/continuation-registration-funding-repair-v2-01/delivery-receipt.json`（SHA-256 `4e296335ed161ed8baccdc4fbf2588dd64b05484d2c7147fac6432b3beabc0c2`）。再開チェックポイント: `continuation-root-checkpoint-registration-repair-01.json`（`0beaa28b63f0febdb3fce27a82b4c373a2f1766ed1453fbc22de396fffe2e402`）。原511ファイルのSOURCE_MANIFEST.jsonは変更していない。


2026-12-10 JST。既存の隔離4ノードDevnetで継続中。固定Rust候補は `a243b386b100a4d3d029e5e0b0182f351bcaacff`、実運転中の既存P2は `a614342e3e1f9f6b894407ab6ae8c76de5f4040a`。Python・運用資料の追加commitを、この2つのバイナリの埋め込みcommitと混同しない。

## 現在の実到達点

- 元の511ファイルはSHA-256照合済み。Rust候補39件は20件を現ソースで吸収、19件を後続の統合修正で置換したと確認し、原本を保持している。
- 固定a243候補の型検査、9対象のテスト生成、Mac Node/CLIビルド、実CLI所有者拒否12ケースが完了した。実回帰は一意1,571件：1,557 PASS / 5 FAIL / 9 ignored。公開GC2の180幅と隔離共有calendarの10幅の不一致による5失敗を保持しており、全件合格や公開資格を意味しない。
- 既存P2のowner recoveryは、生成済み3 childを再生成せずに実4台の観測を完了した。後継世代用の61 fee UTXOも通常受理済み。61件は資金配分であり、その全額を手数料として支出した意味ではない。
- 通常の8退役が完了した。旧担保・未決責任・署名済み原契約を保持し、旧担保を引き出していない。4つの新owner鍵を通常CLIで生成し、真正runtimeの保護対象へ結合した。
- 登録関連11処理のうち、最初のowner0資金供給1件が通常受理された。到達点は **blue 5698 / DAA 2848**。続く登録の未署名見積りでstorage mass 842,105が通常上限480,000を超え、署名前に停止した。登録の署名・送信は0件。元の受理済み送金と失敗ログを保存している。
- 資金修復はソースレビュー中。担保額と手数料上限5,000,000 sompiを維持し、owner0への有限なordinary topupと、元funding＋topupだけを使う2入力self-sendを通常CLIで行う案である。修復後の登録用出力は担保＋50,000,000 sompi。元funding receiptを修復後の別取引へ書き換えない。追加資金100,000,000 sompiの実未署名見積りは4台一致、手数料250,000 sompi。**修復送金はまだ未実行。**

## 優先順と完了条件

| 順序 | 残作業 | 現在の判定・必要な実証 |
|---|---|---|
| 1 | 固定Rust候補の検証・候補パッチ採否 | 実行と採否の照合は完了。公開向け5 FAILを保存。公開設定の正規接続は別工程で、skipや期待値緩和はしない。 |
| 2 | Node・CLIと4台の起動設定照合 | a243候補の実commit/digest、P2互換入力、所有者拒否12ケースを確認。P2決済はa614の固定4台を継続。新Minimalへのruntime切替と通常adoptionは未実施。 |
| 3 | 既存P2の通常登録を完了 | owner0資金の通常修復→owner0登録→残3ownerのfunding/登録/能力登録9処理。既存prefixと全4台の実受理、元blue5750・release DAA2957、署名前の残件reserveを照合する。 |
| 4 | 後継世代・資料容量・成熟を成立 | 実ROLE選出→元KEY06署名→HCR→61 feeの正規bind/reload→CHO＋2証明→真正runtime更新。初回Gen6後の未署名の適格な境界でのみ容量adoptionを検討し、実registration DAA＋1000とnative Panel適格性を確認する。 |
| 5 | 同一Claimと正規の確認Work | 最初の自然当選Originalをimmutable targetに固定する。targetのFinal・Award・自身のselected GC2/C1を確認してから後続Workへ進む。各jobのC1選択完了後に次をinstallする。最大16自然attempt・同時Court10を保持し、17回目や対象変更を自動追加しない。 |
| 6 | 同一ClaimのMOE3・POSITION配分 | 実認証Work・別EXECアンカー・成熟・Court条件、単一Ticket消費、原資・実支払・POSITION保存式を4台で照合する。空childや準備ファイルをWorkや決済に数えない。現時点では未完了。 |
| 7 | 新Minimalの通常lease・canonical setup | 採択済み5項目とPanel5%決定は保持する。必要な具体的profile数値、現在親、有限authority、資金、通常adoption、lease/setupの実受理を準備する。launcher/Borsh接続はソース統合済み、実adoptionは未実施。 |
| 8 | 新Minimalの独立候補・resident正試験 | ユーザー確認により、4ノード・Miner・Panel全鍵は1人の管理。1つのcontrol groupとして記録する。現在の鍵を独立4者とは数えず、Minerを除いた独立2groupという正試験条件は未充足。 |

## 主な証跡

- 固定候補の全結果：`/Users/wata/Downloads/palw-testnet-work/rdc-wip-c462-merge/docs/devnet/RDC_NATIVE_QUALIFICATION_20261210.ja.md`
- 13件の通常処理（5退役用資金供給＋8退役）の実receipt集約：`/Users/wata/Downloads/palw-testnet-work/rdc-c462-completion-evidence-20261210/continuation-retirement-stage-actual-completion-01.json`（SHA-256 `24ae9ff314a5aef74bafc9dc0a9e1276dcd0f7f43d1ceddbc65eed153aab5f28`）
- 新4鍵のpublic receipt：`/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210/continuation-replacement-keys-v10-01/keys.json`（`f8e4ded5e65cf7a4fbc45840347dbcbe3e35476ee1180847561b1c69d0c58966`）
- 現runtime：`/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210/continuation-key-bind-operation-v10-01/current-context.json`（`e465cc7f125721368f251da5cdefd1262b0ea4695bcda3250023a0de199e31eb`）
- 登録停止の実記録：`/Users/wata/Downloads/palw-testnet-work/rdc-c462-completion-evidence-20261210/continuation-registration-storage-mass-blocker-01/observation.json`（`e879004b1db7c35815ea48f83cdc2653dfbe0a2917dde91ba04213b3c2815163`）
- 修復用の実未署名4台見積り：`/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210/continuation-registration-repair-prequote-02/review.json`（`a710bf3bf7db4dea64157e0a77bfa9f9078913a49cdd6df8e5f7b0f5a5380699`）
- 同一Claimの後続WorkとC1の順序：`/Users/wata/Downloads/palw-testnet-work/rdc-c462-completion-evidence-20261210/continuation-confirming-work-order-01/CONFIRMING_WORK_AND_C1_ORDER.ja.md`

ローカル統合ブランチは `codex/rdc-resident-setup-integration`。公開T12への配備・発効および `pre` pushは行っていない。原511ファイルと `SOURCE_MANIFEST.json` は維持し、この進捗表の旧版を別保存した。
