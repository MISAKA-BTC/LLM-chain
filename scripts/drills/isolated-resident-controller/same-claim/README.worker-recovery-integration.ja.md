# 既存 P2 の native read retry・部分実行回復・checkpoint 照合

取り込み元と実証跡は `WORKER_RECOVERY_SOURCE_PROVENANCE_20261210.json` に固定した。これは既存 Mac の証跡ディレクトリにある helper の原本を、その SHA のまま保存したソース集約である。固定パス・依存原本・実際の receipt が必要で、別環境へ単独コピーして実行する用途ではない。

`pace_to_native_read_retry_v1.py` は native の一時的な root store read 競合だけを有限回再照会する。取引の再署名・再送、pacing 全体や採掘済み child の再実行はしない。v8 worker と replacement batch はその read adapter を固定する。

`recover_same_claim_worker_edge_v1.py` は実際の1 childを保存済み証跡から検証し、残りの確認 child だけを通常の Node で実行した。64件と独立64件の検証後、元の round0 は合計3 childで回復・受理済みである。この回復を再実行しない。元の HELD_INCOMPLETE は保存している。

`ordinary_fee_coordinator_v2.py` は paced checkpoint の9項目と runtime checkpoint の同じ9項目を一致させ、runtimeだけの parentStateRoot は元P2の native producer が定義する PALW commitment とも照合する。任意の項目を無視する比較ではない。66件と独立66件を通過し、round0の受理確認も成功した。新Minimalの異なるstate-root定義へ流用しない。

その後のfee準備は4プールと6葉の受理後、blue5604で未署名の境界に停止した。v2の1取引ずつの選択では、残り55葉と置換22操作が元のblue5750期限に収まらない。この記録はfee準備完了、同一Claim決済、POSITION配分、第三者独立性の証明を示さない。バッチ処理の後継修正は別の原本・検証・実測で扱う。

今回のGit取り込みで鍵・DB・契約・ノードを変更せず、公開更新も行っていない。
