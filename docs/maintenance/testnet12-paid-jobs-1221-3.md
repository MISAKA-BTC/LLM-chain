# 12月21日 担当3　有償JobからFinalと後続Jobまで

専用枝 `codex/t12-1221-3` の基点は次回統合用 `6ba440861628b9420ab12abfb0170c57a97ae126`。第1候補の固定ソース `d153a6f22a` には適用していない。HANDOFFのSHA256SUMSは5件一致。次の3件は基点の祖先であり、既存の通常経路を利用した。

| 統合済み | 今回の接続と判定点 |
| --- | --- |
| `c35bbf7d70` 選択窓と保留巡回 | `fast_cycle/jobs.rs` の supply、complete_pending、fundable で同じ原資条件を使用。Original と審査料の所有者・ロック・残高・coinbase支出成熟を選択DAAで再照合。審査料は正の釣銭が必要。再起動時に準備記録から復元できず、予約だけが残った場合は署名を停止する。 |
| `1e11f4355e` 資料要求の巡回 | `ready_fees.rs` で一時的な履歴欠落を再取得対象に含める。別件を走査してから同じ枝でも戻る。内容不整合や権限エラーを一時欠落に変換しない。 |
| `7ec897a41f` Final再照合 | `paid_submission/selected_replay.rs` と `gc2_original_receipt/final_owner.rs` で別提出者の同じOriginalの搬送中はそのtipだけ待ち、選択親の完全なattempt・receiptを照合。保存済み署名やtip上の要求は成功証跡に数えない。`palw_fast_worker_v1/minimal_review.rs` も選択済みownerがあれば履歴読込前に重複を抑止。 |

## 並行開始前の検査

担当1が固定候補で実行する。対象は既存の有限なv2 Job契約。標準G14の契約条件を変更しない。独立した2件を同一sequenceで検査する場合、AとBは各holderの公開資料ディレクトリとする。既存の署名済み `fast-cycle-worker-policy-v1.json`、`autonomous-operation-policy-v1.json`、その認可対象の有効な単一計画 `common-fees.json`、`resident-job-template-v2.borsh` を使う。秘密鍵やjournalは集約しない。計画の拡張ファイルは自動合成しない。

```sh
misaka palw resident-authority parallel-jobs --jobs 2 --sequence "$SEQ" --daa "$DAA" --holder "$A" --holder "$B" --json
misaka palw resident-authority parallel-jobs --jobs 2 --sequence "$SEQ" --daa "$DAA" --holder "$A" --holder "$B" --pinned-block "$TIP" --json
```

1. 1行目はオフライン。worker、支払者、Jobの3者署名、元の範囲、認可計画、holder鍵の重複、各用途・後続枠を含む指定済みoutpointの競合を確認する。B省略、Aの別名、原資共有は失敗が期待値。異なる鍵だけで実体の独立性は証明できない。運用者と責任主体の独立性は別途照合する。
2. 2行目は対象ネットワークの通常の接続設定で実行する。TIPは同期中の最新selected sink、DAAはそのヘッダ値。tipが動いたら両値を更新して再読する。検査対象はヘッダがcommitした親状態。認証済みlease・後継辺は通常workerと共通の `JobTemplateV2::selected_lease` でたどる。Bond所有者、該当sequenceの未拘束な手数料ペア、搬送原資候補、queue、既存予約を照合する。`court6h_job_capacity.rs` は使用中のJobとClaimに2件分を加え、件数、compute mass、transient mass、verification units、期限内の資料量、旧契約の負荷を確認する。残り1枠の二重計上は禁止。
3. この検査は読取り専用。出力の `selectedFundsChecked`、`capacityReserved`、`nativeAdmissionConfirmed`、`submitted` はfalse。UTXO現存・額・成熟、動的な収入と釣銭、残予算、実時計、lease個別の保存余地、候補集合、競合は署名と受付時に通常worker・nativeで再判定する。実際の予約・受付は個別の順序付き遷移に従う。profile上限、別holder、独立原資、検証容量のいずれかが足りなければ不足として記録する。

## 担当1向けの後続Job実証手順（未実行）

