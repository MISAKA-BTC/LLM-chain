# Mac Studio RDC 統合後の残作業

2026-12-10 JST。対象は既存の隔離4ノードDevnet。固定native候補は `a243b386b100a4d3d029e5e0b0182f351bcaacff`。運転中の既存P2候補は `a614342e3e1f9f6b894407ab6ae8c76de5f4040a`。ローカル統合ブランチ `codex/rdc-resident-setup-integration` で継続する。

## 完了した検証

集約511原本のSHA-256は全件一致。Rust候補39件は20件が吸収済み、19件が後続の統合実装・強化修正へ置換済み。原本を保存した。

固定a243の型検査、9対象test compilation、Node/CLIビルドが成功した。実回帰は一意1,571件中1,557 passed /5 failed /9 ignored。前候補の14失敗をfixtureの正規化で解消し、新規失敗はない。公開設定の既知5失敗を保持し、公開合格にはしていない。実CLIの所有者拒否12ケースはPASS。candidate、full commit、binary SHA、失敗名とログは [native検証結果](RDC_NATIVE_QUALIFICATION_20261210.ja.md) を参照。

## 残りの順序と実証条件

| 順序 | 残作業 | 現在の証跡と完了条件 |
| --- | --- | --- |
| 1 | 既存P2で正しい所有者の登録を通常受理する | 元3childrenのread-only recoveryとGen5 calendarを4台照合済み。初回floatは1回送信して4台pending。実RPCの項目名不一致でpacer reviewが停止したため、新helperで同じ取引の通常受理を確認する。旧登録の責任・期限を保ち、420Pの正規置換を進める。 |
| 2 | 期限内に後続の手数料原資と役務を成立させる | ROLE準備blue5750、releaseDAA2957を実calendarから確認。初回float/retirement後、blue5690未満でcohort6用61実UTXOを準備し、別treasury操作を挟まず4台unspentまで確認する。残り登録、ROLE/KEY06/HCR、正規後続世代へ接続する。 |
| 3 | 同一Claimと後続確認Workを成立させる | 元モデル・targetによる自然当選、実Original、G14、Final、PALW受賞、元Ticket、GC2、異なるEXECアンカーと必要確認Workを同一選択枝で4台照合する。新たなClaimの実成立はまだ未確認。 |
| 4 | 同一ClaimのMOE3決済・POSITION配分を確認する | 成熟・Court条件を満たし、元原資UTXO、実支払とPOSITION増分、reserve、責任Bond、一回発行/二重消費拒否を4台で照合する。未実施。 |
| 5 | 新Minimalの通常lease/canonical setupを実証する | reader、native clock key、通常controllerのimport経路を統合済み。69件のオフライン検証と独立review、実checkoutからのimport照合が成功。実descriptor/adoption、有限authority、install、正規packetから準備し、同じ4台で通常受理、期限切れ、古い親の拒否を確認する。既存P2の決済を先行する。 |
| 6 | 新Minimalの無人循環と実独立性を確認する | 利用者が全4ノード/Miner/Panel鍵を1人で管理すると明示。実control mappingをこの事実に合わせる。startup/lease/setupと独立候補成立をそれぞれ判定し、元独立性条件を満たさない1管理者構成を独立4者としない。実Job・後継役務・決済・実再投入・restartをまたぐ連続運転は未実証。 |

Node、CLI、reader、controllerのソース統合・単体検証を、正規登録・実決済の完了に読み替えない。旧DB、鍵、署名journal、元契約とfailure記録を保持する。公開T12への配備・Fence発効・pre pushはこの隔離作業の範囲外。
