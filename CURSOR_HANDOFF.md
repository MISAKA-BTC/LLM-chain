# Cursor引き継ぎ：隔離Devnet PALW受賞と並行Court

更新日: 2026-12-06（JST）

## 最初に確認すること

- 作業worktree: `/Users/wata/Downloads/palw-testnet-work/mac-devnet-2b67d21d6`
- Devnet状態・DB・journal・証跡: `/Users/wata/Downloads/palw-testnet-work/mac-devnet-v5`
- `HEAD`: `e871dd3ea09f7ed55d0462391cbeb045df4e9673`。作業ツリーは未コミット差分あり。必ず `git status --short` と差分を読む。
- 正本はこのworktreeの `AGENTS.md`、`docs/PRINCIPLES.md`、現行RFC・ADR。ユーザー指示の通り単一担当・単一worktree・単一4ノードDevnet。公開testnetへの操作は禁止。DB直接書換え、旧署名契約の遡及変更、検査無効化、架空当選・署名は禁止。
- 今回確認時、`misaka-rfc12-private-node` 4台およびsupervisorは稼働していない。`node-1/node.log` には2026-12-06 11:37 JSTの正常停止ログがある。停止原因は未調査。再起動前に他3台、DB、ポート、選択親、journal、署名窓を調べる。
- 以前のバイナリとCargo targetがあった `/private/tmp/palw-g14-admission-sdk-target` は今回存在しなかった。削除原因は未調査。別の保存済み同一digestバイナリ・キャッシュを探し、存在を確認するまで利用可能と仮定しない。実空きは確認時約82 GiB。無断削除・`cargo clean`・DB複製は禁止。

## 目標と達成済みの実証

同一の新規v5有償SmolLM2 Claimについて、TB1 EXEC、MAD2認可・配分、EXEC登録・凍結、実推論・四Root、自然当選、Original、PANEL完全再実行、G14、Finalを実施。保存済み候補を再生成せず、4台へ明示的に再提出し、PALW実受賞ブロックの同一選択枝受理を確認した。後続30アンカーは不要だった。受賞後に同じ4 DBを再起動し状態復元も照合済み。

- 稼働時の実装commit: `c04e3fdc9b1c50ef9cde9e5dcc53f912e9b53e54`。ノードSHA-256: `ba7940ff7b7ce58b3641b09f3600d6eb4a7d18fe0076db649ef15d15795a910a`。後のHEAD `e871dd3ea` はテストのみの追加で、その後も未コミット差分あり。
- 新契約有効化DAA: 40。
- Claim: `b3993e6a4959ff7f147d871745bd51b840a4ddb3f9432d708f9adeafd78165669b1a7ba9e19ff641db6475f761fec5f51dbd18af6867d6872d23730af43ed8bc`
- Ticket: `50c545cba5deada7e72077af81e3e110d19257a3179bff7996cb5b964de9b069`
- Final DAA 1492、block `438292f03dbf979885778eacd9b90851cd5b432e8fd2ba1357afbb37543ffced5affda270f16ec2aaab06482954b9880a982546dfd8ae6e93c1b94d8e4cca65d`
- PALW award DAA 1494、block `63b3b3119af5d8f0631cb79afa929e13e57a72881b66497f59222e62fe980a19073ed9f371e2bd4fb55178e55a968d98060c54a3a723d20df5e8d7bf45a2127b`
- EXEC close、G14、Final marker、原資outpointは `PLANS.md` の「受賞参照の詳細」。Final記録から候補再提出初台受理まで約4時間50分（解析・ビルド・停止を含む）、DAA差2。
- `four-node-deferred-award.json`、`four-node-award-after-restart.json`、`four-node-award-atomic-rows.json`、`four-node-award-reservation-consumed.json`、`four-node-g14-anchor-transition.json` が実証跡。4台のreceipt、Ticket消費、再消費拒否、Miner・Panel lot拘束、coinbase拘束原資320084650080 sompi、予算消費を照合。予算行の前後差額を4台state proofで直接示したものではない点は `PLANS.md` 参照。
- 正常時Miner・Panel release sweepはFinal 1492＋3783＋1＝DAA 5276。DAA 1457619は署名済み最大責任期限で、通常の一律解除予定ではない。未決義務があれば元契約に従い延長される。実際の解除は行っていない。`four-node-liability-release-schedule.json`。
- 専用BASE sourceの例外はDevnet/private限定。公開共通経路と同一視しない。経済成熟後の支出、POSITION売買、事後Court終了は今回の完了条件外。`OP_FALSE` 拘束出力の成熟後の実支出経路は未実証であり、完成済みと断定しない。

## 残作業と現在の障害

元のGoalは採択済み仕様の通常合意経路実装と、**複数Claimの並行受付**も最低限の検証に含む。最初の受賞は成立したが、2件目の実Claimは未成立。共有Court予約の本格的な期限別割当とrestart/reorg/IBDでの一致は未完了。完了扱いにしない。

