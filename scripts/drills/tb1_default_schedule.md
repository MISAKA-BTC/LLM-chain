# 隔離TB1KEY06の既定日程レビューと鍵登録

この手順はRFC-0006の[既定日程](../../docs/rfc/0006-tb1-randomness-and-release.md#隔離tb1key06の既定日程と実受理による進行)が有効な新規後継割当に適用する。選択親、採択済みprofile、既存予約からNodeが一つの日程を導出し、4席が同じ提案を照合してから署名する。適用境界は共通の `default_schedule::required_for_assignment` が判定する。既存契約の原期限・担保・署名検証は元の経路を維持する。

公開testnet-12の配備・有効化は別工程である。この実証では `devnet-1` と、実ノードと同じ二つの固定profileを使用する。`--paid-devnet-profile` はgenesis manifest・そのSHA256・economicsファイルの3引数、`--gc2-isolated-profile` は隔離profile・そのSHA256の2引数を取る。`--override-params-file` は併用しない。日程のblue cutやDAAをCLIへ入力する項目はない。

以下はBashで使う共通prefix。`MISAKA` はcommitとSHA256を照合した候補CLI、`WRPC` は対象ノードの数値loopback endpointを指定する。今回の4台では `127.0.0.1:38130`〜`127.0.0.1:38133`。profileの各ファイル・digestは稼働中の引数と保存済みの隔離構成に一致させ、`SINK` と `ASSIGNMENT` は同じ選択枝で実測した値を使う。

```bash
MISAKA_ISOLATED=(
  "$MISAKA" --network devnet-1 --output json --rpc "$WRPC"
  --paid-devnet-profile "$PAID_MANIFEST" "$PAID_MANIFEST_SHA256" "$ECONOMICS"
  --gc2-isolated-profile "$GC2_PROFILE" "$GC2_PROFILE_SHA256"
)
```

このprefixは以降のレビュー・所持証明・鍵登録・提出で共通に使う。公開testnet-12のendpointやprofileへ差し替えて実行しない。

## 署名なしの4台レビュー

4台を同じ選択sinkで固定し、各ノードに接続して次を実行する。各出力先は未作成のファイルを指定する。

```bash
"${MISAKA_ISOLATED[@]}" \
  mining review-tb1-key-terms --pinned-block "$SINK" --assignment "$ASSIGNMENT" \
  --output-successor-proposal "$PROPOSAL"
```

このコマンドは公開資料のレビューとファイル保存だけを行い、署名や資金拘束は行わない。手数料入力を照合するときは `--funding "$FUNDING"` を追加する。出力の `bindingFunding` に実入力・釣銭・payload長・compute／transient／storage Mass・手数料・許可済み上限を返し、上限不足なら署名前に失敗する。支払者鍵を読む必要はない。Nodeのnative導出と、CLIが認証したcarriageからの導出が一致しなければ失敗する。履歴状態が必要な場合、CLIはprofileの上限内で選択親ヘッダーをたどり、GC2のSecurityParentと、元状態をcommitした子ヘッダーを照合する。

標準出力は次の値を含む。

| 出力 | 照合内容 |
| --- | --- |
| `pinnedBlock`、`statePoint`、`assignment` | 問合せした選択ヘッダー、その親状態、選択された後継割当。 |
| `defaultSchedule` | 適用対象では `true`。 |
| `splitTerms` | 後続の所有者・運用者署名が明示的に承認するterms digest。 |
| `proposalHex`、`successorProposal` | 正規Borsh提案の全バイトと保存先。 |
| `successorScheduleCommitment` | 提案に含むopeningのcommitment。 |
| `terms.sourceParent`、`terms.rulesVersion`、`terms.defaultRules` | 導出元の状態点、規則版、profileが採択した生成・探索条件。 |
| `terms.proposalBytes`、`terms.proposalHex` | 472 Bと同じ正規提案。 |
| `terms.originalOpening`、`terms.proposedOpening` | 前任がcommitした元日程と、既定規則で導出した後継日程。 |
| `terms.nativeAllocationReview`、`terms.conditionalChecks` | 現在の共有枠審査と、実取引の受理時に残る条件。 |
| `terms.fundsCommitted` | `false`。この照会で資金を拘束していないこと。 |

4台の `pinnedBlock`、`statePoint`、`assignment`、`splitTerms`、`proposalHex`、`terms` と、保存した提案ファイルのSHA256を照合する。Node・CLIの埋込みcommit、SHA256、profile ID、4台のpeer IDを同じ記録に残す。比較中にsinkが変わった場合は署名せず、選択状態をそろえて再レビューする。

提案ファイルのwireは次の固定長である。

| 範囲 | 内容 |
| --- | --- |
| 0–63 | `source_parent`、64 B。 |
| 64–71 | `rules_version`、little-endian u64。 |
| 72–471 | `ScheduleOpening`、400 B。 |

初回復旧の `initial-successor-schedule.borsh` は別の400 B資料である。この提案ファイルとして渡さない。

## 同じ提案の再照会

`getPalwFenceSchedule` のviewは `tb1-successor-proposal-v6`。keyを `TIP/ASSIGNMENT` にすると既定提案を返す。保存済みの提案を現在の親で再検査する場合は `TIP/ASSIGNMENT/PROPOSAL_HEX` を使う。最後の値は保存した472 Bの全hexである。

レスポンスの `viewJson` には `point`、`statePoint`、`assignment`、`proposalHex`、`terms` が入る。元sourceが現在の親と異なる場合も、Nodeはその選択祖先性と認証済みの元状態を調べて再導出する。提案が台帳へ登録済みなら保存済みの全バイトと照合し、現在の容量を再検査する。source、規則版、openingの変更、必要履歴の欠損、容量不足は受理成功として扱わない。

## 運用鍵所持証明とBond所有者の署名

4台で照合済みの同じ提案と `splitTerms` を各席へ渡す。運用者は既存custodyとjournalを使い、現在のsinkで同じ提案を再検査して所持証明を保存する。

```bash
"${MISAKA_ISOLATED[@]}" \
  mining prove-tb1-keys --pinned-block "$SINK" --assignment "$ASSIGNMENT" --seat "$SEAT" \
  --custody "$CUSTODY" --split-terms "$SPLIT_TERMS" --successor-proposal "$PROPOSAL" \
  --funding "$FUNDING" --output-proofs "$PROOFS"
```

新規KEY06の所持証明には `--funding` が必要で、実入力のunsigned native quoteを既存上限と照合してから署名journalを固定する。全4席の入力をレビューしてから最初の署名を作成する。出力の `proofBytes` とファイル長、`assignment`、`seat`、`splitTerms`、`successorScheduleCommitment` を照合する。TB1KPF06は本文と同じ472 B提案、運用鍵の署名、3用途の通信鍵所持証明を運ぶ。所有者と運用者はcoreの `BindingConsent::Schedule` と同じterms digest・domainを使用する。termsはsource・規則版・openingを含む提案全体へ結合する。3用途の通信鍵所持証明は従来の本文と用途別domainを維持する。

Bond所有者は対応する証明、同じ提案、既存の所有者journalと、承認済みの別手数料UTXOを使う。

```bash
"${MISAKA_ISOLATED[@]}" \
  mining bind-tb1-keys --pinned-block "$SINK" --assignment "$ASSIGNMENT" --seat "$SEAT" \
  --owner-seed "$OWNER_SEED" --proofs-file "$PROOFS" --owner-journal "$OWNER_JOURNAL" \
  --split-terms "$SPLIT_TERMS" --successor-proposal "$PROPOSAL" \
  --funding "$FUNDING" --output-packet "$PACKET"
```

`FUNDING` は通常の `point`、`output`、`accepting_daa`、`payer_seed`、`fee_cap` を持つ。KEY06は提案分だけwireが増えるため、旧KEY02等の実費を新packetの実費とみなさず、対象候補でMassと許可済み上限を先に確認する。既存Bondを手数料へ流用しない。出力の `transactionId`、`fundingOutpoint`、`feeSompi` と保存したpacketを照合し、実費が承認済み上限内であることを確認する。

署名済みpacketの提出は通常の有償経路を使う。

```bash
"${MISAKA_ISOLATED[@]}" \
  mining submit-paid-hex64 --packet "$PACKET"
```

4席の各取引について、4台の同じ選択点で受理block、TB1KEY06の全バイト、役務鍵、同じterms、保存された472 B提案、手数料の釣銭を確認する。4席の鍵登録後も、前任定足数による後継認可、資金条件、実際のhandover受理が必要である。Original・G14・GC2・Final・受賞・MOE3・POSITIONは、それぞれの通常入口と元期限で続けて検証する。

## 回帰の対象

- CLIは任意の400 B日程入力を受け付けず、提案を渡す署名コマンドは明示的な `--split-terms` を要求する。
- TB1KPF06はsource・規則版・openingの差替え、途中切断、旧tagの混在を拒否する。
- native受付は非選択祖先のsourceを不正入力として拒否し、必要履歴が取得できない場合は履歴エラーを維持する。
- 保存済み提案、旧契約の署名と原期限、容量・責任、restart・reorg・IBDでの復元を確認する。
