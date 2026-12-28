# Testnet12.1の後継認証前に確認すること

公開Testnet12の報告は `134d2ae407:docs/maintenance/t12-final-t13-handover-1228.md`。初代EXEC・PANELの不成立と、DAA 36,506で成立したROLEの後継鍵不足は別の事象。36,536未満に受理されたのは席2だけで、他席の署名・送信状況は不明。Testnet12専用の失効例外と発効値を新規Genesisに持ち込まない。

## 既存経路を維持する範囲

- [RFC-0006の候補同意](../rfc/0006-tb1-randomness-and-release.md#role-candidate-intent)で所有者、運転者、担保、署名と通信3用途を拘束する。[費用予約](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role/enrollment.rs)でJOINと当選後のKEYを別の入力に割り当てる。当選後の署名を事前同意で代用できない。
- 同一保管者の[待機系](../rfc/0006-tb1-randomness-and-release.md#same-holder-standby)と、当選後に署名した[支払済み登録原本の中継](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/key_relay.rs)を区別する。誤った担保、別日程、他の支払原資、署名状態不明、全保管先の喪失は再署名の根拠にならない。
- [認証](../../consensus/core/src/palw_tb1/common_role/handover/authorization.rs)には選出4席全ての鍵と前任3席の有効な票を要求する。[開始原本](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/startup.rs)は認証後だけ使用できる。未認証なら既存債務、原期限、保管責任を維持し、代署、再抽選、期限延長、新しい後継の起動をしない。

## 実効条件と観測点

1. [起動診断](../../kaspad/src/daemon/startup/readiness.rs)の `Launch Handover` は一般ノードにも候補同意・役務費制限・鍵収録保護を別々に表示する。選択先端が未確定又は同期の切替中なら設定済みの機能も判定待ち。Configured はそのDAAで機能が有効という意味に限る。役務ノードの `ROLE profile` は仮想DAAでの機能設定を記録し、発効境界の通過と巻戻しで更新する。候補の適用契約は選択台帳で別に確認する。JOIN予約時のログで各担当の公開識別子、通信用途、費用、申請締切Blue・DAA、委任期限、保管方式を確認する。鍵保管先や署名原本をRPCに載せない。独立保管先での受領は別に確認する。
2. `tb1-committee` の [currentGeneration](../../rpc/service/src/tb1_committee/generation/observation.rs) で `roleProtection` と `successor.keyRegistration` を記録する。契約の発効、実際の候補同意と鍵拘束、現在の収録保護、ローカルでの費用確保は別の条件。公開側から未観測の費用は Unknown。応募期限と認証期限を混同しない。後者はROLE期限と前任役務期限の早い方で、そのDAAから新規認証不可。既に成立した認証の開始窓は元の契約に従う。
3. 受理は4席ごとの鍵、担保、運転者、鍵拘束、選択ブロック・Blueで照合する。片方だけの復元や矛盾では選択状態の判定を保留し、署名者・別置き所有者・中継者も新規処理を止める。NotSelected は未署名の意味を持たない。OwnerUnsigned、SigningStarted、SignedOriginal、LocalSubmissionAccepted は別のローカル事実。送信受付は伝播や選択受理を保証しない。署名開始後の原本不明は停止。前任の原票保存と、実際に採択された証明の3席も区別する。
4. `selectedIntake` の Protected は選択位置2〜5に残る専用機会を当該位置込みで数える。Exhausted は未登録席を残して位置5を過ぎた状態。収録の保証も期限延長もない。NoActiveHold を空きの証明に使わない。再編で同じ当選結果の受理位置が外れた場合は `departures` で前後を照合する。異なる選出結果、履歴不足を離脱と数えない。

## 同一会期での実証

[46行のD11比較](../devnet/network-parity.md#testnet121)の索引に `handover` を追加する。各JSONをD11の台帳に相対パスとSHA256で固定し、全てに session、commit、genesis、params、schedule、binarySha256 を含める。Devnet照合記録と一致させる。子索引は `kind=tb1HandoverV1` で observations の各値と final が記録の相対パス。各障害の記録に scenario、failureObserved と、同じ選出結果について異なる先端で取得した before、after の委員会RPCを保存する。失効する分岐は同じ会期内の隔離した履歴で追跡し、無人継続用の履歴に合算しない。

| 記録 | 対応 | 確認内容 |
|---|---|---|
| oneKey・threeKeys | A09・A10・A12・B07 | 1/4と3/4の両方で旧債務と証拠を保持し、未認証のまま失効。新規開始0件 |
| signedRelay | B04・B08 | 所有者停止後に独立保管した同一署名取引を再検査し期限内に1回受理。原本の一致、署名回数、支払の一意性 |
| startReplica | A13・B07・B08 | 認証後に1保管先を停止。残存原本で通常・復旧いずれか一度の開始。再起動・再編・IBDで同一の開始を確認 |
| congestion | A12・B04 | 最後の1席の収録枠不足を原期限前に確認。テンプレートと受信検証の予約が一致し、期限後は拒否 |
| final | A04・A05 | 同一有償ClaimのG14完全再実行と4台以上の同一Final。A05の全8台照合を別途行う |

[照合処理](../../scripts/drills/devnet_tb1_handover.py)と[入力例](../../scripts/drills/tests/test_devnet_tb1_handover.py)を参照する。記録間の整合性と原本照合は別判定。障害注入の実施、ノードの独立性、送信内容と原本バイトの一致、実支出、履歴復元は生の証跡を確認する。合成例や加速時計の会期では合格を付けない。

## 復元した候補同意と受理記録の再照合

同意必須の当選結果では[選出時の候補同意](../../consensus/core/src/palw_tb1/common_role/intent.rs)から当選順に各席の署名・通信3用途の拘束値を再計算し、保存済みの4席と照合する。候補一覧の順と当選順は異なる。失効した同意、欠落、席の入替え、異なる鍵の場合は以前の逐次登録に切り替えず、同じ枝の資料を再取得する。欠けた保存行をローカルで再生成しない。[当選者の通常処理](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys.rs)、別置き所有者、中継、[前任票作成前](../../consensus/src/consensus/mod.rs)、受任後の通信準備と委員会表示で使用する。既存契約の受理規則・署名対象・期限は変更しない。

D11の各席は異なる operator と bond（transactionId と index）を記録する。signedRelay の selectedReceipt には選択ブロックで確認した assignment、seat、block、transactionId を記録する。中継取引、席別の受理ブロック、登録内容の拘束値と突合する。startReplica は同じ認証の authority、前任3席、各鍵の受理ブロック・Blue・拘束値が前後で不変であることを確認する。未観測の値を推定で補わない。

## 1回の選出を席別に追跡する

委員会RPCの本文を観測順に保存し、次のように[読取専用の時系列表示](../../scripts/drills/devnet_tb1_timeline.py)を実行する。再編でDAAが下がった場合も並べ替えない。

```sh
python3 -B scripts/drills/devnet_tb1_timeline.py before.json after.json --holder-log holder.log
```

同じ選出の異なる観測を比較する。各席の selected に受理点、departedAt に以前の受理点が外れた観測先端、selectedNow に現在の受理状態を表示する。履歴欠落や異なる選出を離脱と判定しない。省略可能な平文ログは assignment と seat だけで抽出する。同一の選出ブロックや選択枝に属する証明にはならない。originalObserved と submissionObserved の false は未観測を表す。ログがなくても署名済み原本が存在する可能性がある。複数ホストの記録順から時間順を推定しない。署名・再送の可否やD11合格の自動判定には使わない。