- 同一固定版のcommit、SHA256、features、genesis、profile、開始時の選択親・root・DAA、各holderの認可ID、上限、通常workerの開始記録を保存する。対象会期の件数と費目上限内でAとBを用意し、Bには未成熟のAの報酬を含めない。開始後の手動署名、資金補充、設定変更のある試行は診断扱いとする。
- 同一sequenceに空きがある場合、通常holderを並行運転する。AのFinalや決済前にBの独立offerを選択枝が受理したことを、両offer ID、sequence、slot、役割別outpoint、使用前後のCourt予約、受理ブロックで照合する。同一sequenceの並行受理と、次sequenceへの自律移行は別々に判定する。
- 後続の検査では、事前認可済みの次sequenceを含む2 Job枠を使い、先行案件が保留でも次の有効窓を走査することを確認する。会期上限が2件なら同一sequence試験とは別の試行に分ける。実際の推論開始時刻と間隔、自然当選、Original、同じ予約のClaimへの引継ぎを記録する。自然落選、窓外、容量待ちは成功に数えない。別試行を合算しない。
- 原契約のproducer除外、正規G14の同時1席、全体再実行、承認、原期限、資料要求・反証、係争時のCourtを確認する。既存版の追加義務は当該契約に限定する。履歴欠落からの再取得、予約後の再起動、選択枝変更は隔離回帰で別に確認する。正規交代時は元割当ID・候補順・位置・責任lotを追い、旧署名を引き継がず新担当の完全再実行を確認する。
- 自動Finalが別提出者と競合しても選択枝の成功は1件。4ノードで同じ選択親にそろえ、Claim、Original、close、slot、承認、actor、完全なattempt、Final marker・DAA、receipt、rootを比較する。reorgで外れたreceiptを成功に数えず、原期限と係争状態を再照合して再開する。単一template用の `observe_successor_four.py` の結果だけで複数holderの並行性を判定しない。

## 担当1に集約する判断と依存先

[RFC-0008 §2.1](../rfc/0008-g14-panel-and-verification.md) の新規契約向け予備順位は未発効。予備数、担当区間、切替条件と資料提供機会の判定、再実行・搬送費、証拠容量、最悪時の誤承認リスク、正直参加率の前提、発効条件の採択が必要。複数の独立Final提出者を運用する場合も各自の認可と原資が必要。今回の重複抑止は新しい提出権を付与しない。

[RFC-0011](../rfc/0011-gate-c-and-consensus-credit.md) の既存最小検証契約では既設の `minimal_review/admission.rs::advance` を使う。`successor_exchange/minimal_review.rs` は元の選択履歴と `check_replacement_scope` を確認し、交代済みの保留署名を除外する。履歴が選択枝にない場合は保留し、最大8件ずつ巡回する。P2Pでの取得・伝播は担当4、回収・決済会計は担当5。共有PLANS、統合、実動の判定は担当1。

## 試験の引継ぎ

担当3はビルドなし。システムPython 3.9は `hashlib.file_digest` 非対応のため、導入済みPython 3.14で既存setup 89件・acceptance 68件を再実行して合格。これらはドリル側の検査。Rustの構文確認はrustfmtで実施し、型検査・Rust回帰・ノード実動・公開発効・公開実証は未実施。

```sh
for suite in setup acceptance; do
  /opt/homebrew/bin/python3 -B -m unittest discover -s "scripts/drills/isolated-resident-controller/$suite" -p 'test_*.py' -q
done
```

以下は担当1が統合版で共有targetと対象環境のfeaturesを確認後に直列実行する未実行コマンド。対象が0件のfilterは合格にしない。

```sh
cargo test --locked -p kaspad --lib --features evm -- selected_job_window blocked_cycle_yields fast_cycle ready_fees::tests minimal_review::tests resident_mining::tests
cargo test --locked -p misaka-cli --bin misaka -- short_close_tests parallel_jobs
cargo test --locked -p kaspa-consensus-core --lib --features evm -- fast_cycle parallel_jobs unsigned_capacity canonical_final_index_ignores_legacy_label_owner_and_replays_exactly absent_candidates_advance_only_at_original_response_boundaries
cargo test --locked -p misaka-palw-remote --lib -- tb1_exposure::resident_authority
```

特に `selected_job_window_rechecks_both_fee_maturities_after_rollback`、`blocked_cycle_yields_to_next_cycle_without_widening_authority`、`completing_a_pending_job_does_not_skip_the_next_retained_intent`、`deferred_material_retries_only_unavailable_history`、`retired_seat_never_transfers_an_approval_to_a_replacement`、`competing_final_is_a_tip_local_wait_and_never_a_receipt` と `parallel_jobs` 各件を結果で照合する。
