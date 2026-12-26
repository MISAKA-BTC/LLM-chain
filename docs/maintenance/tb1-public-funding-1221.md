# Testnet12のTB1役務費と継続委任

**判定（`16ca53a05c` の静的監査）**　公開v3には有効な有限委任の範囲で役務を払い、後継を開始する通常経路がある。公開の初回復旧は署名保留。既存の4席に必要な委任・未消費入力が実在するかは未確認。隔離v4の成功から公開の継続権限や共同支払の一意性は導けない。

## 既存経路と境界

行番号は上記版。以下で [委任定義](../../misaka/palw/remote/src/tb1_exposure/resident_authority/) を R、[Holder実装](../../kaspad/src/palw_tb1_holder/successor_exchange/) を H とする。

| 判定対象 | 公開Testnet12 | 隔離devnet-1 | 根拠 |
|---|---|---|---|
| 役務 | 所有者とworkerが署名したv3。正規の初回assignment・authorityから選択枝をたどり、担当席、鍵、曝露、原期限、残り世代・件数を検査 | v4はprivate機能、専用genesisと有効な世代規則が必要 | R `duty_keys.rs` 42–99、118–137。H `duty_keys.rs` 61–101、220–254、336–422 |
| 支払い | `common-fees.json` の `ordinary-policy`、`resident-role-publication-v1.packet`、assignment欄は**役務委任ID**。支払者署名の有限operation policyが同じfee planを拘束 | `isolated-role-split-v4.packet` は専用1行。継続委任を付ける場合は同一支払者、親の期限・残額内、最初の予約より前に固定 | R `legacy.rs` 78–135、305–335。H `funding.rs` 135–171、208–214、1024–1051、`funding/autonomy_policy/continuation.rs` 33–51 |
| 原資 | 明示UTXOと、別途許可された選択枝上の確定自己釣銭。通常公開ではGC2専用の役務収入を算入できない。入力を複数用意しても用途別保護は働かない | 継続委任付きは席別・共同・後継の3用途に分離。16出力なら8・6・2。釣銭も元入力に帰属 | H `funding/autonomy_policy.rs` 224–235、308–394、`funding/change.rs` 182–239、`funding/reservation_limits.rs` 8–18、151–179、212–245 |
| 共同処理 | 共同ReadyやROLE凍結で複数席が同一案件の支払いを作り得る。各支払者の排他予約だけでは席をまたぐ重複を防げない | 継続委任付きは世代と工程で担当を固定。旧有限v4の選択規則は別 | H `funding/role.rs` 53–89、266–299、`funding/role/joint_payer.rs` 13–56 |

**有限運転の判定**　H `funding/role.rs` 128–193、250–365 は選出後のKEY02、現役席のVSS・Ready・公開、認証済み後継席の開始を処理する。前任3/4認証・後継4鍵と元窓の検査は残る。KEY02の見積は両版にあるが、所有者署名前に支払入力を永続固定する `pin_role_input` は継続委任時のみ。両版とも支払署名前に予約する。署名意図・原本・送信履歴・累計枠を復元し、再編で支払いだけが残れば役務の受理を別途確認する。

## 公開前の判断

1. **現行資格の照合**　全候補について適用版のgenesis・params・schedule、担当鍵、署名済みの期間・上限、保管・通信と実UTXOを同じ選択点で確認する。初回復旧・4鍵登録・担保・他席と入力を重複させない。旧params等に拘束された委任を新Fenceへ読み替えない。[公開審査](../../scripts/ops/testnet12_tb1_holder_authority.py) 75–116 の対象版は第7期限を368 DAA間隔で検査する。実費・残高や316案の採択を示す検査ではない。
2. **公開向け継続契約**　R `legacy/continuation.rs` 33–65 は公開genesisを拒否し、H `funding.rs` 1030–1034 はv3で分割指定を拒否する。全候補の事前授権、共同支払の一本化、後継枠保護、累計枠継承は[ADR-0006](../adr/0006-threshold-randomness-and-custody.md) 115–119 で設計採択・未発効。公開用の署名対象、担当順、入力分離、上限・取消を明示して実装・検証し、本人の授権を得る。隔離の配分値を公開既定にしない。[RFC-0006 §9.4](../rfc/0006-tb1-randomness-and-release.md#continuous-handover) 428–444 に従い、新契約の発効前に未採用支払が再受理不能となる合意条件と安全な解放手順を版に固定する。失期やプール消失だけでは解放しない。
3. **初回復旧の別条件**　RFC-0006 391–402、[RFC-0020](../rfc/0020-devnet-release-and-migration.md#tb1-recovery-tests) 1004–1018、[ADR-0020](../adr/0020-devnet-activation-and-document-governance.md) 123–125 に従い、公開G1識別子・日程・署名条件と発効点を確定する。実履歴の全シフト・予約競合、隔離6世代と第7準備、再起動・再編・復元・IBD、二重払い防止、4席の自動設定・費用委任・保管を照合する。ローカルの資金管理だけを理由に合意変更を要するとは判定しない。

## 公開v3の運転開始前の入力照合

[4席審査](../../scripts/ops/testnet12_tb1_holder_authority.py) に `--funding-ports P0 P1 P2 P3` を渡すと、4本のローカルRPCトンネルを既存の固定peer順で読む。初回復旧とKEY02の5入力は [initial_review](../../scripts/ops/testnet12_tb1_initial_review.py) を使う。ここで追加した検査の対象は各席の継続役務用の明示入力。事前に署名済み文書をCLIで照合し、初回5入力・同意手数料・担保・他席との重複を排除する。各ノードで支払者のアドレス索引、台帳の金額・宛先・成熟、ステーク、PALW拘束、送信待ちを照合し、全取得後に同じpeer、import世代、選択点と仮想親集合を再確認する。

`selectedFunding.selectedSourcesVerified` は観測時の原資だけを示す。手数料の見積充足、既存の署名・予約、分離保管先の後継署名、資料保存、署名許可は独立して確認する。再起動時は消費済み入力を新たな入力に差し替えず、元取引、釣銭、予約journalを正規Holderで照合する。設定・鍵の配置に不足がある場合と分離保管先の運転が未解決の場合、完全審査は終了コード2。読取専用の `--inventory-only` では全席の不足を一覧にする。
