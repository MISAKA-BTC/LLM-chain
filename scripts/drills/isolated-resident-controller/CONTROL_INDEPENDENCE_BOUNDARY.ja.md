# 4台の運転証跡と役割の実管理独立性

ユーザーから、same-fourのnode / clock / signing / fundingは同一担当であり、Miner / G14 / GateCの実管理者と同一支配設定がなく、独立性は未確認との回答があった。

このcontrollerの4RPC / 4PID / 異なるpeer ID / exact鍵bindingの検査は、同じ4台を正しいbinaryとclockで運転している証跡である。Miner / G14 / GateCの実管理独立性を証明するものではない。4鍵や4packetを用意するだけで独立性成功にしない。

役割ごとの実管理者、native owner/key identity、同一支配設定との対応は、actual mappingとnative policyの双方で確認する。未確認の関係を別管理者や独立groupとして埋めない。実運用担当が同じという情報だけで役割所有者の全関係を勝手に補完することもしない。

setup / installation / full-ready readerは必要なnative＋actual mapping gateを保持する。routingやfinite clockの成功だけでこのgateを通過したことにはしない。canonical opening、BFT YES、admitted model、世代越えJob/採掘/確認Workの受理についても、実native証跡と適用scopeの確認が必要である。

candidate manifestのpure-tests PASSはcontroller境界のsynthetic検査であり、actual role independence、native runtime、世代越え採掘・確認Workの成功を表さない。実ノード・時計・鍵・fundingの操作は引き続き統合rootのsole ownershipで行う。