第2世代ROLE handoverは完了。PANEL・EXEC Ready各16件、共同Readyが選択枝に収録された。第2登録前の共通選択親はDAA 1820／blue 3641、block `47d8a5d0abee92be2f452b670c5f0e97c24e93afc651e1599e098821e69de04cd51c937bcc716f4c4bd32d53af5e87d3c21c082e60cc55e133372c99e2ab1eff`。`four-node-generation-2-*-ready.json`、`generation-2-joint-ready-included.json`。最後の選択状態は再起動後に改めて照合する。

第2登録は署名前の通常CLI事前検査で `winner service transient Mass exhausted` と拒否。署名済み元Claimは変更していない。1 slot transient 200460、2 slot 400920。Court基礎239999、TB1 partition 260000、将来EXEC release [1823,1828) の2 phaseだけで198924を予約し、現在の保守的実装の残余上限301075、少なくとも99845不足。`parallel-court-capacity-bound.json`。短縮geometry試行はdecoder／funded terms不一致で容量検査前に拒否。マーカー位相1の空きだけで全stageのMassを割り引いてはいけない。`future_mass_peak`、`remaining_winner_rates`、RFC-0014 §新規有償契約の期限別共有容量を比較する。

単位に注意: `stage_capacity::Resources` は `[compute, transient, verifier work, I/O bytes, transport bytes, retained bytes]`。新規実験部品の `Resources` は `[marker, bytes, compute, transient, storage, verification]`。verifier workとCourt verification、transportとbytes等を無根拠に同一視しない。DAAの増分を選択ブロック数に変換せず、選択blue scoreの飛びにも注意する。正当な反証の最遅搬送と既存責任を守る保証がなければ受付を緩めない。

## 未コミット差分の状態

- `consensus/core/src/palw_tb1/winner_capacity/deadline_calendar.rs`（新規）と `winner_capacity.rs` のmodule宣言: **未接続の実験部品**。選択ordinal、明示的DAA範囲、6軸checked減算、stockとstageの一括予約、複数slotの期限順・依存関係を表現。親固定、実際の位置の出現、進行上下限、TB1／既存Court予約の真正性は呼出側が保証する設計で、現状合意受付には接続されていない。小さな外部harnessで7件成功しただけで合意crate統合試験ではない。ハーネス `/private/tmp/misaka-court-calendar-harness.rs` も存在確認すること。
- `consensus/core/src/palw_tb1/stage_capacity.rs`: 直前に追加した `SelectedPositionBounds`、`range_upper_bound`、`selected_position_upper_bounds` は、TB1予約をblue／DAA範囲で保守的集計する**未接続・未コンパイル・未テストの途中差分**。保留caseの保持、範囲端点、各phase・軸、計算量、overflow、実行時のparent固定を特にレビューする。依存する新規calendarへの単位変換は未実装。
- `consensus/core/src/palw_winner_service_vector_fold_v1.rs`: 実測数字でTB1 headroomと2 slotを検査する未実行test。
- `consensus/core/src/palw_state_v2/tests/claim_court_admission_workspace_v2.rs`: 2 slotを合成Claimへ付替え、位相とdelta replay/revertを検査する未実行fixture。署名Originalや実Claimではない。
- 追加testのCargo実行はcrate全体のコンパイルが約28分続き中断、終了130。新規testはコンパイル・実行未確認。`git diff --check` は引き継ぎ作成時成功。
- `scripts/drills/tb1_common_recovery_request.py` と対応test、`docs/devnet/palw-award-anchor-liability-analysis.md`、`scripts/drills/paid_devnet_resume.py` は今回の並行Court変更前からあった未コミット・未追跡物。勝手に消したり上書きしない。
- 詳細な経過と既存回帰ログのパスは `PLANS.md` 末尾。`/private/tmp` のログは消えている可能性があるため確認する。

## 次の作業

1. 保存済み証跡、DB、journal、ノード・バイナリの有無を確認し、ユーザーの最新指示とGoalを再読。初回Claimの実推論・G14・Final・BASE source・受賞候補をやり直さない。
2. 途中差分をレビューし、期限別の保証可能な選択位置、依存関係、各resource単位、既存TB1と旧Court、stock、version別の署名・発効条件を定義。新規合意条件を既存署名済みClaimへ遡及適用しない。未接続の実験部品をそのまま完成実装と扱わない。
3. EXEC closeから予約、Originalへの原子的な付替え、解放、snapshot検査、undo/redo、restart/reorg/IBDへ接続。元契約の資料・反証・責任lotの期限を維持し、1 block 1 markerを保つ。過負荷は拒否する。
4. 関連修正をまとめ、実空き12 GiB以上・ビルド対象・commit・toolchain・profile・targetを確認して単一ビルド／対象回帰を行う。ユーザー指示・AGENTS.mdのその時点で適用されるビルド規則を守る。前回の全crate testバイナリ生成は長時間だったため同じキャッシュ・features・profileを意識し、不要な再ビルドを重ねない。
5. 旧契約を侵害せず実際の複数Claimを通常経路で並行受付できることを証明。最初の受賞証跡を保持し、テストfixtureだけで実Claimの受付と主張しない。結果、制約、commit、binary digestを `PLANS.md` へ記録する。
