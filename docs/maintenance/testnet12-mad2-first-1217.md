# Testnet12 初回委員登録の復旧判定

<a id="audit582"></a>
### 12月19日 08:16 JST　初回登録の継続照合

[RC3の公開4台](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-582.json)は選択DAA 32,237で一致。前回から12区間、元の親から累計232区間。本文236件と受理ID 295件に登録・同意の対象2取引との一致なし。初回委員未登録、採掘認可0/7、手数料入力2件とも未使用。未観測の枝と将来の合流は不明。[元の引き渡し記録と予約](#resume337)を保全し、再署名・収録先変更・再送なし。

<a id="audit576"></a>
### 12月19日 08:00 JST　元の収録先からの照合

[公開4台](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-576.json)がRC3の選択DAA 32,231で一致。前回から10区間、元の親から累計220区間、本文224件と受理ID 276件に登録・同意の2取引との一致なし。初回委員未登録、採掘認可0/7。手数料入力は2件とも未使用。未観測の枝と将来の合流は不明。[元の引き渡し記録と予約](#resume337)を保全し、再署名・収録先変更・再送なし。[登録確認時の照合処理](#roots574)の修正は今回の不在確認とは別。

<a id="roots574"></a>
### 12月19日 07:56 JST　初回登録の本文と受理結果の照合

**修正済み、公開登録での実証待ち。** 3b10f87983の[初回登録の検査](../../scripts/ops/testnet12_mad2_follow.py)は登録ブロックの全取引からIDと署名・Massを含むハッシュを再計算して本文のMerkle rootと照合する。さらに登録ブロックの受理rootと、次の選択ブロックで受理した全IDから次の受理rootを再計算する。合流時も2取引だけを取り出して計算しない。最初の子での両IDの受理、委員登録行、所有者4席の同意、手数料入力と原本の照合はそれぞれ維持する。[再生試験](../../scripts/ops/test_testnet12_mad2_receipt.py)とMAD2関連の回帰は460件成功。

[照合結果](../evidence/palw/testnet12-fence-30835-rc1/mad2-receipt-roots-574.json)。保存した3区間の6取引で本文と受理rootが一致し、入力変更13件を拒否。別途、選択DAA 32,229の公開4台で次の2区間を再取得。各ヘッダーの識別子も個別に再計算した。

| 区間 | 選択DAA | Blue | 直接親数 | 受理ID数 |
|---|---|---|---:|---:|
| 自然合流 | 32,074 → 32,075 | 130,889 → 130,891 | 3 | 1 |
| 初回登録を予定した親と先着した子 | 32,121 → 32,121 | 131,018 → 131,019 | 1 | 1 |

最初の取得は兄弟の片方が合流時の選択親だと仮定したため停止し、4台から実際の選択親を取得し直した。両区間とも受理はcoinbaseだけ。合流した別枝の追加取引を受理した場合は模擬試験のみ。この照合は公開登録の成功、料金の消費、再送の許可を示さない。[原本の保全](#resume337)を継続。

<a id="audit571"></a>
### 12月19日 07:48 JST　初回登録の追跡

[公開4台](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-571.json)は選択DAA 32,226で一致。前回から8区間を追加し、元の親32,121から累計210区間、本文214件、受理ID 266件。初回登録・同意に一致した取引は0件、委員未登録、採掘認可0/7。手数料入力2件は未使用。今後の合流を除外できないため、[署名済み原本と予約](#resume337)を維持し、再送・再署名・収録先変更は実施していない。

<a id="audit563"></a>
### 12月19日 07:37 JST　初回登録の受理履歴

[4台の照合](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-563.json)は選択DAA 32,222で一致。前回から6区間、元の収録先32,121から累計202区間、本文206件、受理ID 254件。元の登録・同意に一致した取引0件、委員未登録、採掘認可0/7。手数料入力2件は未使用。観測外の枝や将来の合流は未確定。[元の署名済みペアと手数料予約](#resume337)を維持。再送・再署名・収録先変更なし。

<a id="audit561"></a>
### 12月19日 07:29 JST　未収録の初回登録とモデル別の事前検査

[4台の照合](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-561.json)はRC3で選択DAA 32,219まで一致。前回から8区間、元の収録先32,121から累計196区間、本文200件、受理ID 246件。元の登録・同意に一致する取引0件、手数料入力2件は未使用。委員未登録、採掘認可0/7。未観測の枝と将来の合流は未確定。[署名済み原本](#resume337)と予約を維持し、送信・再署名・親の変更は行っていない。[7件の有償実行条件](testnet12-palw-sessions-1218.md#materials560)は別途32,217の親で復元。

<a id="audit553"></a>
### 12月19日 07:17 JST　初回登録と次回配備の前提

[公開4台の再照合](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-553.json)は1回目に1台の確認が完了せず、4台を再取得。選択DAA 32,215で一致。前回から6区間、元の収録先32,121から累計188区間、本文192件、受理ID 237件を照合。対象2件の一致なし、手数料入力2件は未使用。初回委員未登録、採掘認可0/7。未観測の枝や将来の合流は未確定。[元の引き渡し](#resume337)と予約を保存し、再署名・再送はしていない。登録の収録先と二重実行防止を次回ビルド前に確認する。

<a id="audit548"></a>
### 12月19日 07:09 JST　後続台帳での同意と引き渡し条件の切り分け

[公開4台の照合](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-548.json)は[前回](#audit539)から6区間進んで選択DAA 32,212で一致。元の親32,121から累計182区間、本文186件、受理ID 231件。元の登録・同意に一致した取引0件。手数料入力2件は未使用、委員未登録、採掘認可0/7。観測外の枝と将来の合流は不明。送信前の記録、子の記録とも未観測。[署名済みの元の引き渡し](#resume337)と手数料予約を保全し、親変更・再署名・再送を行っていない。

[後続台帳の検査結果](../evidence/palw/testnet12-fence-30835-rc1/mad2-later-terms-546.json)。07:04の選択DAA 32,210で4台から取得した台帳3世代と受理履歴を使用。判定を次のように分けた。

| 項目 | 結果 |
|---|---|
| 署名対象の役務条件 | 所有者4席の同意と手数料2件を検証。1席20,165,333,013 sompi、役務終端36,197未満、通常解放可能点36,261。役務終端、証拠期間、金額を変えた3例を拒否 |
| 隔離した台帳遷移 | 32,209で合成した状態点に限り、登録後の担保予約、再登録拒否、保存・復元・取消・再適用を確認。UTXOは32,210の観測であり、32,209の全UTXO、完全なブロック、収録・配信の検証には含めない |
| 元の引き渡し | [CLI](../../misaka/apps/cli/src/paid_submission/mad2_first_journal.rs#L131)と[ノード](../../kaspad/src/palw_heartbeat_miner/local_mad2.rs#L610)が収録先のブロックを固定。元の条件では現在の先端に収録できない。署名検証の成功、同一DAA、未使用入力、送信記録未観測のいずれも収録先を変更する許可にしない |

**再現方法**　cec6c750ffの[再現ツール](../../scripts/ops/testnet12_mad2_pair_replay.rs)に --check-later-terms、RC3設定、元の4台分の取得ディレクトリ、発行結果、後続取得ディレクトリを順に渡す。[後続検査](../../scripts/ops/testnet12_mad2_later_terms.rs)はdata.json、accepted.json、3世代各4台のcarriageを使用。07:00の確定済み先端を32,209・Blue 131,196に照合。同じDAAの131,197と区別する。

初版は子の本文がcoinbaseだけでも親から受理した役務準備申告を取り込む必要があり、実台帳の再現で不一致を検出した。親ごとの本文、受理IDと連鎖root、申告の署名を照合して修正。受理6取引中3件が役務準備申告。実際の2遷移がバイト単位で一致し、最初の申告を除くとroot不一致を再現。取得記録2点と各世代1台の改変計5例を拒否。[2モデルの試験](testnet12-palw-sessions-1218.md#rollout541)は追加前の出力とバイト一致。

**修正済み・公開運用未適用**　ac19f9ca73の[復旧検査](../../scripts/ops/testnet12_mad2_dispatch.py)と[モデル提案前検査](../../scripts/ops/testnet12_mad2_model_dispatch.py)。取引IDに含まれない署名部分が違い、発行側の記録同士または台帳照合結果と提出記録が同じ誤ったハッシュを示したときに検査を通る2例を隔離で再現。復旧記録を保存する前とモデル手数料を使う前に、管理側の原本から両IDと署名込みハッシュを再計算し、順序、手数料入力、親、委員マーカーを照合する。公開側で改変は観測していない。MAD2回帰457件成功。実際の保全原本をメモリ内で照合し、署名またはMassを変えてIDを保った4例を拒否。提出記録の生成、配布版の追加ビルド・配備なし。

<a id="audit539"></a>
### 12月19日 07:00 JST　RC3の4台と元の2取引

[06:42](#audit533)から[06:45の32,203](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-535.json)、[06:52の32,206](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-539.json)、[07:00の32,209](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-542.json)まで4台一致。元の親32,121から累計176区間、本文180件、受理ID 221件に元の2取引との一致なし。委員未登録、認可0/7。2入力は未使用。観測外の枝や将来の合流は不明。[元の署名と予約](#resume337)は保全し、親の変更、再署名、再送は行っていない。

06:52の初回は1台の読取未完了で結果を破棄。直前の確定点から再検査した。原因は未確定。d5dce758b4で[読取側](../../scripts/ops/testnet12_enrollment_reader.py)に失敗時の定型表示を追加。外部の文言をそのまま出力せず、未完了の結果は引き続き拒否。関連回帰29件成功。07:00は新しい表示処理を使って成功し、遠隔検査のハッシュと対象範囲は同一。

<a id="audit533"></a>
### 12月19日 06:42 JST　初回登録の照合

[前回](#audit526)から[06:31の選択DAA 32,198](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-529.json)を経て、[06:42の32,202](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-533.json)まで4台一致。いずれも最初の1台の読取未完了を受けて不完全な結果を破棄し、直前の確定済み検査から再確認。失敗原因は未確定。元の親から累計162区間、本文166件、受理ID 204件に元の2取引との一致なし。委員未登録、採掘認可0/7。手数料の入力2件は未使用であり、[元の引渡し条件](#resume337)を保持。親の変更、再署名、再送なし。観測外の枝や将来の合流は判定できない。

<a id="audit526"></a>
### 12月19日 06:24 JST　初回委員の再照合

[公開4台の差分検査](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-526.json)は[前回](#audit522)から7区間、本文9件を追加し、選択DAA 32,195で一致。累計149区間、本文153件、受理ID 186件、元の2取引との一致0。初回委員未登録、認可0/7。元の親32,121と現先端が異なる。手数料2入力の未使用を確認し、[元の署名と予約](#resume337)を維持。再署名・再送なし。[隔離試験の成功](testnet12-palw-sessions-1218.md#capital527)は公開認可に含めない。

<a id="audit522"></a>
### 12月19日 06:15 JST　合流したブロックの検査と初回委員の再照合

[06:12の差分検査](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-520.json)はDAA 32,191。0962b507d5の[読取検査](../../scripts/ops/testnet12_enrollment_audit.py)では、選択枝の各子の直接の親をBlue・Red一覧と照合する。受理IDに現れず、先端一覧にも残らない競合ブロックを一覧から落とすと検査が止まる。選択親の位置、重複、親から到達できない合流元、循環も検査。合意側の色判定を再計算するものではない。模擬の欠落と複数段の合流を含め56件成功。

初回は配布時の依存関係を固定した環境に旧検査が残っていたため実行前に拒否。配布時の運用コードを保ち、新しい検査だけを固定した別の読取環境で元の親32,121から再走査。[4台の結果](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-522.json)は選択DAA 32,192で一致。142区間、本文145件、受理ID 177件、元の2取引との一致0件。委員未登録、認可0/7。4所有者の同意原本と手数料2入力の未使用を確認。送信前記録・子の記録は未観測。以後の差分検査は同一検査範囲の新しい原本を使用する。

[旧引渡しの制約](#resume337)を再確認。CLIのhandoffは別の親を認めず、通常ノードも収録先の親が一致しない場合は処理しない。現先端を使った元の引渡しは成立しない。観測外の枝・将来の合流は未判定。署名、手数料予約1,211,324 sompi、DAA 36,197未満の原期限を保持。親の変更、再署名、再送なし。

<a id="audit516"></a>
### 12月19日 06:03 JST　初回委員の収録状況

[前回](#audit513)から6区間を延長。[公開4台](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-516.json)は選択DAA 32,188で一致。元の親32,121から134区間、本文137件、受理ID 169件で登録2取引との一致なし。送信前記録と子の記録は未観測。手数料2入力は未使用。観測外の枝や将来の合流は未判定。委員未登録、採掘認可0/7。元の親、署名、手数料予約、原期限36,197未満を維持し、再送なし。[別の2組の競合](testnet12-palw-sessions-1218.md#siblings515)を再送判断には使わない。

<a id="audit513"></a>
### 12月19日 05:56 JST　初回委員の収録追跡

[前回](#audit507)から10区間を延長。[4台の照合結果](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-513.json)は選択DAA 32,185まで一致。元の親32,121から128区間、本文131件、受理ID 163件で初回登録2取引との一致なし。初回委員未登録、採掘認可0/7。手数料2入力は未使用。IBMで送信前記録と子の記録は未観測。観測外の枝と将来の合流は未判定。元の親、署名、手数料予約と原期限を維持し、再配置や再送は行っていない。

<a id="audit507"></a>
### 12月19日 05:43 JST　初回登録と手数料入力

[前回](#audit505)から4区間を追加し、[公開4台の選択DAA 32,180](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-507.json)まで照合。元の親32,121から118区間、本文121件、受理ID 147件に元の2取引との一致なし。委員未登録、認可0/7。IBMの配置記録が一致し、送信前記録・子の記録は未観測。手数料入力2件は未使用。観測外の枝や将来の合流は未判定。[元の記録](#resume337)と原期限36,197未満、手数料予約を維持。親変更、公開署名、再送なし。

<a id="audit505"></a>
### 12月19日 05:35 JST　同じ運用版での登録追跡

[4台の読み取り](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-505.json)で選択DAA 32,178まで一致。元の32,121から計114区間、本文117件、受理ID 142件。元の2取引と一致したものは0件。委員未登録、採掘認可0/7。IBMで元の配置内容が一致し、送信前記録と子の記録は観測されず、両手数料入力は未使用。将来の合流や観測外の枝は未判定。親、署名、手数料予約と原期限を維持。公開署名・再配置・再送なし。

未配備のモデル提案用コードが稼働版の依存ハッシュと異なり、最初の準備を停止。次の試行では[直前の受領記録](#audit501)に対して古いファイルを指定してハッシュ不一致を検出。参照先を修正した後もIBMの応答不完全な試行は採用しなかった。全4台を再取得した成功分のみを記録。読取用にa63aedd2d9のPythonソースを作業用ディレクトリへ展開し、対象の運用依存を17451387c3、監査コードをe80a3c0aa8とそれぞれGitの内容で照合した。実際の監査アーカイブSHA256は直前と同一。

[登録後の提案検査](testnet12-palw-sessions-1218.md#opening504)は元の親だけで試したオフライン診断で、公開委員や新しい収録先の承認を意味しない。

<a id="audit501"></a>
### 12月19日 05:25 JST　初回登録の追跡

[RC3の4台](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-501.json)で選択DAA 32,174まで一致。[前回](#audit499)から6区間を追加。元の親32,121から計106区間、本文109件、受理ID 134件を照合。元の2取引の一致0、委員未登録、認可0/7。IBMで送信前記録と子の記録は観測されず、両入力は未使用。未観測の枝や将来の合流は未判定。元の署名済みペア、手数料予約1,211,324 sompiとDAA 36,197未満の期限を維持。再署名、再配置、再送、親の変更は行っていない。

[登録後の提案・投票](testnet12-palw-sessions-1218.md#model503)で費用署名前と送信依頼前の検査を追加。初回登録の引き渡し条件に変更なし。

<a id="audit499"></a>
### 12月19日 05:17 JST　初回委員の追跡

[公開4台の記録](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-499.json)。最初の照合はseat7が不完全のため採用せず、[前回](#pair495)と同じ記録を起点に全4台を再取得した。選択DAA 32,171まで10区間進み、元の32,121から累計100区間、本文103件、受理ID 126件。対象の署名済み登録・同意は一致0、委員未登録、採掘認可0/7。両手数料入力は未使用、IBMの送信前記録は観測されず。公開側はRC3のまま。元の親、署名済みペア、手数料予約、DAA 36,197未満の原期限を維持。先着後の引き渡し条件は未決で、再署名・再送・別の親への変更なし。

[旧BASE監査の担当照合](testnet12-palw-sessions-1218.md#roles498)は別に管理する。旧契約上の監査をBFT採択票や初回委員の同意に算入しない。

<a id="pair495"></a>
## 12月19日 05:08 JST　初回登録と旧市場の移行

**公開網**　[05:04の読み取り](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-496.json)でRC3の4台は選択DAA 32,166で一致。初回委員未登録、採掘認可0/7。[前回](#audit492)から12区間を延長し、元の32,121から計90区間、本文93件、受理ID 111件に元の2取引の一致なし。両手数料入力は未使用。先着で親が変わったため、元の親に固定された登録・同意の取引は保全。再署名・再送・親の変更なし。初回登録期限はDAA 36,197未満。観測外の枝や将来の合流は未判定。

**オフライン検査**　[再現用コード](../../scripts/ops/testnet12_mad2_pair_replay.rs) a9239a08f8、[集計](../evidence/palw/testnet12-fence-30835-rc1/mad2-pair-replay-495.json)。RC3設定、保全した取得記録、元の発行結果、後続の取得記録を順に渡す。各記録のハッシュを固定し、公開4台で元の親と直後の状態をバイト照合。通常のHeartbeatの結果を再現してから、同じ親上で登録の台帳更新だけを試した。初版で漏れていたDAA 18,400以降のG14設定を[ノード](../../consensus/src/pipeline/virtual_processor/processor/palw.rs)に合わせた。合意処理は変更していない。

- 所有者4席、手数料署名2件、担保の追加予約、再登録拒否、保存復元、差分の取消・再適用を確認。不足担保、同意欠落、署名破損、期限外を拒否。別設定と4台中1台の保存内容不一致も拒否。UTXOは後の仮想DAA 32,164の観測値を使用。当時のUTXO全体、完全なブロック検証、配信や収録は対象外。
- 登録直後は3市場が移行待ちで認可0件。空の後続状態を64回試し、4回目に1件、5回目に2件、64回目にも2件。対象はQwen2.5-1.5B A16 2Mと8K。各回で復元・取消・再適用を照合。試算ではDAAとBlueを各1増やし、時刻・難易度・補助金は固定。公開のブロック数や所要時間は予測しない。追加4モデルはそれぞれ正規の採択と発効が必要。
- 05:06にDAA 32,166のヘッダーが確定した親32,165の状態を別に4台で取得。元の親32,121および試算後と同じPALW-BASE-0の15件がReceiptLicensedで残り、[旧市場の準備金を変更し得る](../../consensus/core/src/palw_state_v2/moe3_migration.rs)。各件の監査受領は必要2件中1件、開廷0、期限なし。[監査候補の選択](../../consensus/core/src/palw_audit_door_v1.rs)で各件とも未提出かつ担当順の候補は5席、準備した4担保との共通部分は1席。稼働・資料・署名権限・再現結果は未確認。監査待ちのまま移行を強制しない。

[更新計画](testnet12-palw-sessions-1218.md#plan497)で初回登録の収録と旧Claim監査を並行して扱う。

**12月19日 04:54 JST**　[04:48の公開4台](#audit492)は選択DAA 32,160で一致。初回委員未登録、採掘認可0/7。[TB1の後継側による世代開始と署名再開](testnet12-palw-sessions-1218.md#incoming494)を第2回の候補に追加。Macの対象14件合格。Linux未ビルド・未配備。

<a id="audit492"></a>
### 04:48 JSTの4台照合

[直前の記録](#audit490)のハッシュを固定して[選択DAA 32,160](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-492.json)まで6区間延長。元の32,121から78区間、本文81件、受理ID 99件中、登録・同意の一致は0件。IBMの送信前記録と子の記録は観測されず、両手数料入力は未使用。原本・予約・期限を維持し、再署名・再送なし。未観測のピアと将来の合流は未判定。

**12月19日 04:40 JST**　[公開4台](#audit490)は選択DAA 32,157で一致。初回委員未登録、採掘認可0/7。RC3発効済み。[残りの更新計画とTB1後継鍵の検査](testnet12-palw-sessions-1218.md#ordinary489)を更新。次のLinux配布版は未ビルド。

<a id="audit490"></a>
### 04:40 JSTの初回登録の追跡

[前回](#audit486)の照合記録を固定し、[4台の読取結果](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-490.json)を32,153から32,157まで延長。元の親32,121から累計72区間、本文75件、受理ID 89件で対象取引の一致0件。所有者4件を照合。手数料入力2件は未使用で合計1,211,324 sompiの予約を維持。観測外のピアや将来の合流までは判定できない。[元の登録記録](#resume337)を維持し、親の変更・再署名・再送は実施していない。原期限はDAA 36,197未満。

**12月19日 04:28 JST**　[初回登録の差分・全件照合](#audit486)は公開4台で選択DAA 32,153まで一致。委員未登録、認可0/7。 [TB1の未署名検査](testnet12-palw-sessions-1218.md#window485)は4台で成立。後継の時刻条件は未解決。既存RC3で観測し、配備・発効・署名・再送なし。

<a id="audit486"></a>
### 元の登録先から長い履歴を照合する場合

[4台での比較記録](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-486.json)。初回の選択親32,121から32,152までの62区間、本文65件、受理ID 76件を照合した原本を固定。04:27:33に前回の終点を再検査して2区間延長した。04:27:56に原点から全件再読し、同じ32,153で64区間、本文67件、受理ID 78件、履歴の累積ハッシュ、担保所有者4件、両手数料入力、委員・7モデルの状態が一致。端点を含む差分3件と全件67件に、発行前から各機に残る旧枝先端の確認は別途伴う。元の2取引の一致0件。手数料予約1,211,324 sompiと原本を維持。今回の4台が知らない枝、将来の合流は未判定。

- [読取専用の収集処理](../../scripts/ops/testnet12_enrollment_reader.py) 9a5a85c9df の collect は既定で元の親から全件照合する。延長時のみ、事前に照合した4台分の非公開の返却記録のバイト列を prior_receipt、前回照合時に別に固定したSHA256を trusted_sha256 に渡す。今回読み込んだファイルから期待値を作らない。公開用の要約や以前の形式は使えない。運用版、検査用アーカイブ、案件、稼働世代、手数料、起動時点の旧枝情報、委員・入力・送信状況の条件が変われば継続しない。
- [履歴照合処理](../../scripts/ops/testnet12_enrollment_audit.py)は前回の選択終点の本文・受理根・親を再照合し、元の登録先も選択枝上にあることを確認。前回の終点を二重計上しない。現在の未合流枝と送信前後の記録は毎回調べる。未解決の枝を含む結果は次の起点にしない。各回の上限512件を維持し、上限を超える前に照合済みの記録を保全する。再編で起点が外れたら、共通する検査済みの古い起点か元の親から再照合する。照合不能なら未解決のまま保全する。
- 対象回帰27件合格。模擬525件で一括照合は上限で拒否し、区切り2通りの累積結果は一致。未収録の結果は別の親への変更・再署名・再送の許可にならない。元の引き渡し条件では現在の先端への復旧は未成立。

**12月19日 04:08 JST**　[初回登録と先着ブロックの記録](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-474.json)。公開4台で選択DAA 32,146が一致。本文53件と受理ID 64件に元の取引はなく、委員未登録、採掘認可0/7。

<a id="late475"></a>
### 採掘開始後に届く取引と初回登録の競合

- 発効境界32,101に変更なし。元の親d8b43a47と競合した子50c594eeはともにDAA 32,121、Blueは131,018と131,019。4台で同一の親子を確認。署名済み原本と一致するIBMの読込ファイルの状態変更は02:58:19.917、設置応答ファイルの更新は02:58:20.082。seat7の生成ログは03:00:22.979、IBMの子の参照ログは03:00:24.120。両ログは当該子の短縮ハッシュで抽出。収集時に両機の時刻同期を確認。過去の時計の誤差、通信時間、IBMの探索中のテンプレート、当時の収録可否は特定できない。
- 旧版は取引プールの変化を監視していたが、ローカルファイル設置だけでは空のHeartbeatの探索を更新しなかった。[修正54d740dcd9](../../kaspad/src/palw_heartbeat_miner.rs#L912)はTestnet12の通常の空テンプレートで指定先がある場合、初回読込前に[ファイル情報](../../kaspad/src/palw_heartbeat_miner/template_refresh.rs#L106)を記録し、探索中100 msごとに変化を確認する。新着時はプールからテンプレートを取得し直し、元の親、取引、期限、予約記録、発行可能時刻、状態root、ファイル内容、取込世代、仮想親を通常処理で検査する。変更があっても検査不合格、削除、リンク、予約保護だけの代替テンプレートでは中断しない。
- [試験92a155b8c1](../../kaspad/src/palw_heartbeat_miner/local_mad2/first_submission.rs#L159)で、新着時に探索区間内で解が得られた場合はその解を維持し、解がなければ区間の境で再構築に戻ることを確認。新着検出での送信・予約はゼロ。別の親や二重の予約を拒否。Macの対象17件に合格。ファイル監視、探索ループ、記録は実装を使用し、候補の適格性と解の有無は模擬した。別の隔離時計付き監視試験6件と重複するため合算しない。kaspad_libは隔離用の依存キャッシュで通常・隔離設定とも型検査成功、各24警告。第2回のLinux実機では親移動・空テンプレート探索中の実際の新着・署名検証・専用取引との競合・再起動を検査する。
- 署名済みペアの設置後、既に元の親を過ぎている。現行の引き渡し条件では現在の先端に収録できず、監視の更新や再起動でも解消しない。元の手数料入力2件と1,211,324 sompiの予約を保全。再配置・再署名・親の変更・再送は行っていない。初回登録の復旧条件は引き続き未決。

**12月19日 03:50 JST**　[RC3の4台・7モデル照合](../evidence/palw/testnet12-fence-30835-rc1/mad2-models-470.json)。選択DAA 32,140で初回委員未登録、採掘認可0/7。 初回登録の期間内。元の親に固定した取引と手数料予約は維持し、再配置・再送なし。

**12月19日 03:46 JST**　[初回登録の4台照合と送信記録の検査](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-468.json)。選択DAA 32,139、委員未登録、認可0/7。本文38件・受理ID 43件で元の登録・同意取引の一致0件。手数料入力2件を確認。送信直前の再検査 a7371258e9 は未配備。

### 送信記録を保存する前後の検査

- [Heartbeatの送信処理](../../kaspad/src/palw_heartbeat_miner.rs)において、初回以外のモデル提案、投票、決定、有償搬送でも、子の記録を書いた後に同じ承認ファイル・取込世代・選択親・仮想親・稼働中の合意インスタンスを再照合する。[子の記録](../../kaspad/src/palw_heartbeat_miner/submitted_child.rs)の親と子が変わった場合、消えた場合、読取エラーも送信しない。ローカル送信の排他を使う通常Heartbeatでも、直前の処理中に合意インスタンスが交代していれば中止する。最終検査から送信までの競合可能性は残る。
- 以上は送信前に検出できる変更を扱う。別ノードの先着後の収録方法、元の親、原期限、署名、取引、予約を変更していない。未収録を理由に再送しない。4台で元の送信先から36区間を確認、手数料合計1,211,324 sompiの予約を維持。
- Macで初回登録記録と子記録の試験11件合格。送信部を抽出した通常・隔離時計の型検査、およびkaspad_lib全体の通常・隔離設定の型検査が完了。通常用の古い依存関係を単独では復元できず、ライブラリ全体は両方ともc8f0f051d2の隔離設定用依存キャッシュで確認（各24警告）。Linux統合版の型検査・リンク・実行、停止復旧・拒否後の台帳照合は第2回で行う。


**12月19日 03:19 JST**　[4台の初回登録・分岐・手数料照合](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-448.json)。RC3の選択DAA 32,129、委員未登録、認可0/7。

### 署名後の読取検査と先着した別ノードの確認

- 12月18日16:21の1.7B紐付け時に保存した4台の履歴一覧を SHA256 で固定。[読取処理](../../scripts/ops/testnet12_enrollment_reader.py)の collect に元の台帳・発効契約・サービス・起動設定・モデルID・署名時の観測点・発行原本・認証済み接続先・過去の一覧・配備時の運用版と検査版を渡す。台帳のロック下で、署名済み取引、紐付け・登録・同意の予約と当初の原本を照会前後に照合する。IBMの読込ファイルはバイト単位で比較する。
- [枝の検査](../../scripts/ops/testnet12_enrollment_audit.py)は各台の仮想親と本文のある全先端から辿る。未合流の枝は選択枝との接点、検証済みの枝、または署名前の一覧に一致するブロックに至るまで調べる。古い先端は本文を検算し、ハッシュ、選択親、DAA、Blue、取引数が当時と一致した場合のみ、それ以前を再走査しない。DAAの大小だけで除外しない。旧先端を照合せず辿った際、seat5で512件の上限に達し検査を中断。保存済みの一覧を使う検査では上限を維持した。
- 03:15と03:19に旧先端はIBM・seat7・Host95各5件、seat5は6件。新たな未合流の枝は観測せず。03:19時点では元の収録先から16区間、本文17件、受理ID 18件を4台で照合。該当取引、手数料入力の競合、送信前の記録、子の記録は未検出。観測外のノードと将来の合流は未判定。再送の許可を出さない。
- 現行の起動世代のログでHeartbeatはIBM 23件、seat7 32件。登録ファイルはIBMだけに設定。seat5・Host95はこの生成役を起動していない。IBMに形式エラー・延期の記録なし。IBMが候補を作った証拠はない。
- 次の統合候補に[初回送信の記録保護](../../kaspad/src/palw_heartbeat_miner/local_mad2/first_submission.rs) 113a65b504 を含める。異なる親の子、途中ファイル、リンクが残る場合は中止。送信前の記録を同期する間に他の記録が現れても上書きしない。Macで対象モジュール8件成功。Linux本体と通常経路での統合検査・配備は未実施。親固定、署名、期限、合意処理に変更なし。

**12月19日 03:07 JST**　[4台の初回登録照合](../evidence/palw/testnet12-fence-30835-rc1/mad2-dispatch-438.json)。RC3、選択DAA 32,124で委員未登録、採掘認可0/7。担保所有者4件の同意を確認。登録・同意取引をIBMに一度配置した後、別ノードが先に子を生成。両入力は未使用。再署名・再配置・再送なし。

### 署名・配置済みの初回登録が先端から遅れた場合

現在はこの状態。以下の署名前の手順を再実行しない。32,101の発効境界の親、32,121で固定した収録先、実際の先端を区別する。[CLIの引き渡し記録](../../misaka/apps/cli/src/paid_submission/mad2_first_journal.rs)と[ノードの収録条件](../../kaspad/src/palw_heartbeat_miner/local_mad2.rs)が元の親に固定されている。[通信断時の規則](#resume337)を継続する。

1. 発行記録、所有者の同意、手数料予約、配置記録、起動世代を保全。元の2取引のID・署名込みハッシュを別途再計算し、IBMの署名原本と照合する。送信前の記録や子の記録があれば未送信扱いにしない。
2. 認証済み4台の既存の運用版と[専用の読取検査](../../scripts/ops/testnet12_enrollment_audit.py)を個別に固定する。各台の check_peer に当初の設定、依頼、署名込みハッシュ、起動世代、検証済みの設定と7モデルを渡す。reconcile で4台の先端、選択枝の受理ID、合流を含む本文、役務担保、入力2件とIBMの原本を照合。先端交代、記録不一致、検査範囲超過、受理の可能性がある場合は未解決とする。未合流の枝に存在しないことまでは判定しない。
3. IBMの review-mad2-enrollment で元の同意取引を含めて現在の委員と市場の適格性を読取確認。03:07:58の照会は4台照合と同一DAAの別ブロック。収録・受理・再送許可には含めない。手数料489,762＋721,562 sompiは予約を維持。
4. 第2回の候補前に、元の引き渡し条件を満たす復旧が成立するか判定する。元の親の付替え、署名のやり直し、手数料の再予約、境界や期限の変更は禁止。送信前後の停止、他ノードの先着、別枝からの合流、再編、再起動、重複依頼を隔離試験で確認する。解決しない場合は登録を保留し、後続の実証見通しを再評価する。

### 12月19日 02:46 JST　初回登録前の専用取引の競合

選択・仮想DAA 32,117で4台の先端が2回一致した後、入力照会が `fees` で停止。IBMで同じDAAの候補を個別に検査し、[専用取引との競合](../../scripts/ops/testnet12_mad2_room.py)を確認した。この試行では所有者の署名依頼・発行依頼・予約・送信はなかった。32,114の拒否原因は特定できていない。

- 新規の試行前に、元の依頼・署名・予約・送信がないことを確認する。既に依頼があれば[復旧手順](#resume337)へ進む。
- IBMの確認済みRPCで [sample](../../scripts/ops/testnet12_enrollment_room.py) を呼ぶ。`occupied` は他の専用取引の収録を待つ。`moved` は観測を破棄する。二重支払い、Mass超過、本文不一致、未同期等のエラーでは処理を中止する。候補の取引は変更しない。
- `start_preflight` の場合だけ通常の4台検査を開始する。実行中も元の登録手順で選択枝、候補、担保、手数料と同意を照合する。事前の空きは収録を保証しない。Macで[対象検査](../../scripts/ops/test_testnet12_enrollment_room.py)、候補、入力、受け渡し、監視、再照合の66件が成功。

**12月19日 02:19 JST**　[初回委員と参加設定の署名前検査](../evidence/palw/testnet12-fence-30835-rc1/preflight-425.json)。RC3稼働4台で保管先と委員を照合。IBM・seat5・seat7はDAA 32,106の同じ担保記録で16公開鍵を照合、IBMで残る手数料入力と候補の29照会を再検査。別途3台の担保審査結果が一致。既存のbindingは再送せず、署名・登録・投票は未実施。Linux隔離起動で配布候補の設定IDと日程を確認。新設定は未配布。4台の照合後に生成する参加用ファイルと検査したバイト列を照合する。

[再起動後の読取](../../scripts/ops/testnet12_mad2_restart_reader.py)の接続を5b7b54afd5で修正しMacで関連82件成功。切替記録に対応する元の運用コミットを保持し、connect_issuer の戻り値 stage, observe, issuer を同一コンテキストで使う。初回は submission と model_change を省略し、enroll に inputs_channel=issuer を渡す。直接RPCと操作用接続は別に確立する。送信後は原本の submission を渡して新規接続し、同じ observe() で4台の受理を確認する。モデル提案・投票ではさらに model_change=(db, "proposal") または (db, "vote") を指定し、model_peer(issuer, rpc) を使用する。登録前の接続への送信記録の後付け、別案件への流用は禁止。

**12月19日 02:05 JST**　[第1回配備の照合記録](../evidence/palw/testnet12-fence-30835-rc1/cutover-420.json)。選択DAA 32,100で4台を停止。旧版で保存DBを隔離起動しチェックポイント一致を確認。MAD2境界32,101のRC3（d5390e9316）を4台に配備、起動済み。Host95は履歴再構築中（242秒で877/18,803件）。4台の発効一致・委員登録・モデル認可・有償Claimは未確認。再起動や旧版復帰は行わず、再構築後に4台の同一選択枝と境界の子を確認してから登録判定へ進む。

[12月18日 20:37 JST　起動検査の短縮](testnet12-palw-sessions-1218.md#native348)　[初回設定](#native347)の通常版スクリプトの再構成は接続時に行う。入力や実行中のプロセスが変わった場合は結果を破棄する。実4台の検査は未了。

[12月18日　初回設定のVPS検査](testnet12-palw-sessions-1218.md#native347)　各機で既設の公開名簿と起動引数を検査する。

<a id="award368"></a>
## 即時受賞と旧監査の確認

[次のCLI](../../misaka/apps/cli/src/paid_registration/award_clock.rs)で通常v4の見積が成立した場合は courtBucketAtParent.immediateAwardClock を読む。halted が真なら現時点の親で即時受賞の時計が停止中。currentHold が空でも将来の成立は未確定。実際の受賞では元契約、Final基準、親・候補の時計、裁定、資金と決済を再確認する。現行Linux候補d5390e9316に表示の追加は含まれない。

[旧BASEの調査](testnet12-palw-sessions-1218.md#award368)の再現では、同じ親の3台または4台の状態を使う。公開署名や支出を伴わない読取検査。headers は各台の元ブロックハッシュからRPCヘッダーへの対応表を並べたJSON配列。lifecycle と details は各台の cp と views の配列で、前者は元の親に固定し、後者は後の時点で元契約だけを照合する。services は4台の稼働状況、公開bond、鍵・手数料・設定ファイル各引数の有無を記録し、秘密情報を含めない。

```sh
"$audit" --legacy-headers "$headers" "$profile" "$capture/native.json" "$capture"/car*.bin > "$result"
python3 -B scripts/ops/testnet12_legacy_clock.py "$result" "$lifecycle" "$services" "$details"
```

[元ヘッダーと役務の検査](../../scripts/ops/testnet12_legacy_clock.rs)は選択枝の親状態から通常の監査対象と順番を計算する。[実測照合](../../scripts/ops/testnet12_legacy_clock.py)では監査済み・待機・期限切れを区別する。追加候補について保管主体、役務の独立性、手数料、元モデルの利用可能性を確認し、[通常worker](../../kaspad/src/palw_audit_duty.rs)で入力・出力の再実行に成功した場合のみ受領対象とする。追加の容量監査受領だけでは旧認証の成功を保証しない。

<a id="income367"></a>
## 登録者の出金保留の再検査

[12月18日の旧Panel予約](testnet12-palw-sessions-1218.md#income367)の再現専用。親ヘッダー、直後の子、親状態の情報を native.json、同じ親状態の各台の応答を car*.bin として同じ保存先に揃える。各台で同じ親の報酬・担保RPCと、無効Claimの当初契約の照会結果を保全する。別時点の契約照会では不変項目だけを照合する。

```sh
python3 -B scripts/ops/testnet12_income_window_checks.py "$audit" "$profile" "$capture" "$readers" "$detail"
```

[監査用実行ファイル](../../scripts/ops/testnet12_income_window.rs)と通常版profile、保存先、全台分の報酬・担保応答JSON、契約照会JSONの順で渡す。[照合処理](../../scripts/ops/testnet12_income_window.py)は受取担保、元Claim、役務、金額、保持期限と再利用下限を照合する。[改変検査](../../scripts/ops/testnet12_income_window_checks.py)を含む。再開後に状態が変わった場合は当時の判定を流用せず、対象の成熟・支払・予約解放を実際の選択枝で追跡する。

<a id="owner366"></a>
### 初回配賦の受理後に登録者とモデルの状態を確かめる

1. [決定確認](../../scripts/ops/testnet12_mad2_decision.py)と[初回配賦の原本照合](testnet12-palw-sessions-1218.md#receipt333)を行う。受理を確認したら [assignment_follow.collect](../../scripts/ops/testnet12_mad2_assignment_follow.py) に同じ args、4台の peers、observe と inspect_producer=True を渡す。選択枝、原本、残高、取込世代と各サービスを再照合し、state.producer の一致を確認する。不一致時に送信をやり直さない。
2. [登録者の照会](../../scripts/ops/testnet12_mad2_producer.py)は producerDaa でのノードの判定を producerHold に保存する。room.mode が bootstrap なら初期配賦、rollPending なら次の選択枝で再取得、funded なら報酬とブロック枠を別々に確認する。oneLeadBlockFits はモデル別の1ブロック分の目安で、受理・役務・採掘の確認には使わない。bondWindow.remaining は各上限から使用額を引いた値。実際の同時予約には追加の制約がある。releaseUnknown の場合は支払と解除の履歴を追跡する。
3. [通常版の観測](testnet12-palw-sessions-1218.md#owner366)は未認可の時点。実運転ではTB1、モデル資材、原契約、役務、署名と費用、通常workerを確認し、Job・Claimの実受理を別途記録する。

<a id="room364"></a>
### 署名前と受け渡し前にHeartbeat候補を確認する

1. [初回登録](../../scripts/ops/testnet12_mad2_dispatch.py)と[提案・投票](../../scripts/ops/testnet12_mad2_model_dispatch.py)では、IBMの実親、時計、候補本文、通常取引の順序、手数料入力を再確認する。[検査処理](../../scripts/ops/testnet12_mad2_room.py)は、署名前には固定見積、署名後の受け渡し前には実際の取引を加算する。通常取引は除去しない。登録直前のVPS要約は別接続でも照合する。
2. 既存の特殊取引、入力の重複、処理枠の超過、同意・投票中の候補変更では進めない。すでに署名や送信の記録があれば保存し、[原本と受渡状況](#resolve359)と[選択履歴](#receipts357)を照合する。同じ内容が候補にある場合も自動で再送しない。[通常版の予行](testnet12-palw-sessions-1218.md#room364)だけでは発効時の収録を保証できない。

<a id="channels360"></a>
### 登録済み委員による提案・投票の接続手順

1. [初回登録の4台照合](#receipts357)後、[初回提案の条件](#terms358)を確認する。[model_dispatch.first_terms](../../scripts/ops/testnet12_mad2_model_dispatch.py)で取得した proposalId と deadlineExclusive、登録ブロックから、stage="proposal"、registration、proposalId、deadline を指定する。投票は提案と開示の受理後に新しい接続で行う。stage="vote"、registration、anchor、commitment、generation、deadline、yes、slots を指定する。slots は承認対象の異なる3席を昇順にした配列。担保所有者の所在と委員の席を区別する。
2. 同版の[once_fleet.connect](../../scripts/ops/testnet12_mad2_once_fleet.py)に model として上の指定を渡す。先端を固定する前に[各VPSの一度限りの接続](../../scripts/ops/testnet12_mad2_once.py)を準備する。提案はIBMの手数料と受け渡し用、投票はこれに3席の投票用を加える。接続準備では署名しない。受け渡しまで同じ先端と支払依頼を保持する。
3. [recheck.connect](../../scripts/ops/testnet12_mad2_recheck.py) は registered=True、model_points=recheck.model_points(db, operation) で開く。operation は proposal または vote。model_peer(channels[IBM], direct_rpc) を advance の rpc に渡し、同じ channels を使用する running.collect の結果を observe で返す。invoke は準備した接続の attempt.invoke とする。投票では4台の検査用 peers と同じ賛否・対象席を明示する。手数料依頼にはこの3席から戻った票をそのまま使い、通常の署名検査を通す。
4. [IBMの索引照合](../../scripts/ops/testnet12_mad2_recheck_worker.py)は照合済み先端ごとに2回まで。手数料確認のたびに読み直し、[別経路の仮想UTXO等](../../scripts/ops/testnet12_mad2_index.py)と突き合わせる。通常版の診断は既存の紐付けによる変更出力だけに限る。先端変更・応答不明時は[保存済みの原本を照合](#resolve359)し、同じ接続で再試行しない。

<a id="resolve359"></a>
### モデルの受け渡し後に応答が途絶えた場合

1. [提案・投票の受け渡し](../../scripts/ops/testnet12_mad2_model_dispatch.py)の後に応答がなければ、元の台帳と送信時に確認したIBMのサービス情報を保全する。controllerとIBMに同版の[照合処理](../../scripts/ops/testnet12_mad2_model_receipt.py)を使い、inspect_dispatch(db, stage, expected, invoke=transport.invoke) を実行する。stage は proposal または vote。[接続処理](../../scripts/ops/testnet12_mad2_transport.py)はIBM専用の model-receipt を使う。サービス変更、原本の欠落、部分書込み、読み取り中の変化は未解決として扱い、署名、親の変更、再送を行わない。
2. inboxInstalled は手元の予約、初回登録、前段階、取引IDと署名を含む取引ハッシュ、現在の入力が対応したことを示す。recordedChild が空なら前段階の記録が残っている。値があれば元の親に対する子の候補として調べる。[Heartbeat](../../kaspad/src/palw_heartbeat_miner.rs)はブロック送信前に子を記録するため、どちらも送信の成否を確定できない。
3. [4台の選択履歴と原本](#receipts357)を別途照合する。提案・開示が受理されてから正規の席で投票する。投票後は[決定の検査](../../scripts/ops/testnet12_mad2_decision.py)を行い、実効認可までを確認する。

<a id="terms358"></a>
### 初回提案のID・期限と手数料の原本

1. [4台で実収録を照合](#receipts357)し、初回の登録済み委員が現在も有効であることを確かめる。最初のSmolLM2-1.7B提案では [model_dispatch.advance](../../scripts/ops/testnet12_mad2_model_dispatch.py) に stage="proposal" と proposal_terms=FIRST_PROPOSAL を明示する。7件のうち対象のモデル状態とIBMの直接照会が一致し、停止・認可・過去の提案・係争中の開示がないことを確認する。提案処理では投票しない。
2. 運用上の選択として、[初回委員の任期](../rfc/0007-bft-model-admission.md)の排他的終端（発効DAA＋4,096）を最初の投票期限に使う。証拠期限はそこから64 DAA後。委員・登録ブロック・境界・モデル・登録資料・世代・期限を含む固定の入力から提案IDを計算する。先端移動でIDや期限を変えない。別途確定済みの案件がある場合はその原本の指定を保つ。[合意実装](../../consensus/core/src/palw_state_v2/common_admission.rs)による重複・世代・期限の検査を維持する。
3. 手数料の支払元は提案が既存のbindingの変更出力、開示が初回登録の変更出力、投票が提案の変更出力。各手数料の上限は順に263,950、250,000、531,837 sompi。[手数料台帳](../../scripts/ops/smol_fee_budget.py)をロックし、各出力の履歴・金額・未使用・担保拘束・支払先を確認する。台帳に隣接する .first-model-proposal.payment.json と .first-model-vote.payment.json を費用の署名依頼前にそれぞれ保全する。
4. [支払応答の復旧](../../scripts/ops/testnet12_mad2_model_fees.py)は controller と IBM の両方を 675a4e8512 以降の同版に揃える。既存の依頼があれば recoverOnly で完成済みの原本だけを読む。原本なし、部分記録、依頼の変更、未解決の送信がある場合は保全して照合する。別の親への付け替え・再署名・再送をしない。

<a id="receipts357"></a>
### 委員登録の確認後にモデル提案・投票の照合を繰り返す

1. [初回登録](#once355)の送信後は元の送信記録を復元し、直接照会で4台の登録を確認する。登録前の接続を閉じ、同じ運用コミットと4台のピア、設定識別子、stage、全7モデルを使い [recheck.connect](../../scripts/ops/testnet12_mad2_recheck.py) を registered=True で新しく開く。使う場面は初回登録後の[モデル操作](#transport342)。
2. [running.collect](../../scripts/ops/testnet12_mad2_running.py) にこの4接続、元の submission と preconnected=True を渡し、実機の稼働確認も毎回行う。[各台で再取得した応答](../../scripts/ops/testnet12_mad2_receipt_reads.py)のうち直前の照会と同一のものは、RPC名、引数、応答全体のSHA256に対応する前回分を手元で復元する。再利用は同じホストの同一接続内に限る。[初回の収録・受理と登録履歴](../../scripts/ops/testnet12_mad2_follow.py)、[所有者署名と担保拘束](../../scripts/ops/testnet12_mad2_consent.py)、手数料入力の消費、各モデルの状態を手元で毎回再検査する。
3. 先端移動、応答不一致、容量超過、通信途絶があればその試行は中止し、接続を閉じる。署名や支出の有無は元の記録で確認する。照会結果だけでは再送しない。

<a id="inputs356"></a>
### 署名依頼前の手数料とブロック候補

[4台照合](#recheck353)の接続を維持し、[初回登録](../../scripts/ops/testnet12_mad2_enroll.py)の inputs_channel には同じ [recheck.connect](../../scripts/ops/testnet12_mad2_recheck.py) が返したIBMの接続を渡す。peer は従来の直接照会用IBM RPCを使う。接続を[10件の操作](#once355)と共用しない。

[読取処理](../../scripts/ops/testnet12_mad2_recheck_worker.py)は直前の確認済みブロックで1回だけ inputs に応答する。[手数料の検査](../../scripts/ops/testnet12_mad2_fee_probe.py)は使用済みの登録用出力、残る2件の金額・成熟・仮想UTXO・未決済取引・担保とロックを確認する。照会順と引数を含めて手元で再検査し、[候補の照合](../../scripts/ops/testnet12_mad2_inputs.py)後に別の直接接続でピア・親集合・先端・時計・取込世代を再確認する。担保所有者の直接照会は維持する。照会不成立時は同意依頼前に中断する。古い応答の再利用や同じ試行内での別経路への切替は行わない。

<a id="once355"></a>
### 初回登録1回分の事前接続

1. 統合版への切替と専用境界を確認し、[4台の通常照会](#recheck353)の結果で [owners.signing_point](../../scripts/ops/testnet12_mad2_owners.py) を検査する。起動設定と稼働世代を保持する。先端・残高・承認にこのときの照会結果を流用しない。
2. [once_fleet.connect](../../scripts/ops/testnet12_mad2_once_fleet.py) に固定した運用コミット、HOSTS別の認証済みSSH接続と設定（[service_fleet.policies](../../scripts/ops/testnet12_mad2_service_fleet.py) の結果を UNITS で引く）、unit別の serviceObservations を渡す。各ホスト内は順に準備する。[VPS側](../../scripts/ops/testnet12_mad2_once.py)で1接続に1用途を固定し、担当機、所有者番号、起動設定、稼働世代を照合する。上限900秒で終了する。未使用接続は入力を閉じて破棄する。
3. 接続中に [enroll](../../scripts/ops/testnet12_mad2_enroll.py) へ invoke と install を渡し、新たに同一先端で4台照合を開始する。署名の前に4台の担保確認を完了し、同一機の所有者2と3は順に扱う。手数料付き取引ペアの作成と受け渡しはIBMに限定する。同じ接続から再試行しない。処理途中の変更・失敗・応答不明では全接続を閉じ、[原本](#resume337)を検査する。受け渡し成功後は直接照会で実際の収録と委員登録を確認する。

<a id="service354"></a>
### 反復照合用のサービス接続

[停止前に保存した引数](#capture350)を復元し、統合版の起動後に [service_fleet.policies](../../scripts/ops/testnet12_mad2_service_fleet.py) で4台の設定を作る。同じ運用コミット、unit別の認証済みSSH接続とピアのSHA256、設定を connect に渡す。返る services を [running.collect](../../scripts/ops/testnet12_mad2_running.py) の実機照合に使う。読取専用の接続では引数付きの要求を拒否する。署名・送信の経路とは分ける。停止・再起動・設定変更や応答不明時は接続を破棄する。途中の署名済み操作は[復旧手順](#resume337)で調査する。

[3台の実測](testnet12-palw-sessions-1218.md#service354)は旧版での予行。ヘッダー時刻に依存して署名の可否を判断しない。実際の発効後は4台で同じ親、選択先端、仮想DAA、委員状態を再確認し、稼働中の設定と実機検査に要する時間を測る。

<a id="recheck353"></a>
### 発効後、初回登録直前の反復照合

1. [起動設定の反映](#install352)と再起動後に、保存した引数で [running.collect](../../scripts/ops/testnet12_mad2_running.py) の通常の4台照会を実行する。実際の発効子とその次のヘッダー、未使用の初回境界を確認する。モデルは7件、識別子とstageは[署名前に照合した設定](../../scripts/ops/testnet12_mad2_follow.py)を使う。
2. [recheck.connect](../../scripts/ops/testnet12_mad2_recheck.py) に運用コミット、unit別の認証済みSSH接続とピアIDのSHA256、識別子、stage、モデルID一覧を渡す。返る接続を peers とし、同じ検査引数で running.collect に preconnected=True を指定する。サービス実機検査は各回の前後に必要。最初と最後の全台確認の間に各機で選択親、保存済み委員履歴、発効子、モデルをすべて再照会する。各機の[一時読取処理](../../scripts/ops/testnet12_mad2_recheck_worker.py)は鍵にアクセスしない。
3. [初回登録](../../scripts/ops/testnet12_mad2_enroll.py)の途中で親やサービスが変われば中断して記録を保全する。送信後の初回確認は直接照会に戻す。登録確認後に[モデル操作用の新しい接続](#receipts357)を使用できる。stageを指定しない旧版予行は登録に使用できない。

<a id="install352"></a>
### 停止した4台への起動設定反映

1. [停止保存後の照合](#stopped351)を満たしたら、同じ引数で [testnet12_mad2_install.plans](../../scripts/ops/testnet12_mad2_install.py) を呼び、各機の計画を保存する。切替直前の運用コミット、配布物、初回発効点、選択親、設定と起動スクリプト、復旧ペアを照合し、各計画の [cutover.digest](../../scripts/ops/testnet12_mad2_cutover.py) を別に記録する。
2. [install_fleet.run](../../scripts/ops/testnet12_mad2_install_fleet.py) にunit名をキーとする認証済みSSH接続、運用コミット、計画、独立したハッシュ、各機のDB・サービス保存ディレクトリ名の組、管理端末の新しい所有者専用記録先を渡す。既定は検査のみ。実際の反映時は apply=True を指定する。反映時も各機で停止、保全内容、配布物と設定を再検査する。4台への反映は一括で原子的には行えない。
3. 設定反映は新しい起動ファイルと追加設定だけを作り、systemdに再読込させる。4台の完了記録と[各機の実効設定](../../scripts/ops/testnet12_mad2_unit.py)、停止継続を照合する。途中失敗時は incomplete.json の未確認機器、各機の記録と残ったファイルを保全し、起動や再送をせず状態を調査する。
4. 設定反映だけでは起動しない。起動後は[実行ファイルと引数](../../scripts/ops/testnet12_mad2_bundle.py)と[4台の選択子と発効](../../scripts/ops/testnet12_mad2_running.py)を確認する。旧任期終了、監視プロセスの存在、設定の一致だけでは初回登録を送信しない。

<a id="stopped351"></a>
### 停止保存後の親と状態を検査する

[4台一括の保存と照合](../../scripts/ops/testnet12_mad2_cold_fleet.py)では、unit別SSH接続と運用コミット、毎回新しい所有者専用の記録先を使用する。run の既定 inspect は旧版の実効設定とPIDのみ照合する。12月19日 00:25 JSTに4台で一致、ビルド機だけPID 0。正常停止を別に確認した後、prepare に停止前の root、receipt、release と報酬照会 tracked を渡す。以下の保存、隔離読取、再照合を順に行い、全台合格時だけ install_fleet.run 用の plans、expected、locations を返す。各機の応答と独立したハッシュは管理端末に保全する。途中失敗時は現地調査し、再実行しない。設定反映と起動は別操作。仮想DAA不一致時の拒否を含む模擬試験3件成功、実保存は未実施。

[停止後の保存と再照合](../../scripts/ops/testnet12_mad2_cold_pair.py)の inspect で4台の旧版設定を照合済み。capture は停止済みの機器だけで実行する。運用コミットに固定した保存スクリプトを seat.sh として同梱し、返った db、seat、pair、pin を各機別に保全する。隔離読取後の recheck では保存時の応答全体を previous に渡し、独立記録した pin と照合する。通信断では現地を確認し、自動再実行しない。実保存・復元は未確認。

12月19日 00:22 JSTの[停止前の容量観測](../evidence/palw/testnet12-fence-30835-rc1/mad2-capacity-396.json)。DBとサービス保存見積、隔離用の空き基準を引いた残りは最小でも約57.2 GiB。中継機は稼働時のMemAvailableが約7.66 GiB、ノードのRssAnonが約6.61 GiB。停止後の推定14.27 GiBにはファイルキャッシュを加算していない。停止後は各機で実測し、隔離検査の10 GiB超を満たさなければ開始しない。ビルド終了・停止保存・復元の合格は別途確認する。

1. [停止前の記録](#capture350)を保全する。4台で通常版の正常停止を確認後、各機で[サービスの保存](../../scripts/drills/testnet12_stopped_seat_backup.sh)に版7ad4e4638を指定し、[DB保存](../../scripts/drills/testnet12_stopped_db_backup.py)と同じ専用の保存先を使う。[復旧ペア](../../scripts/ops/testnet12_recovery_pair.py)を source=launch.CANDIDATE、expected=None で検査し、各機の pairSha256 を独立記録する。
2. [isolation.inspect](../../scripts/ops/testnet12_mad2_isolation.py) に検査済みSSH接続、同一運用コミット、unit、DB保存パス、復旧ペア、独立記録のハッシュ、報酬照会、停止直前の保管方式を渡す。外部接続と稼働DBへのアクセスを遮断し、読取専用の保存DBに一時的な書込層を重ねて旧版で開く。資源不足、読取失敗、終了不明時は現地の停止状態と一時領域を確認する。以前の2b67d21d6の保存DBは予行専用。
3. 4台で元の停止が続いている間に手順1の復旧ペア検査だけを expected=None で再実行する。これにより停止世代、現地DBと保存DB、設定、台帳を再検査する。[stopped_match.match](../../scripts/ops/testnet12_mad2_stopped_match.py) に停止前の記録と独立したハッシュ、運用コミット、配布物ハッシュ、初回のペアハッシュ、再検査結果、各機の隔離読取結果を渡す。一致は停止保存時の状態に限る。以後のサービス交代や外部のチェーン進行を検出したら再調査する。切替後の選択子、発効と登録は実機で別に確認する。

<a id="capture350"></a>
### 送信前に用意する保存先と切断後の復元

1. 管理端末の所有者専用ディレクトリを絶対パスで用意し、毎回新しい record = [testnet12_mad2_cutover.Archive](../../scripts/ops/testnet12_mad2_cutover.py)(parent) を作る。両接続は同一の運用コミットを使う。[4台の照合](#native347)で archive=record を指定する。該当候補がなければ記録は作られない。
2. 候補が定まると record.path に intent.json と各サービスの応答が順次保存される。照合と保存内容の再検査が完了した場合のみ receipt.json を作る。結果とともに record.path、record.receipt のSHA256文字列、運用コミット、別途検査済みの配布版3点のSHA256を保存先から独立した運用記録に残す。実行中の鍵や署名データは記録に含めない。
3. 切断後は保存先を上書きしない。完了記録または独立したハッシュがなければ不完全として原本を保全する。記録だけで操作の成否を判断せず各機のサービス、DB、発効と登録履歴を調べる。停止前で変化がなければ新しい親で再取得。停止後は停止保存と選択状態の調査を優先する。
4. 完了記録があれば restore(path, expected, operations=commit, release=release) で[切替後の検査](../../scripts/ops/testnet12_mad2_running.py)用の引数を復元できる。復元結果には停止・発効・署名・再送の許可も、現在の親を保証する効力もない。停止直前・停止後の親、発効後の選択子と4台のサービスを実測する。

<a id="native347"></a>
### 初回設定を各機で照合する手順

1. [配布](#artifacts343)と[4台の新旧CLI比較](#transport342)の後、各unit名に対応するSSH引数とピアのハッシュを使う。window.connect に[通常版の資産照合](#balances344)と同じ tracked=q を渡す。[window.connect](../../scripts/ops/testnet12_mad2_window.py)と[native_fleet.connect](../../scripts/ops/testnet12_mad2_native_fleet.py)は候補出現前に開く。後者には運用コミット、接続、ピア、通常版ノードとシーダーのハッシュ、release に統合版3本のハッシュ、comparison に比較結果を渡す。release=None は使い捨ての過去候補の予行専用。
2. [初回限定の条件](#cross319)で明示した A について native_fleet.collect(channels, readers, original, node, seeder, release, A, archive=record) を実行。None は該当候補なし。[各機の設定検査後](../../scripts/ops/testnet12_mad2_native_fleet.py)に、同じ親で初回登録と同意の手数料入力、報酬出力・準備金、取込世代、候補と委員履歴の再照合が必要。最終確認は一度だけ使用できる。使用済みの接続を再使用しない。実親や取込世代が動いた場合は切替を中止し、発効状況と4台を改めて確認する。
3. [起動設定の照合](../../scripts/ops/testnet12_mad2_stage.py)で得た結果は非実行の控え。原本と4台の記録を保存し、停止直前と停止保存後にも親を照合する。別工程で切替後に[running.collect](../../scripts/ops/testnet12_mad2_running.py)のキーワード引数として使用する。登録・署名には発効後の確認が必要。

[12月18日 20:20 JST　初回発効候補の観測](testnet12-palw-sessions-1218.md#window346)　通常版での直前観測を短縮。4台への配備権限や発効済みの証跡には使用しない。

<a id="window346"></a>
### 初回発効候補の取得

1. [配布](#artifacts343)と新旧比較の後、通常版のサービスとピアを全台で再確認する。[connect](../../scripts/ops/testnet12_mad2_window.py) に運用コミット、認証済みのSSH引数、各ピアIDのSHA256を渡す。後二者はunit名で対応付ける。候補が現れる前に一時接続を確立する。[各機の処理](../../scripts/ops/testnet12_mad2_window_worker.py)は非特権でローカルRPCだけを読み、起動後900秒または2,048要求を上限とする。
2. scan で4台の親・仮想DAA・親集合を照合。[初回限定の条件](#cross319)を満たす明示の A を指定し、capture(channels, original, A) を実行。None は候補なし。結果があっても[4台の再照合](../../scripts/drills/palw_fleet_pin.py)と[設定作成](../../scripts/ops/testnet12_mad2_prepare.py)までで、配備・署名・発効は未実施。通常の＋100更新と区別する。
3. tip と profile の原本と review を保全し、[新旧のネイティブ読取・起動設定・停止保存](#artifacts343)へ進む。設定作成後に親や候補が動く可能性がある。最終観測と起動設定が同じ親を指すことを確認。観測が失効した場合は停止前に中止し、発効・登録がなければ取り直す。停止後や発効状況が不明な場合は保存した世代と選択状態を先に調べる。

[12月18日 20:11 JST　監視設定と7モデルの照合](testnet12-palw-sessions-1218.md#watch345)　通常版の3台照合済み。4台の新設定での観測は初回発効後。

<a id="watch345"></a>
### 発効後の監視設定

1. [稼働検査](../../scripts/ops/testnet12_mad2_running.py)の collect に統合版の配布物、起動スクリプト、7モデルを渡し、発効した子と次のヘッダー、未使用の初回登録境界、4台のサービスを確認する。通常版の監視設定は各機で起動時の引数と照合し、ホスト名をキーとする prior に保つ。
2. [check](../../scripts/ops/testnet12_mad2_watch_probe.py) に stage、prior、上記の collect を使う observe、認証済み4接続 sessions、運用コミット commit を渡す。[設定生成](../../scripts/ops/testnet12_mad2_watch_handoff.py)は旧設定のピアと席を固定し、変更後の合意設定ID、日程ID、取込世代、発効DAAを照合する。前後の起動世代・選択点や7モデルの状態が異なる場合は観測を破棄する。
3. 成功時の configs と packageSha256 は[監視](../../scripts/ops/testnet12_mad2_watch.py)の起動用。check は常駐化しない。新設定で各機の監視を起動して確認する。旧設定での読み取りエラーを認可の失効と判断しない。初回登録には[所有者4件の同意](#enroll338)と新たな選択状態の照合を必要とする。

[12月18日 20:05 JST　CLI検査前後の資産照合](testnet12-palw-sessions-1218.md#balances344)　配布前と新旧CLI比較時の照合手順を更新。

<a id="balances344"></a>
### 通常版の報酬出力と準備金

- DAA 30,663の保存済み getPalwAcceptanceReads 応答を使う。4台分の reference.json の各 u が同一であることを確認し、[query](../../scripts/ops/testnet12_mad2_balances.py) に1台分の u を渡して q を得る。元応答と要求のハッシュを固定した。現在の応答から基準を作り直さない。
- [4台の呼び出し](#transport342)で tracked=q を指定する。通常版CLIの前後に各機で出力と準備金を照合し、各ピアと取込世代を記録。[配布](#artifacts343)には稼働4台の結果が必要。受信後の比較にも同じ q と配布物のハッシュを使う。
- 先端・仮想親・仮想DAAの移動は観測を破棄して4台の読み取りを取り直す。対象の欠落、台帳の読取時点の不一致、残高変化は観測記録を保全して調査する。再照会は読取操作だけを対象とし、署名・送信は[復旧手順](#resume337)に従う。

[12月18日 19:58 JST　通常版の4台照合と配布の予行](testnet12-palw-sessions-1218.md#artifacts343)　通常版の検査済み。統合版の配布と4台のCLI比較は未了。

<a id="artifacts343"></a>
### 初回登録に使う配布物の照合

d5390e9316専用。[事前に固定した20項目](../evidence/palw/testnet12-fence-30835-rc1/linux-inputs-365.json)に output/SHA256SUMS、release322.log、release322.metrics を加えた23項目を検査する。[配布元の検査](../../scripts/ops/testnet12_mad2_artifacts.py)で項目不足・追加・重複、内容変更、ビルドの終了未確認、計測開始時刻の不一致やOOMを検出したら転送を止める。[途中経過](testnet12-palw-sessions-1218.md#receipt365)と完了記録を区別し、復帰と4台の実測を改めて確認する。

1. ビルドの正常終了、ビルド機の通常版復帰、全台の整合、固定ソースと検査記録を確認。候補3本のSHA256とビルド記録 candidate.sha256 自体のSHA256を別途照合。通常版の[検査](#transport342)を再取得する。
2. [Delivery](../../scripts/ops/testnet12_mad2_delivery.py) に運用コミットと認証済みの4接続を設定。deliver(pins, receipt, ordinary) に3本のハッシュ、ビルド記録のハッシュ、services("ordinary", tracked=q) の出力を渡す。転送が中断した場合は各機の状態を確認し、配置済みの機名だけを existing に指定する。[受信側](../../scripts/ops/testnet12_mad2_artifacts.py)は既存の候補ディレクトリを上書きしない。
3. 全機の再検査後、同じ3本のハッシュを使い[新旧CLIを比較](#transport342)。配布操作は起動設定、台帳、署名に触れない。

[12月18日 19:50 JST　4席の呼び出しと投票手順](testnet12-palw-sessions-1218.md#transport342)　現在は通常版3台とビルド機の停止を確認。委員未登録、認可0/7。

<a id="transport342"></a>
### 4台の検査、初回登録、モデル投票

1. [Transport](../../scripts/ops/testnet12_mad2_transport.py) に運用コードの完全なコミット、認証済みのSSH引数と宛先、審査済みの機別設定を渡す。配布版のコミットと運用コードのコミットを区別する。接続順から席番号を推定しない。通常版の検査には node と release=None を指定し services("ordinary", tracked=q) を使う。4台の復帰後は独立に照合した配布物3点を release に指定し services("compare", tracked=q) で4台の successorCompared と審査結果・先端を確認する。
2. 切替後の[起動確認](../../scripts/ops/testnet12_mad2_running.py)には prior、release、preview、launcher を固定した別の Transport を使用し、services() を渡す。発効境界を照合後、[初回登録](#enroll338)の invoke と install に同名のメソッドを接続。通信断時は[処理段階別の再開手順](#resume337)に従い、予約復旧には sealed、送信確認には native を使用する。応答が不明な操作を自動でやり直さない。
3. [advance](../../scripts/ops/testnet12_mad2_model_dispatch.py) の observe は元の初回送信記録を含む running.collect。提案時だけ proposal_terms に[初回指定](#terms358)または確定済みの proposalId と deadlineExclusive を渡す。提案・開示が受理された後に、投票用の4台の peers、審査した3席の slots と賛否 yes を明示して別に呼ぶ。手数料台帳と同じ場所の first-model-ballot と first-model-quorum を保存する。席の変更、賛否の反転、期限の延長は禁止。収録依頼後は[判定照合](../../scripts/ops/testnet12_mad2_decision.py)で4台の採択結果と実効採掘認可を別々に確認する。

[12月18日 19:39 JST　初回登録と提案の手数料照合](testnet12-palw-sessions-1218.md#index340)　通常版3台で選択DAA 31,966が一致した。公開網では委員未登録、認可0/7。

<a id="index340"></a>
### 手数料検査時の転送量削減

手元の直接RPCを [FeeIndexPeer](../../scripts/ops/smol_admission_carriers.py) で包み、fetch を同じノードの認証済みVPSで動く [project](../../scripts/ops/testnet12_mad2_index.py) に接続できる。ホストとポートは事前に照合した起動設定に固定し、同じサービスであることを前後で確認する。全件転送の通常経路も維持。差異があればその試行を止める。署名後に先端が変わった場合は[復旧手順](#resume337)に従う。

[提案と集約票](testnet12-palw-sessions-1218.md#carriers339)の model-fees 応答は両端で e808165e7e 以降の同じ版を使う。署名済み取引と transactionHashes の両方を受け取り、順序・ID・ハッシュが一致してから台帳を予約する。

[12月18日 19:29 JST　4席の同意と初回登録依頼](testnet12-palw-sessions-1218.md#enroll338)　稼働3台で選択DAA 31,962一致。委員未登録、認可0/7。

<a id="enroll338"></a>
### 新任期の初回登録

1. 統合版の4台で実親に結び付いた発効とその後のヘッダーを確認する。[running.collect](../../scripts/ops/testnet12_mad2_running.py) に審査済みの配布物・起動設定を指定し、委員未登録、未使用の初回境界と4台一致を確認。IBM側の受信先は空で、既存の署名依頼・予約・送信がないことを照合。
2. [enroll](../../scripts/ops/testnet12_mad2_enroll.py) に元の手数料台帳と発効した契約、IBMのRPC、各ホストで照合した席情報、毎回新たに running.collect する observe を渡す。認証済みの各VPSで invoke を [issuer.execute](../../scripts/ops/testnet12_mad2_issuer.py)、IBM限定の install を [dispatch.execute](../../scripts/ops/testnet12_mad2_dispatch.py) に接続。VPS側で既知のハッシュを使う。通信断時は新規処理を繰り返さず[元の依頼を照合](#resume337)する。
3. inboxInstalled は収録依頼の配置までを示す。元の送信記録と[選択枝での受理・委員の一致](../../scripts/ops/testnet12_mad2_follow.py)を4台で確認してからモデル提案に進む。担保所有者の同意をモデルの賛成票として扱わない。

[12月18日 19:24 JST　初回署名後の復旧](testnet12-palw-sessions-1218.md#resume337)　署名・予約・送信を分けて記録する。初回登録の通信断時は下記に従う。

<a id="resume337"></a>
### 通信断後の再開

1. 元の手数料台帳、依頼、各台の署名記録、収録記録、選択枝の受理を先に調べる。ペア未完成時は[署名記録](../../scripts/ops/testnet12_mad2_payments.py)を保全し、同一の依頼・入力・親に対して元の処理を再開できるか確認。新規の署名依頼に置き換えない。
2. IBMで first-signed-pair.json が完成し、予約・送信が未実施なら、[reservation.recover](../../scripts/ops/testnet12_mad2_reservation.py) の fetch を認証済みIBMの [dispatch.read_signed](../../scripts/ops/testnet12_mad2_dispatch.py) に接続。元の依頼、4台の起動世代、選択先端、仮想DAA、4件の同意、手数料入力、取引ID、署名込みハッシュを照合し、予約だけを復旧する。
3. 予約済みで未送信なら送信前の検査を改めて実施。送信を試みた後は dispatch.recover で元の記録と受理を照合し、再配置しない。親や起動世代の変更、記録の欠落・不一致時は停止し、別の親へ付け替えない。

[12月18日 19:14 JST　初回手数料検査と通常版CLI](testnet12-palw-sessions-1218.md#fees336)　旧任期は終了。手数料の入力2件が3台で一致。署名や資金操作なし。次の照合には新しい観測を使用する。

1. [通常版の4台復帰](testnet12-palw-sessions-1218.md#inbox335)後、[手数料診断](../../scripts/ops/testnet12_mad2_fee_probe.py)を --after-binding で実施。使用済みの紐付け入力を候補に戻さない。手数料台帳と紐付けの受理記録は別に照合。旧診断の3入力は紐付け前だけに適用。
2. 各台の通常版が動作中に、検証済みのLinux配布物3点を[候補ディレクトリ](../../scripts/ops/testnet12_mad2_bundle.py)に置き、[CLI比較](../../scripts/ops/testnet12_mad2_cli_compat.py)の compare に tracked=q、unit、稼働中ノードのSHA256、独立に照合したreleaseのハッシュ3点を渡す。release=None は通常版の観測に限る。4台で successorCompared が真、選択ブロック・親・仮想DAA・審査・手数料入力と各版のハッシュが一致することを確認する。
3. 旧任期での拒否は新しい初回登録の成否を示さない。[切替](testnet12-palw-sessions-1218.md#cutover334)後、[初回発効と委員未登録の確認](../../scripts/ops/testnet12_mad2_follow.py)、4席の審査、同意を実施。署名・送信直前も最新の台帳と記録で再検査する。

[12月18日 19:04 JST　Linux回帰と初回登録の事前検査](testnet12-palw-sessions-1218.md#inbox335)　初回署名記録と投票記録なし、既存の送信用ディレクトリは空。既存の予約と署名を実行直前にも確認する。統合版はビルド中。

- 4台の通常版で新しい共通の親と候補を確認し、[4台の予行](../../scripts/ops/testnet12_mad2_fleet.py)と同じ入力を使用する。各台で所有者のみが扱える統合版のディレクトリを用意し、照合済み配布物3点を置く。[stage](../../scripts/ops/testnet12_mad2_stage.py)に各台の元の起動設定の検査結果とその時点の観測を渡す。保存先は権限0600の preview- とSHA256を連結したファイル。これは起動設定には適用されない。
- 全台分の結果を集めたら通常版の稼働状態を取り直し、同じモジュールの match に前後の状態と当初の入力を渡す。返された機別のSHA256は[稼働確認](../../scripts/ops/testnet12_mad2_running.py)の launchers に使用する。実際の親や候補の変更、署名済みファイルの残存、他機の起動設定混入時は切替を中止する。初回境界と4台での受理が確認できるまで委員登録済みとしない。

[12月18日 18:56 JST　初回登録前の切替・復旧準備](testnet12-palw-sessions-1218.md#cutover334)　通常版の稼働3台で選択DAA 31,949が一致。認可0/7。4台で現行の起動設定と統合版への変更案を照合。初回登録前は次の手順を使う。

1. Linux配布物・4台復帰・通常版の観測と発効案を照合する。各ホストで [observe](../../scripts/ops/testnet12_mad2_unit.py) に integrated=False を指定。既存の委員鍵、署名・投票・予約・送信の記録を別管理し、DBと一緒に巻き戻さない。
2. 正常停止した各台で[関連データ保存](../../scripts/drills/testnet12_stopped_seat_backup.sh)の第2引数に 7ad4e4638 を指定。[DB保存](../../scripts/drills/testnet12_stopped_db_backup.py)にはseat5で64 GiB、他は12 GiBの予備領域を指定。[同一停止世代の照合](../../scripts/ops/testnet12_recovery_pair.py)に --source 7ad4e4638f3aba175d4fbdded8594f1297669093 を渡す。機別に両方のパス・manifestSha256・pairSha256を独立に記録。ビルド中の停止を流用しない。
3. 発効前に戻す場合は発効境界を越えていないことを先に確認。通常版の設定に戻してから、同じ --source と保存した --expected-pair および --check-restored で停止ファイルを再照合する。発効済み・選択枝不明・新規取引ありの場合に旧版を自動起動しない。統合版で進む場合は新設定の読込と実際のプロセスを各台で再検査し、発効と初回署名の確認を続ける。

[12月18日 18:50 JST　初回配賦の受理確認](testnet12-palw-sessions-1218.md#receipt333)　登録・投票の取引と初回配賦は別に送信する。配賦のCLI応答消失時は原本で受理を確認し、再送しない。

[12月18日 18:35 JST　初回配賦の記録と復旧](testnet12-palw-sessions-1218.md#assignment331)　採択後の初回配賦でIBM側でも提案・投票の原本と受理を照合する。再試行は同じ依頼と完了済みの記録に限る。

**12月18日 18:25 JST**　[VPS 4席の事前検査](../evidence/palw/testnet12-fence-30835-rc1/committee-hosts-330.json)。通常版の起動スクリプトを各台で再構成して照合。設定検査用バイナリ、委員名簿、1.7B資料が一致し、委員鍵4席と所有者鍵4件の配置・権限を確認した。委員の第4席とその担保所有者の保管先は異なる。投票記録・収録用入力なし。Linuxビルド用の1台はノードを停止中。稼働3台の選択DAA 31,937、委員未登録、投票中0件、採掘認可0/7。追跡中の残高は不変。復帰後は4台の照合から再開し、発効直前の実親を採取する。署名・登録にはこの観測を流用しない。

[12月18日 18:21 JST　1.7Bの登録者担保と配賦](testnet12-palw-sessions-1218.md#producer329)　採択後の配賦には同一選択枝での決定・認可・市場成立が必要。資本配賦の手数料入力を初回登録と投票から分離した。

**12月18日 18:08 JST**　[登録後の提案・集約票の受け渡し](testnet12-palw-sessions-1218.md#model328)。登録の受理後に提案、提案の受理後に集約票を配置する。別の親・子、途中の入力使用、二重配置を拒否する。

**12月18日 17:58 JST**　[初回登録の受け渡しと復旧](testnet12-palw-sessions-1218.md#dispatch327)。登録を渡す前に両端で記録し、親と候補を再照合。応答消失時は元の送信前記録と選択枝の受理を照合する。

**12月18日 17:46 JST**　[初回委員の任期と決定後の4台照合](testnet12-palw-sessions-1218.md#decision326)。初回の役務終端を超える案件を支払い前に拒否。署名前に投票期限＋64の証拠期間終端と役務担保の解放可能点を区別する。

**12月18日 17:36 JST**　[1.7Bの提案・開示・集約票の費用と紐付け受理の確認](testnet12-palw-sessions-1218.md#fees325)。監視4台、委員登録前。支出済みの紐付けは再送しない。所有者4件の同意と登録の受理後にモデル提案を準備する。

**12月18日 17:21 JST**　[4台に1.7Bの投票資料を配置、隔離鍵の3席全4通りを検証](testnet12-palw-sessions-1218.md#ballots324)。Linux型検査成功、回帰用ビルド中。公開稼働3台で選択DAA 31,913一致。MAD2未登録、投票0件、採掘認可0/7。

各台の統合版が完成したら stage_public_inputs で配置済み候補と名簿を再照合する。登録後、提案と開示の2取引が選択枝で受理され、投票期限内であることを確認する。ballots.collect には4台の同時観測、元台帳、対象の3席、審査済みの賛否を渡す。各台の issuer.execute の ballot を使い、集約時の決定IDと実際の台帳上の決定を照合する。

**12月18日 17:09 JST**　[初回登録の署名保存と手数料予約](testnet12-palw-sessions-1218.md#fees323)。監視4台、稼働ノード3台で選択DAA 31,909一致。委員未登録、認可0/7。運用側8d2e3b224cは隔離検査済み、公開署名と送信は未実施。

統合版と同じ信頼済みセッションから各ホストの名簿と起動世代を照合し、IBMには承認済み候補ファイルもSHA256で照合して配置する。4台の観測を固定し、owners.collect の review と owner を各VPSの issuer.execute に接続する。reservation.reserve は元の紐付け台帳を保持し、issue だけをIBMに依頼する。通信断時は[処理段階別の再開手順](#resume337)に従う。予約の成功だけではHeartbeatへ渡さない。

<a id="build322"></a>
**12月18日 16:52 JST**　[4台の初回切替予行とLinux統合版の開始](testnet12-palw-sessions-1218.md#build322)。seat5停止中。稼働3台の選択DAA 31,902、MAD2未登録、認可0/7。実署名・配備・投票は未了。別DBのRC2で初期同期中の停止時に異常終了。

1. t12-regression322.service の終了とseat5の復帰、配布物3点のビルド元とハッシュ、回帰、実DB・残高・復旧手段を照合。署名記録および初回送信記録を保持する版を使う。旧CLI固定の費用検査は新版の実物と結果を検証してから更新する。
2. 予行31,896を破棄扱いとし、通常版4台で新しい親と直近候補を取得。下記手順の通常版照合に続いて統合版の設定読取と全起動引数を検査。IBMだけを署名済み取引の読込先とし、最初の配備前に未処理のファイル・予約がないことを確認。移行前の停止保存を照合し、実親変更時は中止。
3. 発効後は新しい設定IDで4台の監視を再開。running.collect に統合版の release と launchers を渡す。境界の子と後続ヘッダーが確定し、4台の委員未登録と未使用の任期が一致した後に、各保管先のCLIで4件の同意を取得。署名時の選択先端変更は元の記録で復旧。初回登録と同意を同一候補に載せ、受理と4席の担保記録を照合後に個別案件の投票へ進む。

<a id="seats321"></a>
**12月18日 16:34 JST**　[VPS 4席の監視と1.7Bの紐付けを確認](testnet12-palw-sessions-1218.md#seats321)。手数料469,687 sompi。公開4台の選択DAA 31,895、委員未登録、採掘認可0/7。次は初回発効と4所有者同意の同時収録を準備。

1.7Bの紐付けは再送・再署名しない。元の smol-testnet12-registrant-fees.sqlite3 と署名記録を保持し、変更のない選択枝で釣銭、同意専用入力、残りの承認済み入力、期限・Mass・支出上限を再照合する。所有者鍵の保管先は3台。4席の署名を正規の保管先で別々に取得し、同意と委員登録を同一候補で扱う。稼働中の監視は旧設定に固定しているため切替時に4台の設定とピアを再照合する。委員の履歴と各案件の原文・署名・定足数・受理を別途確認する。

<a id="cross319"></a>
## 初回発効の直前検査　12月18日 15:48 JST

[公開4台での確認結果](testnet12-palw-sessions-1218.md#cross319)。全工程の作業許可は[継続承認済み](../../AGENTS.md)。一度の境界で任期が始まるため、事前に4所有者が各自の正規の署名手段で参加できること、手数料の支払元・上限、役務の担保、TB1との共用枠、復帰手順、登録用CLIと収録ノードを確認する。公開鍵の一致だけで署名の可否を判定しない。

1. [4台観測](../../scripts/ops/testnet12_mad2_tip.py)を通常モードで取得。仮想DAAと実際の候補のDAAが同じで、Blueが増加し、直接親集合が変化せず、候補の状態ルートが選択先端の処理後の状態と一致することを照合する。旧kernel限定記録・候補なしの過去の記録は切替に使用しない。
2. [設定の作成](../../scripts/ops/testnet12_mad2_prepare.py)に旧設定 `--original`、観測ファイル `--tip`、固定した `--tip-sha256`、個別の `--activation-daa`、空きのある作業先 `--output-dir` を指定。親DAA < A ≤ 候補DAA < A＋4,096 のときだけ処理する。出力名は `mad2-<SHA256>.json`。作業先は起動先と分ける。重複名なら既存ファイルを保全。作成時点の記録には4席の同意文のダイジェストを含む。実際の同意署名は境界確認後に取得する。
3. 同じ配布版の `misaka-dnsseeder --network-id testnet-12 --check-profile --override-params-file` に設定ファイルを指定し、元の識別子・他の発効点・後継IDを確認。[各台の引継ぎ](../../scripts/ops/testnet12_mad2_handoff.py)と[全台の比較](../../scripts/ops/testnet12_mad2_fleet.py)で同じ観測・実行物・設定と直近の候補を照合。最終的な選択親が動いた場合は作業先の候補を失効扱いにし、未発効・未登録を確認して採取からやり直す。既発効・送信結果不明なら元の証跡と受理記録を先に復旧する。
4. 発効後は[実行中の照合](../../scripts/ops/testnet12_mad2_running.py)で選択子と次のヘッダーが確定する境界を確認し、元の役務期間で4所有者の同意・登録を同一候補に収録。今回検査した過去のDAA 31,877の試験設定は使用しない。

**12月18日 15:37 JST**　[4席・135Mと手数料の期限](testnet12-palw-sessions-1218.md#fee318)。選択DAA 31,874で4台一致。135Mの24候補とも認可待ち。TB1の手数料検査を修正、未配備。

**12月18日 15:28 JST**　[公開Testnet12の作業は全工程で継続承認済み](testnet12-palw-sessions-1218.md#grant318)。4台で選択DAA 31,871、MAD2未登録、採掘認可0/7。担保所有者の同意と合意上の受付条件は維持する。

**12月18日 11:28 JST 方針更新**　[依存関係と達成条件](testnet12-palw-sessions-1218.md#dependencies)で管理する。以下の固定回数は旧計画の記録。単独でP0のTB1・MAD2・全7モデルの認可とP1の有償経路を先行調査し、修正を集約する。進行中のLinux成果物を再利用し、次の配布版は統合候補の確定後に一括作成する。MAD2限定初回の発効点は独立。

**12月18日 10:56 JST**　[第2・3・6回のTB1復旧検査](testnet12-palw-sessions-1218.md#shared301)。公開3台でDAA 31,769、委員未登録、採掘認可0/7。4席の共用担保は仮予約可能。容量検査を通った仮日程は過去434開始位置の全件で必須のBlueが欠ける。Linuxビルド・4台復帰と並行し、選択履歴と生成条件を検査する。回帰67件成功、公開変更なし。

**12月18日 10:40 JST**　[第3・6回の135MとTB1](testnet12-palw-sessions-1218.md#paid300)。公開3台の2地点で採掘候補24件とも認可待ち。台帳複製上の1 MISAKAの報酬枠は委員候補を除く19/20件で確保可能。登録者の初回配賦には有効YESと市場を確認する。31,762の3台でTB1初回復旧なし、手数料候補5件未使用。4台復帰後にTB1とMAD2の共用担保を照合。QF1は既設Fenceにより有効、今回の変更なし。

**12月18日 10:23 JST**　[第3・5回の7件照合](testnet12-palw-sessions-1218.md#models299)。稼働3台で選択DAA 31,756が一致。委員未登録、採掘認可0/7。初回候補135Mの登録者担保は採掘下限未満。別の適格な採掘者、G14、資本と権限を照合する。旧Qwen 2Kの同一ID認可と休眠1.7Bの復帰は未確立。MacのCLI47件成功。Linuxの配布版と4台復帰を待って再確認する。今回の修正は未配備。

**12月18日 10:09 JST**　[第3回の署名復旧](testnet12-palw-sessions-1218.md#cli298)。b342f8b985のMacノード回帰26件成功。0c3e53928bの所有者同意と手数料署名は単体14件、別プロセス15試行で復旧条件を確認。CLI結合回帰は実行中。修正は未配備。

**12月18日 09:55 JST**　[第3回の初回委員登録の再送防止](testnet12-palw-sessions-1218.md#submit297)。b342f8b985の単体5件とdb309404b2の関連145件成功。Macノード結合回帰は再ビルド中。次候補、未配備。公開3台で側枝の取引が選択子で受理された過去の実例を確認。09:52に公開3台の選択DAA 31,744が一致、委員未登録、採掘認可0/7。

**12月18日 09:32 JST**　[公開履歴と初回境界の再生](testnet12-palw-sessions-1218.md#replay296)。3台の保存状態で通常版3遷移を再現。仮の境界追加後に子ヘッダーを再計算し、状態復元・差分の巻戻しと再適用に成功。実発効・実DB再編は未検証。公開3台は31,737、認可0/7。

**12月18日 09:09 JST**　[第3回の手数料とMass](testnet12-palw-sessions-1218.md#quote294)。31,727・31,728の3台で登録と同意の手数料合計1,211,324 sompiを試算。2件単独ではMass上限内、関連130件成功。4台復帰後の再検査を監視中。公開署名・支出・委員登録なし。採掘認可0/7。

**12月18日 09:02 JST**　[第3回の4席の担保余力](testnet12-palw-sessions-1218.md#capacity293)。公開3台の31,725と31,726で、指定4席とも必要額で候補に残り、各席の見積額と1 sompi上の境界が一致。検査側124件成功。4台での再測定・MAD2実拘束・同意は未完。

**12月18日 08:34 JST**　[公開3台の登録経路と135M実行](testnet12-palw-sessions-1218.md#r291)。初期3件、別途BFT採択が必要な4件を照合。135Mの登録IDでローカル推論・再実行一致。委員未登録、公開採掘認可0/7。第2回のLinux回帰用ビルドと第3回の準備を継続。

**12月18日 08:17 JST**　[公開PALWの12回計画](testnet12-palw-sessions-1218.md)。第1回完了。Mac 310件成功、4件除外。31,706で採掘認可0/7。第2回のLinux回帰用ビルド中。有償1モデルの決済・無人後継は第8回、全体は第12回を目標。

**12月18日 07:02 JST**　[履歴保存と公開4台の照合](testnet12-public-cycles-1217.md#storage285)。通常版7ad4e4638は配備済み。DAA 31,682で4台の読取一致。MAD2未登録・認可0/7。Wallet 26398fcac8はMac 72件、WASM 13工程、Node保存とChromeの履歴移行成功。実口座移行・次候補配備は未実施。

**12月17日 22:58 JST**　[Linux通常版プレリリース](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-ordinary-31560-rc1)を公開。[ビルドと4台再同期の記録](testnet12-sessions-1216.md#t12-1217-264)。通常更新の目標31,560は未到達。配備とMAD2発効は未実施。

**12月17日 17:36 JST　公開保留**　[現行設定と合成FirstEnrollmentのCLI照合](testnet12-sessions-1216.md#t12-1217-247)。Mac 26件成功。Linuxは入力照合済み、通常release待ち。オフラインの旧期限表示から登録可否を判定しない。

**12月17日 10:59 JST　ユーザー決定で今回の公開範囲を変更**　通常版の切替・MAD2限定初回登録の発効と公開4台の更新後確認まで。PQ専用Fence・移行・復旧は別途扱う。09:29の範囲指定と以降の旧判定に優先。公開保留。[対象と残件](testnet12-sessions-1216.md#t12-1217-1059)。

2026年12月17日 JST、T12-MAD-020。**ユーザー決定「限定初回登録を復旧方針として採択する」。発効値と公開操作は未承認。** 旧条件での初回登録は終了している。通常交代には承認元の現任委員が必要で、未登録状態から始められない。[RFC-0007 §§5・6・16・16.1](../rfc/0007-bft-model-admission.md) と [ADR-0007](../adr/0007-bft-only-model-admission.md) に従う。委員が成立した後に定足数を失う場合の特例復旧は未採択であり、今回の未登録とは分ける。

## 公開旧版での観測

主担当が08:50:48〜56に採取した `fence-1235/admission31.json`（SHA256 `04d420b3dbba5235de2f23b65281d4050c0a4633c56edef61a75b80ce9808d5b`、終了0）では、4台から次の異なる時点を照合した。

| 対象 | 観測結果 | 判定できる範囲 |
|---|---|---|
| 選択先端の親 | `8d220f34…`、DAA 31,188、Blue 127,708、PALW state root `f2e3c146…` | 旧役務の排他的終端 28,714 を経過。authority・registration・boundary・generation・opening・seat・due・activity の8分類はすべて0件 |
| 選択先端 | `721c9963…`、DAA 31,189、Blue 127,711、仮想DAA 31,189 | 委員未登録。TB1初回復旧も未記録。役務担保額で共通候補24件 |
| 次の受付評価 | DAA 31,190 | 指定7登録の有効YESは0件、採掘認可0件、欠測0件。応答は全件 `effectiveAdmissionYes=null` で、NO決議を示さない |

役務4席の[公開原票](../evidence/palw/testnet12-mad2-service-seats-public.json)の順序は出力番号 0・5・7・6。4件とも各93,906,321,001,040 sompiのUTXOを観測。同意取引用の手数料候補6,081,608,351 sompiは金額・script・旧DAAが一致した。これらは担保余力、未予約、手数料の支出可能性、鍵保有者の独立性・同意、役務選出を確約しない。[以前の手数料3候補の観測](../evidence/palw/testnet12-fence-30835-rc1/producer-facts-0539-1217.json)は別の選択点である。

## 承認と実行の依存関係

1. **未登録に限る復旧方針は採択済み**。旧発効24,618、旧終端28,714、既存の契約・資産・期限は保存する。[当初の実装・回帰の記録](testnet12-independent-audit.md)に続き、今回、未登録履歴での [FirstEnrollmentV1](../../consensus/core/src/palw_tb1/mad2_first.rs) の一度限りの利用を復旧方針とした。旧profileの複数の発効点を一括設定する `assemble_testnet12_paid_profile.py` ではこの変更を構成できない。
2. **発効入力と公開変更の承認**。network・genesis・admission plan、直前の params、schedule、identity の3 ID、独立した発効DAA (A) とその直前の実親の block・DAA・Blue・PALW state root を固定する。[設定検査](../../consensus/core/src/config/params/mad2_first.rs)では公開Court・GC2・ROLE解除V2の後継設定より前に導入し、他の発効点と共有できない。通常更新で使う選択DAA＋100は初回登録の境界を決めない。[RFC-0020 §12.7のPQ専用発効](../rfc/0020-devnet-release-and-migration.md)やTB1復旧の権限も流用しない。配備・有効化は継続承認の範囲で対象バイナリと設定を照合する。
3. **実親と未使用履歴の再検証**。前掲の親は既に子を持つ過去の観測点。将来の発効を跨ぐ実親に転用できない。実親DAAは旧終端以上かつ (A) 未満であり、[合意側の照合](../../consensus/core/src/palw_state_v2/mad2_first.rs)では指定した実親と未登録履歴が一致し、子のBlueが増加し、子のDAAが (A) 以上 (A+4096) 未満であることを要する。親の交代、既使用、旧記録の発見、期限超過では当該条件のまま進めない。境界行は登録行と別に保持される。
4. **担保所有者の個別同意と取引承認**。[通常CLI](../../misaka/apps/cli/src/mad2_enrollment.rs)で選択ヘッダーが境界行を含む親状態を確定した後に、`review-mad2-enrollment` と [`review-mad2-service-bonds`](../../misaka/apps/cli/src/mad2_enrollment/service.rs) を通す。相異なる4席、用途別の鍵、適格担保の余力と未使用UTXO、genesis市場の移行条件を再確認。元本は各20,165,333,013 sompi、合計80,661,332,052 sompi、勤務終端 (A+4096)、通常解放 (A+4160)。未決事件のある席は拘束を継続。4所有者の当該絶対期限と金額への同意、対になる登録・同意取引の重複しない手数料入力、署名・支出・送信の承認を要する。両取引の同時収録、選択枝での登録、再起動・再編時の復元を検査する。
5. **対象ごとの実効化と運転**。初回登録時に対象の明示genesis記録を照合する。追加のモデル採用には BaseCompatible、提案前に固定したMODEL_ADMISSION権限のroster、有効な世代の異なる3/4席のYES、発効条件、停止・廃止の有無を確認する。定足数・署名用途・原期限を維持し、無応答を票に数えない。4台で同じ選択点の採掘認可を照合し、通常Minerの資本配賦、producer担保・権限、実受理は別に確認する。QF1の保留は維持する。

## 読取専用検査

`e089bd4a3` の [観測](../../scripts/ops/testnet12_public_fence_observe.py)はモデル指定時の記録をv3とし、4台で親ヘッダーのhash・DAA・Blueを取得。子の前後2回の状態取得から得る親DAAと照合し、親rootは子ヘッダーに結び付ける。[事前検査](../../scripts/ops/testnet12_public_fence_preflight.py)の `--mad2` では保存した履歴件数と再集計の型も照合する。v1・v2の記録に親DAAの推定値を加えず、親での期限判定は `null` とする。現時点の診断が正常に完了しても発効・登録を認可せず終了1、資料不整合は終了2。

主担当のMac回帰は最初の42件で1件失敗。試験が集計と原票を同じ辞書で保持し、集計変更時に原票まで変更したため、先に4台不一致を検出した。保存済みJSONと同じく独立した辞書に直し、観測・事前検査・手数料の42件すべて成功、終了0。`mad139b.log` のSHA256は `5f97ec0e13281487a2a5cf21e01b46cfa0cc8803e4a62afc4f5d63fa9f5786a4`。旧版v2の親での期限判定は未確認のまま、v3の `mad2review34.json`（SHA256 `067e21a5e73a49adf32bbd0c84cb4d726d1bc87b0663e36712e773dd0811a563`）は親での期限経過を確認し、委員未登録のため終了1。将来の境界親・登録資格はいずれも未確定。

## 旧profileからの単独設定と承認できる時点

`49df254bc` の実装を静的に照合した。**単独設定を読む入口はある。保存資料だけで実際の発効入力を確定することはできない。** 出荷時には初回境界の指定がなく、今回も発効設定を作成していない。

| 時点 | 正規の入口と検査 | 別途確定すること |
|---|---|---|
| 発効前の準備 | [kaspad](../../kaspad/src/daemon.rs) と [CLI](../../misaka/apps/cli/src/wallet.rs) の `--override-params-file` は [Params::override_params](../../consensus/core/src/config/params.rs) を共用する。公開testnet-12、通常genesis、旧ファイルの `palw_common_duty` 全体を維持し、トップレベルの追加は `palw_mad2_first` 一つに限る。旧設定を別ファイルから暗黙に合成しない。 | 旧profile SHA256 `39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9` と対象版の一致。隔離devnet、drill salt、他の新規発効やネイティブパラメータ変更は今回の範囲外。 |
| 発効入力の照合 | [FirstEnrollmentV1::validate_against_params](../../consensus/core/src/palw_tb1/mad2_first.rs) が旧設定の3 ID・plan・期限・金額を照合する。既設境界の置換は不可。ネイティブ、年次カタログ、PALWの全発効点との衝突を検査し、Blue と A＋4,160 は u64 最大値未満とする。後で公開GC2を導入する場合も初回境界を正確な前身設定に含める。 | [config review-paid-profile](../../misaka/apps/cli/src/config.rs) はオフラインで設定を検証し、genesis、params、scheduleを返す。旧版の `consensus_identity_id()` はこの出力にもv3資料にもない。対象版のネイティブ処理で取得・照合が必要。`activeModelGovernance` は元の役務条件で、初回境界や新終端を確認する欄ではない。 |
| 境界を跨ぐ前 | [設定の識別](../../consensus/core/src/config/params/identity.rs)では、新設定でparamsとscheduleが変わり、正規化したidentityは同じ。書込DAAが A 未満のROLE記録には旧設定を使用する。発効前後のfork ID、旧DB再開、再編・IBDの一致を対象版で検査する。 | 実親の処理後のrootと8分類の履歴を選択状態から取得できる手段、その親を保ったまま具体値の承認・配備・発効を完了できる手順が必要。親を固定後、A 未満の別の子が選択されて実親が変わると跨げない。運転中の停止・再開や更新の可否も個別に判断し、親の差替えや遡及適用をしない。 |
| 境界を跨ぐ子とその後 | 合意は実親で `anchored` を検査し、子で境界行を記録する。[通常CLI](../../misaka/apps/cli/src/mad2_enrollment.rs) は選択ヘッダーに結び付いた**親**に境界行があるまで登録を保留する。従って境界を記録した子自身のヘッダーでは足りず、最短でもその子を親とした次の選択ヘッダーが必要。 | [有償操作の入口](../../misaka/apps/cli/src/paid_submission.rs) で同期、genesis・params・schedule、選択先端と親rootを再照合。CLIの `reviewDaa` は選択ヘッダーのDAAで、モデル観測の次回評価DAAとは異なる。役務終端までに登録できることを実際の収録時にも確認する。 |
| 登録前後 | 所有者同意を得る前の委員確認では `enrollmentEligibilityError`、`fundedGovernanceActive`、期限、genesis市場を読む。同意取引がなければ `marketAndAuthorityPreflightPassed` は成立しない。4席の確認後に個別同意・手数料支出を承認し、対の取引を検査してから送信を判断する。 | 境界のみで失効しても再発効できない。登録後は境界ID、登録ブロック、世代と鍵、原期限の復元、各モデルの実効性を確認。これらの確認を先取りして署名・資金操作・公開を行わない。 |

[単独設定の読取専用検査](../../scripts/ops/testnet12_mad2_first_preflight.py) は `--profile` に固定旧版、`--live` に保存済みv3を受け取る。任意の `--candidate` は既存の未署名ファイルを読むだけで、値を選定・作成・再出力しない。旧設定の厳密な保存、版、ネットワーク、plan、旧params・schedule、固定旧identityとの一致、親の各型、原期限と上限を検査する。先端の座標が一致しても、その処理後のroot、未登録履歴、実際に境界を跨ぐ親子、候補のネイティブ設定検査と全発効点は未確認とする。診断終了1、入力不整合は終了2。終了0で発効可能とする経路は設けていない。[回帰](../../scripts/ops/test_testnet12_mad2_first_preflight.py)は架空のgenesisと不完全な旧設定を使用する。

[旧公開版](testnet12-release-checks-1216.md) `2b67d21d6` に初回境界設定と `minimal-resident-state-v1` の入口はない。候補の [getPalwFenceSchedule](../../rpc/service/src/service.rs) には、選択先端の処理後の `nativePostStateRoot` を返す[読取処理](../../rpc/service/src/resident_observation.rs)がある。先端とimport epochが読取中に動けば再取得を要する。この応答にもMAD2履歴8分類はない。実親の全条件を発効前に確認するには、同一選択点の履歴を補う必要がある。

主担当の初回回帰 `fence-1235/check145.log` は8件中1件で試験用のファイル読取が公開原票の取得まで置換した。置換を仮入力の2パスに限定し、`check145b.log`（SHA256 `c86f3ac709257edea6b0ceff866946998b5807e569c1328898a9b01d528edcfc`）は8件成功、終了0。上記v3と固定旧版だけを読んだ `check145.json`（SHA256 `039e0753a0eb13faa73df89a19e9b2d8d1fbd8269fa8721f577541966196af89`）は終了1。候補なし、ネイティブの前身identityと発効点、実親の状態・履歴、親子の境界通過は未確認。発効と登録はいずれも未承認。

## SmolLM2 の登録前確認（12月17日 09:10 JST）

**対象モデルの TIR container は未紐付け。** [SmolLM2 用の運用手順](../../scripts/ops/smol_admission_carriers.py) の `check_binding` は委員登録に進む前にこの紐付けを要求する。この順序は当該手順に固有で、[初回境界の合意条件](../../consensus/core/src/palw_state_v2/mad2_first.rs) にモデル固有の要件を追加しない。

主担当が旧公開4台から09:10:22〜31に採取した `fence-1235/smol151.json`（SHA256 `a0203e83da19395194b243f3fa2131c6583489ad8b89fda53c29837545181592`、終了0）の4応答が一致。選択先端 `11e8ef41…` はDAA 31,197、Blue 127,744、仮想DAA 31,197。親DAA 31,196では旧任期の終端を経過し、8分類の履歴なし。次回評価31,198で指定7件の有効YESは全て `null`、採掘認可0件。

| 読取先 | 一致した項目と保留事項 |
|---|---|
| [mad2-admission](../../consensus/core/src/palw_user_status_v1.rs) | class `f7e45711…`、登録inventory root `d1d5fad6…`、active registrantの担保 `5e0d5f1b…:1` は原票と一致。`containerBinding=null` のため、期待container root `2a8a0644…` と一致する受理済みの紐付けはない。 |
| [getPalwProducerFacts](../../rpc/service/src/service.rs) | 指定担保は既知でPALWの拘束一覧に存在。登録公開鍵から[アドレス用ハッシュ](../../crypto/hashes/src/lib.rs)と[テストネットアドレス](../../crypto/addresses/src/bech32.rs)を再計算し、期待する登録者アドレスと一致。鍵の所持や署名の承認は未確認。 |
| getPalwAcceptanceReads | 手数料候補は `0004533d…:2` 6,081,608,351 sompi（DAA 14,267）と `00022210…:1` 243,264,334,061 sompi（DAA 7,742）。双方ともcoinbaseで、金額とscriptが原票に一致。各scriptは登録公開鍵からの再計算にも一致し、両入力ともPALW拘束一覧に見当たらない。同意取引用の別出力 `001f1b7c…:1` と区別する。 |

[観測](../../scripts/ops/testnet12_public_fence_observe.py)は従来のモデル指定に `--smol-binding` を追加した場合だけ、各 `views` の `modelAdmissions` に3項目を保存し、`smolBinding` に比較結果を残す。紐付け欄の欠測は `unobserved`、明示的なnullは `unbound`、既存rootは一致・不一致で `matching`・`conflicting` とする。登録者担保が欠測または異なる場合、指定担保の公開鍵から実際の登録者を推定しない。診断は同じ選択先端を挟んだ複数の読取であり、支出可能性や未予約を保証しない。従来のv3集計と発効判定には加えていない。

次は[通常CLIの登録確認](../../misaka/apps/cli/src/mad2_enrollment.rs)で同じ選択ヘッダーが確定する親の `bindingReview`、登録者、対象市場、手数料入力を照合する。未紐付けなら[登録者による紐付け](../../misaka/apps/cli/src/paid_submission/binding.rs)に先立ち、発効済みの受付条件、PALWART3 openingから復元するcontainer・inventory・プログラム・tokenizer、実鍵との一致を確認する。登録者の同意・署名、入力選定、成熟、アドレス索引、mempool、stake、予約台帳、手数料上限、支出・送信の承認は別に必要。選択枝で期待rootの受理を再確認し、既に一致すれば再送せず、不一致なら上書きしない。今回の観測では入力選定・予約・署名・送信を行っていない。

主担当の[観測回帰](../../scripts/ops/test_testnet12_public_fence_observe.py)は `public_fence_observe-153.log` 23件成功、旧identity固定と委員未成立理由の出力を含む `mad2_first_preflight-153.log` は10件成功、いずれも終了0。`smol151.json` を読んだ `first153.json` は終了1。発効設定なし、実親と境界の通過は未確認。

## 固定旧版の識別子の実測

09:07 JST、seat5の b6abeac4e の `misaka-dnsseeder` で、固定旧設定（SHA256 `39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9`）をネットワークから隔離し、`--network-id testnet-12 --override-params-file … --check-profile` を実行した。終了0、標準エラー0 B。DAA 31,195の4台が返したgenesis・params・scheduleと一致した。旧identityは `5de80e64b63572de0cbf1a09679034e3a1765166e8249d3a88f8e29891215bb5`。[バイナリ、入力、出力、照合結果](../evidence/palw/testnet12-fence-30835-rc1/ledger-1217.json)。

事前検査は形式が正しくてもこの値と違えば拒否する。委員・担保の診断理由も保存する。新設定のネイティブ検査、他の境界との衝突、署名前の同一選択点での各担保の未使用・原額・登録時点・凍結状態と市場の適格性は別途照合する。今回の資料は署名同意や発効入力に使えない。

## 4件の担保額と現存UTXO

09:16:04〜13 JST、[4台の照合と試験記録](../evidence/palw/testnet12-fence-30835-rc1/services-1217.json)。選択DAA 31,199、Blue 127,752、親31,198。委員未登録、採掘認可0/7。公開原票の席順0・5・7・6で、4件とも登録DAA 0、active、共通候補のoperatorと一致した。UTXOは各93,906,321,001,040 sompi、台帳の担保全額との差は順に100,000,000・0・0・0 sompi。差額を使用可能額とは扱わない。

`--smol-binding` を指定すると、役務元本との比較に加え、4件の `getPalwBondDetail` の登録DAA・状態・operator・担保額を照合する。旧版の [共通候補選定](../../consensus/core/src/palw_tb1/common_role.rs) は凍結中の担保を除外する。詳細RPC単独には凍結行・sinkがなく、前後の選択点と次ブロック時計を照合しても署名時の状態は保証できない。所有者の同意、独立性、利用枠と凍結状態の最終確認、実拘束は未確認。

Macの初回はテスト用RPCのインデント誤りで読込み不可、修正後26件成功。Linuxの初回は検査用ディレクトリの証跡ファイル不足。既存固定資料を補い、観測26件と事前検査10件成功。両OSの事前診断は終了1、出力SHA256一致。ae5f127e5のprofile指定時の紐付けと予算の照合はMac 36件成功。実際の登録・受理は未実証。

## 12月17日 09:30 JST　4台追跡

scripts/ops/testnet12_mad2_follow.py で旧版と単独の初回登録後継版を区別する。元のprofile、別に固定したネイティブの --check-profile 出力、後継時は差分とファイルSHA256も必要。読取前後の選択点・importEpoch、親状態から開いた境界・登録・世代、登録ブロックと現在の委員、7モデル別の認可・市場・資本を4台で比較する。ネイティブ検査の実行自体の証明、配備・署名の許可を出力しない。発効後の実台帳は未検証。

[観測と入力のハッシュ](../evidence/palw/testnet12-fence-30835-rc1/follow-1217.json)。旧版31,203、登録・現任・採掘認可なし。epoch 17の配賦なし、次回境界31,360。この値に発効権限はない。

## 12月17日 11:15 JST　初回登録に伴う同期用チェックポイントの再照合

[実機検査](testnet12-sessions-1216.md#t12-1217-1115)により、IBMは引数、中継は環境変数でDAA 21,645の同一hashを使用する。現行の中継は旧paramsを参照。通常更新では現行paramsに揃える。初回登録の後継profileではidentityを維持しつつparamsとscheduleが変わる。[起動時のparams](../../protocol/flows/src/flow_context.rs)と[IBDの確定条件](../../protocol/flows/src/ibd/flow.rs)を再照合し、承認済み後継profile導入時は両方のcheckpointのDAA・hashを保存しparamsを後継の値に合わせる。未照合なら導入を保留。チェックポイントの削除・緩和は行わない。

## 12月17日 11:40 JST　選択先端の履歴と事後照合

[先端の読取検査](../../scripts/ops/testnet12_mad2_tip.py)は通常profileの4台に --ports で接続する。旧版限定の --legacy-kernel-only は処理後rootをnullで保存する。通常モードでは同じ選択block、DAA、Blue、genesis、params、schedule、importEpochで、Kernel読取前後の minimal-resident-state-v1 の nativePostStateRoot が一致することを要求する。取得不能時に旧版へ切り替えない。[Kernelの頁検査](../../scripts/drills/testnet12_reopen.py)は仮想DAA、全行の順序・件数、aux rootを再計算して照合し、table 212から履歴8分類を数える。4台の選択点、取込世代、頁の内容と集計を照合する。

これらは複数RPCの観測であり、読取中に別の枝へ移って戻る可能性を排除できない。実親の選択と未登録条件は合意側で必ず再検査する。直後の選択子から復元した親状態との[実測比較](testnet12-sessions-1216.md#t12-1217-1140)は過去の点の確認に限る。通常更新、Aの指定、発効、登録は未実施。

Smol用補助の EnrollmentCli は旧RC1のSHA256に固定されている。新CLIのdigestはLinuxの固定ビルド完了後に実行物・埋込commitと照合する。初回登録の資金付けには通常CLIで受理済みのcontainer紐付けを確認する。正規の登録と担保同意の2取引は、承認済みの場合のみ [ローカルheartbeat](../../kaspad/src/palw_heartbeat_miner/local_mad2.rs)の MISAKA_HEARTBEAT_MAD2_PACKET で同一テンプレートに渡し、選択枝の同一ブロックで対の受理を確認する。汎用の個別送信経路には一括収録の保証がない。委員成立、各モデルのYES、採掘認可、資本有効化を別々に追跡する。

## 12月17日 11:58 JST　後継設定と起動引数の照合

[起動前検査](../../scripts/ops/testnet12_mad2_handoff.py)は通常版の配備後、別途固定された後継設定が存在する場合に使う。入力は対象unit、統合版のnode・dnsseeder・後継設定・独立に採取した --check-profile の標準出力・先端観測の各SHA256と観測ファイル。通常版の配置先で mad2-<SHA256>.json を読み、同じファイルでネイティブの設定検査を再実行する。先端観測は旧版モードを使わず、4台の同一選択点・取込世代・処理後root・履歴8分類ゼロを確認する。採取後に親が変わる可能性があるため、発効時は合意側の再検査が必要。

固定された通常起動スクリプトを再構成し、後継設定のパス・ハッシュ、IBMの引数、中継の環境変数をメモリ上で差し替える。DAA 21,645とブロックを保存し、後継paramsだけをチェックポイントに適用する。他の引数と3宣言は保存する。出力はプレビューのSHA256と診断項目に限定。起動ファイルの作成、サービス変更、発効や署名の承認は行わない。[模擬回帰と未検証範囲](testnet12-sessions-1216.md#t12-1217-1158)。

## 12月17日 12:22 JST　保存済み観測と稼働サービスの照合

28ebbeed0 で[先端検査](../../scripts/ops/testnet12_mad2_tip.py)に各peerの処理後root・Kernel・Court行数・履歴を残すよう変更した。11:58の手順に加え、[起動前検査](../../scripts/ops/testnet12_mad2_handoff.py)は通常版が稼働中の各ホストで実行する。対象unitの実行物・起動引数・チェックポイント・RPC待受を確認し、同じpeer IDと取込世代の観測を1件だけ特定する。4件の保存結果と集計を照合した上で、そのホストのJSON RPCから同じ選択点を再読し、処理後root・履歴・Kernelが一致し、読取前後で実プロセスが同一であることを要求する。古い集計だけの観測は使用しない。

4台の出力はunitとpeerの重複がなく、同じ入力・block・profile・発効点であることを確認する。サービスが交代した場合は観測し直す。先端の再取得は複数台にまたがる原子的な検査ではない。実際の選択親が変われば前提が崩れる。実親と未使用履歴の最終判定は発効時の合意処理で行う。Macの模擬回帰は46件成功。公開4台の統合版による実行、発効と登録は未実施。

## 12月17日 12:33 JST　4台の検査を一括照合

[一括照合](../../scripts/ops/testnet12_mad2_fleet.py)は保存済みの観測だけを読む。通常更新後の4台で [inspect_running](../../scripts/ops/testnet12_ordinary_launcher.py) の出力をunit名をキーとする1つのJSONにまとめる。先端観測と各台での起動前検査を挟み、再び4台で同じ観測を行う。前後のJSONを --before と --after、各台の起動前検査の出力4ファイルを --previews に渡す。--original に固定元設定、--profile に後継設定、--native にそのネイティブ検査結果、--tip に4台の先端観測を指定し、node・seeder・profile・native・tip の各 --*-sha256 は独立に固定したものを指定する。

4台のunit・peer・取込世代・稼働プロセスの対応、RPC待受、先端の処理後root、各台の履歴と集計、発効点、構成とバイナリを突合する。各ホストの起動内容はポートが異なる。起動スクリプトのプレビューのハッシュやプロセス世代が重複しても拒否する。保存記録の発行元と鮮度は保証しない。発効や配備の許可は出さない。

Macでの初回一括回帰は50件中48件成功。2台の模擬起動設定に台別の待受がなくプレビューが重複し、正常系の2件が失敗した。各台のJSON・Borsh待受を設定後50件成功、終了0。fleet211のmac.log SHA256は `bcadaa78b96d287a8d9390fa36355ea76b8c672c2a4fb876bc75329b4857284a`。Linuxは回帰ビルドの空きメモリを優先して待機。実機の通常更新後の一括照合は未実施。

## 12月18日 02:47 JST　通常版配備後の担保・手数料候補の再確認

[公開4台の同一選択点での観測](../evidence/palw/testnet12-fence-30835-rc1/mad2-observation-31588.json)。7ad4e4638、選択DAA 31,588。4件の異なる候補outpointとoperatorが、共通候補一覧・担保照会で一致。active、登録DAA 0で各20,165,333,013 sompi以上。4席の必要額は80,661,332,052 sompi。異なるoperatorから独立所有を推定しない。凍結の有無、拘束可能な残高、所有者の同意、最終適格性は未確定。

登録用2候補と同意用1候補について、4台の出力・アドレス索引・スクリプト・成熟・mempool・拘束を照合。全索引の遠隔転送中に選択点が移動し初回を中止。各台のloopbackで既存のread_peerとspendableを実行し、候補行をMacで既存のreviewに渡した。02:46の単独成功後、02:47に担保との同一ブロックを再確認。署名・選択・予約・送信はしていない。

SmolLM2-1.7Bのinventory・登録担保は一致、containerは4台すべてunbound。初回登録期限超過、採掘認可0/7。登録者の権限とモデル資料を確認し、公開操作前に最新の親で再検査する。この観測値を将来の発効入力には使わない。

<a id="service291"></a>
## 12月18日 08:37 JST　4席の公開鍵と担保の照合

[第3回の事前確認](../evidence/palw/testnet12-fence-30835-rc1/service-comparison-291.json)。公開3台、通常版7ad4e4638。DAA 31,711の親で子が確定する担保台帳と、31,715の共通候補・役務元本・担保詳細・仮想UTXOを比較した。選択点の異なる2回の観測を同一時点の資金検査に使わない。

4席は登録DAA 0、active、各operatorは前回と一致し互いに異なる。所有者の公開鍵4本と投票・停止・再開の公開鍵12本は全て異なった。出力0で前日から観測していた1億sompiの差は、前の選択点の累積減額と一致。4席ともUTXOは現在の担保全額以上。差額を使用可能額に含めない。同意取引の手数料候補は金額、script、先行DAAが一致。独立した所有者の確認、同意、発効後の利用可能枠、実際の支出可否は未確定。署名・予約・送信なし。

[再照合](../../scripts/ops/testnet12_service_comparison.py)にregistrant291のviews1797549852360463000.json、route.json.gz、seats.jsonを渡す。旧発効DAAは固定原票を読み込む際の識別のみに使用。operator、active、担保額、登録DAA、出力額、peer、候補ダイジェストの7種類の変更を拒否。

### 12月18日　登録と担保同意の受理、再編時の確認

- 4台復帰と独立境界の承認・発効、手数料支払権限、4所有者の同意などを揃えてから、登録と同意を同じ[heartbeatの登録経路](../../kaspad/src/palw_heartbeat_miner/local_mad2.rs#L120)で扱う。汎用の逐次送信では2件の同時収録を保証できない。旧1.7B用手数料の予約や署名は135Mの権限を示さない。
- [第5回の照合](testnet12-palw-sessions-1218.md#receipt292)で4台の history.pair と保存行、現在の委員、モデル別市場・採掘認可を確認する。承認済みの記録にある両取引IDと手数料入力にも別途照合する。登録だけでモデル承認を推定しない。
- [送信済みの子](../../kaspad/src/palw_heartbeat_miner/local_mad2.rs#L640)がUTXO-validまたはpendingの間は再試行が抑止される。再編で旧子が側枝に残り、元の親に戻った場合に未登録のまま抑止される可能性がある。実際の発生は未確認。送信済みの印を消したり再署名したりせず、元の記録を保存し、選択親・受理ID・期限・担保・両入力・予約を再照合する。再起動と再編の実証は残件。

### 初回登録後の所有者・拘束検査　12月18日 09:17 JST

[実行中の4台検査](../../scripts/ops/testnet12_mad2_running.py)は事前に固定した後継profileのSHA256を照合し、その実体から境界IDを復元する。単独の[追跡ツール](../../scripts/ops/testnet12_mad2_follow.py)では --owner-stage-id に承認時の境界IDを渡す。指定のない単独診断では所有者署名の独立検査を実施済みとしない。署名照合にはML-DSA-87対応のcryptographyを使用する。

登録ブロックの指定でその選択親のbonds全行を読み、初期設定の4組と照合。登録直後の選択子の指定で登録後の開示・委員・4席・活動・解放予定を取得する。登録と担保同意の2件が共に受理され、ownerSignaturesIndependentlyVerifiedがtrueで、原資行・用途別の参照・4件の独立した拘束・保有残高が一致することを確認する。登録時の履歴が読めるうちに検査する。過去の資金適格性を再現する際は当時のmerge-set差分を含むUTXOも必要。現在の残高で代用しない。詳細は[実測と隔離試験](testnet12-palw-sessions-1218.md#consent295)を参照。

### 4台の停止直前に再照合する項目

[停止直前の検査](../../scripts/ops/testnet12_mad2_stop_guard.py)は独立接続で行う。12月19日 00:28 JSTに inspect だけで公開3台のプロセス、RPC所有者、選択ブロック、仮想DAAと親集合を照合。選択DAA 32,073で一致、事前接続後の照会は670・921・752 ms。停止は未実施。単体5件成功。実停止には停止前に保全した ordinary_after 各機のハッシュと最終観測点を使用し、4台の一致を再確認してから各接続に一度だけ停止を指示する。応答後5秒以内に再照合できない機器では停止しない。これは運用上の時間制限であり、合意期限や親の維持を保証しない。各機の停止は原子的ではない。結果不明時は再送せず、各機の状態を再調査する。

[4台の停止制御](../../scripts/ops/testnet12_mad2_stop_fleet.py)は事前接続 connect と照合 run の両方が既定で検査のみ。実停止では mode="stop" と stop=True を指定する。各機で再読取したプロセスと選択枝を保存済みの観測に照合し、全応答を管理端末に保存してから停止を指示する。1台でも停止結果が不明なら incomplete.json と現地を調査する。全台の正常停止時だけ complete.json の内容を cold_fleet.prepare の stops に渡す。保存した各機の bootSha256、stoppedSince が停止応答と一致しない場合は隔離読取へ進めない。4台の模擬試験で照合欠落、親変更、プロセス変更、検査のみ、部分停止、全台停止を確認。実停止は未実施。

### 停止指示後の応答欠落

[停止後の再照会](../../scripts/ops/testnet12_mad2_stop_fleet.py)の inspect_after_stop は読取専用。停止前に保全した運用コミット、4機の接続、空の専用記録先、checked.json の内容、確認済みの各機の停止応答、切替記録の receipt を指定する。[機器ごとの判定](../../scripts/ops/testnet12_mad2_stop_reconcile.py)ではOSの起動識別子、サービス開始時刻、通常版設定と実行ファイル、稼働中ならRPC所有者、停止中ならDBのロックと正常停止を確認する。すでに起動設定の反映が始まった機器はこの経路で扱わない。

- running は停止前と同じ稼働世代。停止を自動再送しない。
- stopped は停止応答と停止時刻が一致した機器。stoppedWithoutReply は正常停止を観測したが元の応答を確認できない機器。後者を停止応答が揃ったものとして扱わない。
- 4台の停止が確認できない場合は設定反映を中断する。個別の記録と現在の状態、他の3台の状態を調べ、旧版で再開する場合は設定変更やDB移行が始まっていないことを確認する。再起動後はピアとRPCの対応を取り直し、元の切替記録を流用しない。

12月19日 00:52〜00:53 JST、DAA 32,082で4台の検査のみを実施。事前接続26.243秒、照合1.350秒。別接続の再照会でも4台が同じ起動世代で稼働。停止・再起動なし。停止制御と再照会の単体15件合格。実際の部分停止からの復帰は未実証。

### 再起動後の監視引き継ぎ（12月19日）

起動ごとにピアIDが変わる。停止直前の ordinary_after と4台の起動スクリプト・配布物のハッシュを保存する。
再起動後、認証済みの各ホストから Transport.services("inspect") を取得し、unit別に
running.successor_peers(ordinary_after, observed, launchers, release) で新しい接続先を固定する。
running.collect に preconnected=True と restart_observations=observed を渡し、再観測と照合する。
watch_probe.check の restart には ordinary=ordinary_after、launchers、release の3項目を渡す。
旧監視設定は停止直前のピアに照合し、新設定を4台の観測に照合する。監視一致は投票や署名を意味しない。
対象回帰 watch_handoff、recheck、bundle、handoff、transport は39件成功。公開切替後の実測は未完了。

### 反映後・起動前の再照合（12月19日）

install_fleet.run の apply=True が4台とも成功したら、その戻り値を installed に渡す。apply=False、新規の記録先を使い、同じ運用コミット・計画・保存場所で読み取り検査する。全台の計画と反映結果、実効設定、起動ファイル・上書き設定の内容と権限、停止世代、保存したDBと役務の組を確認する。4件とも rechecked=True、started=False が必要。部分反映・応答不明の場合は再送せず個別調査する。検査だけでは起動しない。

[起動制御](../../scripts/ops/testnet12_mad2_start_fleet.py)の run は全台の反映済み結果を installed として受け、上記再照合を内包する。既定は再照合のみ。起動する場合に限り start=True とし、4台の検査成立後に各台の停止世代、実効設定、実行物、初回設定を再確認して起動を一度要求する。起動応答はプロセスの確認まで。RPCの応答と親、発効、登録は別途照合する。途中失敗時は応答済みの各記録と incomplete.json を保存し、自動再送しない。ローカル模擬試験のみ実施。

### 初回検査での実行物照合（12月19日 01:21 JST）

32,092の初回候補はHost95で旧分類 moved により拒否。個別の原因は未確定。4台の旧版の稼働と、未発効の同一設定を確認し、この試行を破棄した。停止・起動先の変更なし。
Host95で実行物を毎回開き直しSHA256と埋め込みコミットを確認。旧版2ファイルは直列1.847・1.706秒、並列0.941・0.941秒。RC3の3ファイルは直列1.978・1.803秒、並列1.041・1.024秒。測定順はそれぞれ直列、並列、並列、直列。別ファイルの読取りを並列化し、検査回数と前後の照合を維持した。機器全体の検査時間は別途実測する。

[再起動後の読取接続](../../scripts/ops/testnet12_mad2_restart_reader.py)は、事前に照合した4台のunit別接続、停止前の運用コミットと保管先、独立に保存したreceiptのハッシュ、配布物のハッシュ、対象7モデルを指定する。connectの戻り値のstageとobserveで確認する。各回のobserveは新たに4台のサービスとRPCを照合し、途中でサービスが替われば中断する。登録前の検査に使用し、登録済みの委員・投票には別の読取経路を使用する。
