# 画面の要素の洗い出し: Logic 2・DSView・PicoScope 7 と並べる（2026-12-01 調べ）

本番の GUI の設計に渡す材料。3 つの道具の**利用者が当然あると思う機能と画面の要素**を並べ、各道具がどうしているか、WireSkein の
試作が今どこまで持っているかを比べる。

- **写さない:** 各社の見た目・名前（機能の商標名を含む）・アイコン・配置は写さない。ここでは「何ができるか」だけを書く。WireSkein の
  画面では、WireSkein の言葉と並びで作り直す。
- **調べた版:** Logic 2 は 2.4.4x（2025-12〜2026、Logic MSO 対応後）、DSView は v1.3.2（2024-04。GitHub の動きは 2024-11 で止まって
  いる）、PicoScope 7 は 7.1.50（2025-04）〜7.2（2025-12）。触って確かめたものではなく、各社の文書・リリースノート・フォーラムから。
- **凡例:** ◎ ある・よくできている / ○ ある（一部・弱い） / × ない / ? 文書で確かめられない。
  試作は **E**＝egui（proto/gui）、**W**＝web（proto/gui-web、Solid＋dockview＋WebGPU、Tauri 包みを含む）、**I**＝iced（proto/gui-iced）、
  **M**＝Makepad（proto/gui-makepad、参考）。「全」は 4 つとも。
- **優先:** must（3 つの道具の利用者にとって中心。ないと乗り換えない）/ should（多くの人が使う。早めに）/ could（一部の人・後で）。
  **★** は 3 つとも弱い・ない所で、WireSkein が越えられる所。
- WireSkein は今の所ロジアナ（デジタル）が主で、アナログは要約の帯の表示まで。オシロ寄りの要素（§5.2）は「機材がアナログを持ったとき
  に要るもの」として優先を下げて付けた（拡張点は最初から残す: 消さない・後で足せる形に）。

## 1. 出発点: 今までに書いたこと（bench/notes/2026-11-25-gui-study.ja.md §1〜§2 の要約）

出典: bench/notes/2026-11-25-gui-study.ja.md §1〜§2。

- **Logic 2 の良い所（最低ここまで）:** 開いてすぐ動く波形、なめらかな拡大・移動、デジタルとアナログを同じ時間軸に、解析を足すと
  波形の上の注釈と右の表が連動、マウスを載せた所の幅・周期・周波数、区間の統計、タイミングマーカー、解析結果の検索、トリガ、
  取りながら見る、Python の上の段の解析（HLA）と測定の拡張・マーケット、自動化の API、ダーク / ライト。
- **越えられそうな所:** 設定なしで読む（バスと役割の自動推定と確からしさ）、汚れた線に強い・読めなかった所を見せる、試験（verify・run）
  と繋がる、大きな記録・長い流し取り（要約の層・分割読み）、開いた機材と各社の記録、ネイティブの軽さ、上の段（UART の行・Modbus・
  SCPI・デバイスパック・RISC-V の DM）、2 つの記録を並べて合わせる、CLI と JSON。
- **§2 で要るとした要素:** 波形（時間軸の操作、大きさに依らない速さ、全体の地図、デジタル・アナログ・バスの値、注釈の層、確からしさ、
  カーソルと測定、隙間と区画、線の整理、時間の基準、特別な見方）、解析の結果（自動の推定、**波形から独立した結果の一覧**、表と波形の
  連動を切れる、検索と絞り込み、次の誤りへ、上の段、手で足す解析、書き出し）、取り込み（機材の一覧と設定、取りながら見る、データ落ち、
  長い流し取り）、試験（run を開く、OK / NG を時間軸に、記録を比べる）、土台（キーボードで全部、状態を残す、共有、見た目・日本語・IME、
  複数の窓、アクセシビリティ、配布）、**固定にしないレイアウト**（ドッキング、外に出す、同じ種類を複数、ビューの中も分ける、レイアウトを
  残す、小さな画面）、速さの目標（1 億の変化で最初の絵 1 秒、どの倍率でも 60 fps、メモリを記録の大きさに比例させない）。

## 2. 試作が今持っている要素（4 つとも同じ中身を作った）

出典: proto/gui・proto/gui-web・proto/gui-iced・proto/gui-makepad の README と src、docs/wireskein-format.md §5。

| 要素 | 今の形 | 試作 |
|---|---|---|
| 拡大・移動 | ホイールでマウスの所を中心に拡大、ドラッグで移動（慣性）、Shift / 右ドラッグで範囲を拡大、`F` 全体、`+`/`-`、`←`/`→`、Shift+ホイールで横（I） | 全 |
| 全体の地図 | 上のミニマップ。活動の濃さ、警告以上の注釈の位置、検索の当たり。クリック・ドラッグで移動 | 全 |
| 時間の目盛り | 上の目盛り、1 px あたりの時間と表示幅 | 全 |
| デジタルの線 | view-core の要約（LOD）とタイルで、1e9 の変化でも描く。1 px に多くの変化がある所は濃さで | 全 |
| アナログの線 | 点（拡大時）か最小・最大の帯＋平均（縮小時）。1 本の表示だけで、縦の設定はない | E・W・I（M は写し） |
| 注釈の層 | 主張ごと・層ごとの帯、収まらない所は「n 個」の塊に、状態（Ok / Note / Warn / Error / Unread）で色。クリックで選ぶ、ダブルクリックで拡大、マウスを載せると中身と時刻 | 全 |
| 次 / 前の誤り | `N` / `Shift+N` | 全 |
| 測定 | 線にマウスを載せると幅・周期・周波数・デューティ（吹き出しと「測定」パネル）。マーカー 2 本（`1`/`2`、右クリック）の差、I はその間の変化の数 | 全 |
| 結果の一覧 | 波形から独立した仮想の表。主張・層・列を選ぶ、列の幅（W）、`↑↓`/PageUp/Down（W）。「波形と連動」を切れる | 全 |
| 一覧を別の窓へ | OS の別の窓（E・I・M）、ブラウザの popout と BroadcastChannel で繋ぐ独立した窓（W） | 全 |
| 検索 | 言葉の組（`0x48 書き込み`、`addr=0x50 nack`、`エラー`、`疑わしい`）。当たりは一覧の文字色・波形の枠・ミニマップの印、Enter で順に。日本語の変換中は検索しない（W） | 全 |
| パネル | ドッキング（分ける・タブ・大きさ・浮かせる・別の窓）、同じ種類を複数（波形 2 つ・一覧 2 つ）、既定のレイアウト 3 つと名前を付けて保存 | 全（I はタブを自前） |
| 区画 | `--part K` で区画を選んで開く。画面の中で区画を切り替えるタブはない | 全（引数のみ） |
| データ落ち | model に `lost` を持つ。波形の上の表示は未確認 | E ほか（中身のみ） |
| テーマ | ダーク / ライト | 全 |
| 開くもの | .wireskein・.sr・VCD、合成の記録 | 全（W はファイルの選択・ドロップなし、I の web も） |

**試作にないもの（大きいもの）:** 取り込み（機材・トリガ・取りながら見る）、線の名前・色・並べ替え・グループ・バスの値の列、時間の
基準の切り替え、マーカーの名前・メモ・保存（ファイルの markers/ と notes/ は形式にあるが画面にない）、手で解析を足す道、書き出し、
保存、コマンドパレット・キーの一覧、run・verify を開く、記録を比べる、アナログの縦の設定と測定。

## 3. 3 つの道具の形（短く）

出典: https://saleae.com/logic 、https://www.saleae.com/logic-mso 、https://www.saleae.com/mcp 、https://www.dreamsourcelab.com/doc/DSView_User_Guide.pdf、https://github.com/DreamSourceLab/DSView 、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf、https://www.picotech.com/ai-oscilloscope

- **Logic 2（Saleae）:** Electron。右の縦の帯のボタンで横のパネル（機材の設定 / 解析 / 測定・マーカー・メモ / 拡張）を開く形。上に
  セッションのタブ。2025-12 の 2.4.39 から Logic MSO（オシロ）に対応したが、算術・FFT・残光・平均などは「約束したがまだ」。
  2026 は MCP のサーバ（実験的）を持つ。
- **DSView（DreamSourceLab）:** Qt、sigrok を元にしたオープンソース。ロジアナ / オシロ / データ集録の 3 つのモード。右にドック（トリガ・
  測定・解析）、キー 1 文字でドックを開く。解析は sigrok の Python の decoder を積む。
- **PicoScope 7（Pico）:** オシロが主。スコープ / スペクトル / XY / 残光の「計器」を切り替え、ビューを 2 列×4 行まで並べ、タブにまとめ、
  別の窓へ出す。左（右にも替えられる）の帯に道具。タッチ操作。27 言語。波形のバッファに 4 万本まで。MSO の機種でデジタルとシリアルの
  復号。2026 は MCP（開発中）、PicoBridge（β）、PicoSDK。

## 4. 比べる表

各表の出典は表の下に。版と調べ方は冒頭。

### 4.1 波形の表示

| 要素 | Logic 2 | DSView | PicoScope 7 | 試作 | 優先 | 備考 |
|---|---|---|---|---|---|---|
| デジタルの線 | ◎ | ◎ | ◎（MSO の機種） | ◎ 全（1e9 の変化） | must | |
| 線の名前・色・並べ替え・高さ | ◎ 名前・並べ替え・高さ・色 | ◎ 名前・色・ドラッグで並べ替え、複数選んで動かす、最大の高さ | ◎ 名前・色 | × | must | |
| グループ（線の組・畳む） | × ?（要望の段） | ○ 並べ替えのみ | ◎ デジタルのグループ（表示の選択肢あり） | × | must | 自動推定したバスでグループを作れば★ |
| バスの値の列（パラレル） | ○ パラレルの解析で | ○ パラレルの decoder | ◎ グループを値で表示 | × | should | |
| アナログの線 | ◎ デジタルと同じ時間軸 | ◎（オシロのモード） | ◎ | ○ 帯の表示だけ | should | §5.2 |
| ホイールで拡大・ドラッグで移動 | ◎ ホイール・矢印・`=`/`-` | ◎ ホイール、慣性、PageUp/Down | ◎ ホイール・ピンチ・手の道具 | ◎ 全（慣性） | must | |
| 範囲を選んで拡大 | ◎ アナログで X / Y / XY | ◎ 右ドラッグ、右ダブルクリックで全体と戻る | ◎ 拡大ボタン | ◎ 全 | must | 「前の倍率に戻る」は DSView のみ |
| 数値で倍率を決める | ◎ 100 px あたりの時間 | ○ 横の分解能（オシロ） | ◎ 時間 / div | × | should | |
| 全体の地図（ミニマップ） | ? MSO の timeline view | × スクロールバー | ○ 拡大中だけ縮図、ドラッグで範囲 | ◎ 全（濃さ・状態・当たり） | must | ★ 誤り・NG・データ落ち・推定の位置を載せた地図は 3 つともない |
| 時間の目盛りと基準 | ◎ 記録の先頭 / トリガ / 解析のトリガ / マーカーを t=0、壁時計 | ○ トリガの位置 | ○ トリガからの時間 | ○ 目盛りのみ | must | 複数の時計（プローブと DUT）の対応は★ |
| カーソル・マーカー | ◎ 1 本とペア、色・メモ、削除 | ◎ 何本でも、エッジに吸い付く、目盛りから飛ぶ | ◎ 時間・信号・位相の定規、追いかける定規（7.1.50） | ○ 2 本（M1・M2）のみ | must | |
| 2 点の差・区間の測定 | ◎ ペアの差、区間の測定（拡張で増やせる） | ◎ 距離、エッジの数 | ◎ 定規の凡例、区間の測定 | ○ 差と変化の数（I） | must | |
| マウスの所の測定 | ◎ 幅・周期・周波数 | ◎ 幅・周期・周波数・デューティ | ○ 値の吹き出し | ◎ 全 | must | |
| 次 / 前のエッジ | ◎ 線の端のボタン、Ctrl+←/→ | ◎ 探す（エッジの検索） | × | × | should | |
| 波形の形の検索（パターン） | × | ◎ 線ごとのエッジ / レベルの組を探す | × | × | should | |
| 不具合の自動の印（グリッチ・規格外の幅） | × | × | ○ マスク・測定の合否の限界 | ○ 注釈の状態の色 | should | ★ 解析の確からしさ・ノイズ・修復した所の印 |
| トリガの位置の表示 | ◎ 印、Ctrl+J で飛ぶ | ◎ 位置の % | ◎ 印と遅れの矢印 | × | must（取り込みと共に） | |
| 波形の上のメモ | ○ マーカーのメモ | × | ◎ 矢印付きの文字の箱（画像にも残る） | × | should | ファイルの markers/ に残すのは★ |
| 区画・隙間・データ落ちの表示 | ×（輪のバッファで古い所を捨てる） | × | ○ バッファの 1 本ずつ | ○ 区画は引数、lost は中身のみ | must | ★ 3 つとも「落ちた所」を見せない |
| 大きさに依らない速さ | ○ メモリに載る範囲 | ○ 流しの上限 16G サンプル | ○ バッファ 4 万本 | ◎ 1e9 の変化、メモリは要約だけ | must | ★ |

出典: https://github.com/saleae/gitbook-docs（navigating-your-data、time-bar-settings、measurements-timing-markers、capture-modes）、https://www.saleae.com/logic-mso 、https://www.dreamsourcelab.com/doc/DSView_User_Guide.pdf（§2.6〜2.7）、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf（§5.2、§6.1〜6.3、§7.1、§9.2）

### 4.2 アナログ・オシロ

| 要素 | Logic 2 | DSView | PicoScope 7 | 試作 | 優先 | 備考 |
|---|---|---|---|---|---|---|
| 線ごとの縦の大きさ・位置 | ◎ Y の拡大・合わせる、MSO は利得・位置・帯域・AC/DC | ◎ V/div のつまみ、ラベルをドラッグで位置、AC/DC | ◎ 範囲、軸の大きさと位置、自動で並べる | × | should | |
| プローブ・減衰 | ○ MSO | ◎ x1/x10 | ◎ 独自プローブの定義、単位 | × | could | |
| 自動で合わせる（autoset） | ◎ MSO | ◎ | ◎ 自動の範囲 | × | could | |
| 算術の線 | × 約束のみ | ○ 四則 | ◎ 式・関数・フィルタ・電力など | × | could | 拡張点（派生の線）は最初から |
| FFT・スペクトル | × 約束のみ | ◎ 窓 5 種、16384 点まで | ◎ スペクトルのビュー・測定 | × | could | |
| 残光（重ね描き） | × 約束のみ | × | ◎ 頻度 / 新しさの色 | × | could | §2.1 の「特別な見方」 |
| 測定の表（周波数・デューティ・立ち上がりなど） | ◎ 区間の測定、拡張で増やす | ◎ 20 種から 10 枠 | ◎ 多数、統計、合否の限界、表示の指標（7.2） | ○ デジタルのパルスのみ | should | |
| 全周期の測定（周期ごとの表） | × | × | ◎ 100 万周期まで、並べ替え・CSV | × | should | ★ デジタルなら全エッジの幅・ジッタを表にするのは軽い |
| 参照波形（取っておく線） | × | × | ◎ | × | could | 「記録を比べる」と合わせて |
| マスクの試験 | × | × | ◎ 波形から自動でマスク、失敗の数 | × | could | 試験と繋ぐなら verify の側で★ |
| XY | × | ◎ リサージュ | ◎ | × | could | |
| 閾値でデジタルに直す | ◎ MSO（閾値とヒステリシス） | × | ◎ 復号の閾値・ヒステリシス | × | should | アナログを持つ機材で |

出典: https://github.com/saleae/gitbook-docs（navigating-your-data）、https://www.saleae.com/logic-mso 、https://discuss.saleae.com/t/missing-mso-features/3671 、https://www.dreamsourcelab.com/doc/DSView_User_Guide.pdf（§3）、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf（§5.1・§6.4・§7.2〜7.7）

### 4.3 プロトコルの解析

| 要素 | Logic 2 | DSView | PicoScope 7 | 試作 | 優先 | 備考 |
|---|---|---|---|---|---|---|
| 解析を足す（線と設定を選ぶ） | ◎ 一覧から足す、設定、表示の基数 | ◎ 検索して足す、線の割り当て・設定・区間 | ◎ 手順の案内つき、約 30 方式 | × | must | |
| 自動の推定 | × | × | × | ◎ 全（主張、層） | must | ★ 中心の強み。主張を直す・ヒントで読み直す道は試作にない |
| 確からしさの表示 | × | × | × | ○ 状態の色 | must | ★ confirmed / likely / ambiguous を言葉と印で |
| 積み重ね（上の段） | ◎ HLA（Python） | ◎ sigrok の stack、上を選ぶと下を足す | ○ 方式の中の段 | ○ 層（ビット / フレーム / 取引） | must | ★ デバイスの意味（SHT30 など）まで読むのは WireSkein だけ |
| 波形の上の注釈 | ◎ 吹き出し、縮小で合わせて数を出す | ◎ 段ごとの帯 | ◎ 波形の時間軸に、上下にドラッグ | ◎ 全（塊・状態の色） | must | |
| 結果の表 | ◎ 全解析を 1 つの表、列を隠す、検索で色 | ◎ 一覧、行と波形の対応 | ◎ 表、高度な絞り込み（7.1.50〜7.2） | ◎ 全（主張・層ごと、仮想） | must | |
| 表と波形の連動 | ◎ 行の矢印で波形へ、波形からキーで行へ | ◎ | ◎ ダブルクリックで表の行に | ◎ 全（連動を切れる） | must | ★ 連動を切る・別の窓で独立は試作の強み |
| 端末の表示（テキストの行） | ◎ ターミナル | × | × | × | should | 上の段の「行」として★ |
| 検索 | ◎ 列を選んで、文字の当たりに色 | ◎ 文字、複数バイト（UART / I2C / SPI） | ◎ | ◎ 全（フィールドの言葉、日本語） | must | ★ 「addr=0x50 nack」のような項目の検索 |
| 絞り込み（表を減らす） | ○ 解析・列を外す | × | ◎ 選んだ包みだけ | ○ 主張・層 | must | |
| 区間だけ解析 | × | ◎ カーソルの間 | ◎ 定規の間 | × | could | 自動で全体を読むので低い |
| 解析の書き出し | ◎ 表を CSV、解析ごとに TXT/CSV | ◎ CSV、複数の列を時刻順に 1 つへ | ◎ CSV・表 | × | must | CLI の JSON はある。画面からの道が要る |
| 基数（16 / 10 / 2 / ASCII） | ◎ 解析ごと | ◎ | ◎ | ? 固定 | must | |
| プロトコルでトリガ | ◎ 解析の結果でトリガ（対応方式のみ） | ◎ 直列のトリガ（シフトレジスタの型） | ×（MSO でも） | × | should | 取り込みと共に |
| 解析をやり直す | ◎ 再起動 | ○ | ○ | × | should | ヒントを変えて読み直す（★） |

出典: https://github.com/saleae/gitbook-docs（using-protocol-analyzers、data-table-and-terminal、exporting-data、capture-modes の Trigger View）、https://www.dreamsourcelab.com/doc/DSView_User_Guide.pdf（§2.8）、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf（§7.6）、https://www.cambridgenetwork.co.uk/news/new-stable-release-picoscope-7150-brings-advanced-tools-and-enhanced-performance

### 4.4 取り込みの設定

| 要素 | Logic 2 | DSView | PicoScope 7 | 試作 | 優先 | 備考 |
|---|---|---|---|---|---|---|
| 機材の一覧・状態 | ◎ 接続の状態・型番・校正 | ◎ 機材の選択、USB 2/3 の印、デモ | ◎ 機材の接続、デモ | × | must | OEP・H417・各社の機材を 1 つの口で★ |
| チャンネルの入り切り | ◎ | ◎ チャンネルのモード | ◎ | × | must | |
| 速さと長さ | ◎ デジタル / アナログ別、変えると片方も変わる警告 | ◎ 長さ・速さ、モードで上限 | ◎ 時間 / div、サンプル数、分解能の強化 | × | must | |
| 閾値の電圧 | ◎（Pro） | ◎ 0〜5 V、0.1 V 刻み | ◎ デジタルの閾値 | × | must（機材が持てば） | |
| 簡単なトリガ（エッジ・レベル） | ◎ エッジ・パルス＋他の線の状態 | ◎ 線ごとのエッジ / レベル（AND）、位置 % | ◎ | × | must | |
| 高度なトリガ | ○ パルス幅 | ◎ 16 段の段トリガ、カウンタ | ◎ 窓・間隔・パルス幅・ドロップアウト・立ち上がり時間・論理 | × | should | |
| アナログのトリガ | ◎ MSO（エッジ・パルス、ヒステリシス、ホールドオフ） | ◎ レベル・位置・ホールドオフ・感度 | ◎ | × | could | |
| 流し / 機材のバッファ | ◎ 流し（PC の RAM）、輪 | ◎ バッファ / 流し、RLE | ○ 流しのモード | × | must | |
| 繰り返し・輪・区切って取る | ◎ 輪（RAM の上限）、タイマ、トリガ | ◎ 1 回 / 繰り返し / 輪（流れる表示） | ◎ 自動 / 繰り返し / 1 回 / 高速の連続（rapid）、ETS | × | should | |
| トリガの前後の長さ | ◎ 前を削る、後の長さ | ◎ 位置 % | ◎ 遅れ | × | must | |
| すぐ取る（トリガを無視） | × ?（タイマで代わり） | ◎ | ◎ 強制トリガ | × | should | |
| 取りながら見る | ◎ | ◎（流し・輪で） | ◎ | × | must | |
| グリッチの除去（表示の上だけ） | ◎ 線ごと、幅を時間で、元は変えない | ○ 1 サンプルのみ（機材） | ◎ ローパス | × | should | ★ 除いた所を印で見せる |
| データ落ちの扱い | ? 失敗で止まる | ? | ? | × | must | ★ 取れた所は残す・失敗を目立たせる（capture-loss-policy） |
| 一部を消す・切る | ◎ 前 / 後 / 画面の外 / マーカーの外を消す | ○ 範囲を保存・書き出し（1.3.2） | ○ バッファから選んで保存 | × | should | |

出典: https://github.com/saleae/gitbook-docs（capture-settings、capture-modes、software-glitch-filter、delete-data）、https://www.saleae.com/logic-mso 、https://www.dreamsourcelab.com/doc/DSView_User_Guide.pdf（§2.2〜2.5、§3.3）、https://raw.githubusercontent.com/DreamSourceLab/DSView/master/NEWS31 、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf（§5.1〜5.3、§6.3）

### 4.5 セッションとファイル

| 要素 | Logic 2 | DSView | PicoScope 7 | 試作 | 優先 | 備考 |
|---|---|---|---|---|---|---|
| 保存・開く | ◎ .sal | ◎ .dsl | ◎ .psdata（設定・測定・注釈ごと） | ○ 開くのみ | must | |
| 設定のプリセット | ◎ 名前を付けて、書き出して共有 | ◎ セッション（設定）の保存・既定・自動で前回 | ◎ .pssettings、起動時に工場 / 利用者 / 前回 | × | should | |
| 複数のセッション・タブ | ◎ タブ、名前を変える | × 1 つ | × 1 つ（計器の切り替え） | × | should | |
| 記録を比べる | × | × | ○ 参照波形 | × | should | ★ 2 つの記録を時刻で合わせて差を見る |
| メモ（記録全体） | ◎ メモの欄 | × | ◎ メモの欄（ファイルに残る） | × | should | ★ ファイルの notes/（追記だけ）と結ぶ |
| マーカー・区間をファイルに | ○ ? | × | ○ 注釈 | × | should | ★ markers/ の区間（試験の区切りを含む）を開いて出す |
| 生データの書き出し | ◎ CSV・バイナリ・VCD・MATLAB、線と範囲を選ぶ | ◎ CSV・VCD・gnuplot、範囲 | ◎ CSV・TXT・MATLAB・PNG、一括変換（CLI） | × | must | |
| 画像・印刷 | ? | ◎ 画面の写真 | ◎ 画像・印刷・文字で写す | ○ `--shot`（道具） | should | |
| 他社の記録を開く | × .logicdata も開けない | × .dsl のみ | × | ◎ .sr・VCD | must | ★ |
| 試験の記録（run）を開く・OK / NG を時間軸に | × | × | ○ マスク・測定の合否 | × | should | ★ 3 つとも試験と繋がらない |

出典: https://github.com/saleae/gitbook-docs（navigating-the-software、saving-loading-and-exporting-data、exporting-data、measurements-timing-markers）、https://www.dreamsourcelab.com/doc/DSView_User_Guide.pdf（§2.9）、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf（§7.5、§8、§9、§12.3）

### 4.6 拡張・自動化

| 要素 | Logic 2 | DSView | PicoScope 7 | 試作 | 優先 | 備考 |
|---|---|---|---|---|---|---|
| 解析の拡張 | ◎ HLA（Python）、C++ の SDK | ◎ sigrok の Python の decoder | × | × | should | wireskein の decl・プラグインを画面に出す |
| 測定の拡張 | ◎ アナログ / デジタルの測定（Python） | × | × | × | could | |
| マーケット | ◎ 中で探して入れる | × | × | × | could | |
| 自動化の API | ◎ Python（gRPC）、取る・解析・書き出し・保存 | × | ◎ PicoSDK（Python・C・C#・LabVIEW・MATLAB） | × | should | CLI・JSON はある。画面と同じ状態を外から操る口 |
| AI から操る（MCP） | ◎ 実験的（取る・解析・書き出し・問う） | × | ○ 開発中、PicoBridge（β） | × | could | ★ 解析が JSON で揃っているので強い |
| 動作の自動化（事象で動く） | × | × | ◎ 取るたび・バッファ満杯で保存・止めるなど | × | could | |

出典: https://github.com/saleae/gitbook-docs（extensions-apis-and-sdks）、https://saleae.github.io/logic2-automation/ 、https://docs.saleae.com/mcp/guides/getting-started 、https://github.com/DreamSourceLab/DSView 、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf（§7.8）、https://www.picotech.com/ai-oscilloscope

### 4.7 使い勝手

| 要素 | Logic 2 | DSView | PicoScope 7 | 試作 | 優先 | 備考 |
|---|---|---|---|---|---|---|
| キー操作と一覧 | ◎ `?` で一覧 | ○ 1 文字でドック（O・T・R・M・D） | ◎ 基本 / 詳しいの 2 組 | ○ 拡大・移動・誤り・マーカー | must | コマンドパレットは 3 つともない★ |
| パネル・ドッキング | ○ 横のパネルの開け閉め | ○ ドック、窓を並べる | ◎ 8 ビューまで、タブ、別の窓、パネルを左右に | ◎ 全（分ける・タブ・浮かせる・別の窓、同じ種類を複数、保存） | must | ★ レイアウトに名前を付けて切り替えは試作が先 |
| ダーク / ライト | ◎ | ◎ | ◎ 線の太さも | ◎ 全 | must | |
| 言語 | × 英語 | ○ 中・英 | ◎ 27 言語 | ○ 日本語のみ | must（英・日） | |
| 高 DPI・大きな画面・タッチ | ○ | ○ DPI の改善（1.3.2） | ◎ どの大きさでも、タッチ・ピンチ、全画面 | ○ | should | |
| 単位と表示の形 | ◎ 時間の設定、基数 | ○ | ◎ 単位系（メートル / ヤード・ポンド） | ○ 時間の自動の単位 | should | tick と秒の両方を出す（WireSkein は tick が元） |
| 大きな記録の速さ | ○ RAM に比例、輪のバッファの上限を利用者が決める | ○ | ○ | ◎ 1e9 の変化、要約から最初の絵 | must | ★ |
| デモ（機材なし） | ◎ 機材なしで Start すると作り物 | ◎ デモの機材 | ◎ | ○ 合成の記録（`--synth`） | could | |
| アクセシビリティ | ? | ? | ? | × | could | 表とパネルは読み上げに乗せたい★（3 つとも記述なし） |
| 自動更新 | ◎ | × | ◎ 更新の確認 | × | should | |

出典: https://github.com/saleae/gitbook-docs（keyboard-shortcuts、color-themes、capture-modes の Looping）、https://www.dreamsourcelab.com/doc/DSView_User_Guide.pdf（§1.4、各節のキー）、NEWS31、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf（§6.1、§12.3、§14.3）、https://www.picotech.com/products/picoscope-7-software

## 5. 大きな穴（must なのに試作にないもの）

1. **取り込み一式:** 機材の一覧、チャンネル、速さと長さ、閾値、簡単なトリガとトリガの位置、流し / バッファ、取りながら見る。3 つとも
   これが画面の入口。試作は開いたファイルを見るだけ。
2. **線の整理:** 名前・色・並べ替え・高さ・グループ（とバスの値）。3 つとも当たり前に持つ。
3. **マーカーの作り込み:** 本数の制限なし、名前・色・メモ、エッジに吸い付く、t=0 にする、マーカーへ飛ぶ、マーカーで範囲を選ぶ。
4. **手で解析を足す道と基数:** 自動に頼らない道（線と方式と設定）、表示の基数。
5. **保存・書き出し:** 保存（マーカー・メモ・レイアウトごと）、表を CSV / JSON、生データを範囲で、画像。
6. **時間の基準:** 先頭 / トリガ / マーカーからの時刻、絶対時刻。
7. **キーの一覧（とコマンドパレット）**、英語の表示。

## 6. 越えられる所（★のまとめ）

3 つの道具がそろって弱い、または持たない所。WireSkein が既に中身（エンジン・形式・道具）を持っている。

- **設定なしで読む:** 開いたらバス・役割・方式が出る。3 つとも「線を選んで方式を足す」しかない。画面では、主張の一覧・確からしさ・
  「違う」と直してヒントで読み直す道を出す。推定したバスをそのまま線のグループにする。
- **確からしさと「読めなかった所」を見せる:** confirmed / likely / ambiguous、Unread（活動はあるが読めない）、時計を復元して読んだ所、
  グリッチを除いた所。3 つとも「読めたものだけ」を出す。地図（ミニマップ）にも載せる。
- **データ落ちを失敗として見せる:** 隙間・落ちた所・区画を時間軸とミニマップに出し、取れた所は残す。3 つとも文書に落ちの見せ方がない
  （Logic 2 の輪のバッファは古い所を黙って捨てる）。
- **大きな記録:** 1e9 の変化でも要約から最初の絵、メモリは要約だけ。Logic 2 は RAM の上限を利用者が決め、DSView は流しで 16G サンプル、
  PicoScope はバッファの本数。
- **結果の一覧を波形から独立させる:** 連動を切る、別の窓（別の画面）で独立して見る、同じ種類を複数。3 つとも表は波形に付いて動く。
- **項目の言葉で探す:** `addr=0x50 nack`、`エラー`、`疑わしい` のように、フィールドと状態で探す。Logic 2 は文字の検索、DSView は文字と
  複数バイト、PicoScope は絞り込み。日本語の入力（IME）を含む。
- **上の段の意味:** デバイスの型（SHT30 など）、Modbus・SCPI、UART の行、RISC-V の DM。Logic 2 の HLA は利用者が書く、PicoScope は方式の
  中まで。
- **試験と繋がる:** run を開くと区間の木と期待と結果、OK / NG を時間軸に、次の NG へ。PicoScope のマスク・測定の合否が近いが、試験の
  手順とは繋がらない。markers の区間（試験 / 段 / 相）を波形の上の帯に。
- **メモとマーカーがファイルに残る:** .wireskein の notes/（追記だけ、消さない）と markers/。誰が何をいつ書いたかが記録と一緒に渡る。
  Logic 2 と PicoScope のメモは 1 つの欄。
- **記録を比べる:** 2 つの記録（同じ試験の別の回、別のプローブ）を時刻で合わせて差を見る。3 つとも持たない（PicoScope の参照波形は
  オシロの重ね描きまで）。
- **全エッジの測定の表:** デジタルなら全パルスの幅・周期・ジッタを表とヒストグラムにするのは軽い。PicoScope だけが（アナログで）持つ。
- **他社の記録を開く・機材が開いている:** .sr・VCD を読み、OEP・H417 などを 1 つの口で。3 つとも自社の機材と形式に閉じる。
- **コマンドパレット:** 3 つとも持たない（キーの一覧まで）。
- **AI・スクリプト:** CLI と JSON が最初からある。Logic 2 の MCP は実験的、PicoScope は開発中。画面の状態（今見ている範囲・選んだ項目）
  を外から読める口にすると先に立てる。

## 7. 優先を付けるときに見たこと・確かめていない所

- Logic 2 のグループ・バスの値の列、ミニマップ（MSO の「timeline view」の中身）、マーカーのファイルへの保存、データ落ちの見せ方は、
  文書で確かめられなかった（?）。版を入れて触って確かめる（gui-study §8 の確認事項に足す）。
- PicoScope 7 の文書は早い版の利用者の手引き（2025-05、英語）。7.2 の「絞り込み」「測定の指標」は発表の記事から。
- DSView は 2024 から止まっている。弱い所（グループ、メモ、比べる）が今後埋まる見込みは低い。
- オシロの要素（§4.2）を could にしたのは、今の機材がアナログを持たないから。機材がアナログを持つ時は should に上げる。派生の線（算術・
  閾値でデジタル化・FFT）が後から足せる口は、最初の設計で残す。

## 出典（まとめ）

**WireSkein の中**
- bench/notes/2026-11-25-gui-study.ja.md §1〜§2、§9〜§17
- proto/gui/README.md、proto/gui-web/README.md、proto/gui-iced/README.md、proto/gui-makepad/README.md、各試作の src
- docs/wireskein-format.md §5（notes・markers）、docs/markers.md、docs/run-format.md、docs/design.md

**Logic 2（§3、§4 の Logic 2 の列）**
- Saleae の文書の原本（GitHub、2026-03 の版）: https://github.com/saleae/gitbook-docs （SUMMARY.md、product/user-guide/using-logic/*.md: 
  navigating-the-software、capture-settings、capture-modes、navigating-your-data、time-bar-settings、measurements-timing-markers、
  saving-loading-and-exporting-data、exporting-data、delete-data、using-protocol-analyzers、data-table-and-terminal、color-themes、
  software-glitch-filter、keyboard-shortcuts、extensions-apis-and-sdks/*）
- 測定・マーカー・メモ: https://www.saleae.com/support/logic-software/viewing-and-analyzing-data/measurements-timing-markers
- 製品の頁: https://saleae.com/logic
- Logic MSO（できること・約束したこと・ないこと）: https://www.saleae.com/logic-mso
- MSO の足りない機能（スタッフの答え、2026-03〜11）: https://discuss.saleae.com/t/missing-mso-features/3671
- リリース 2.4.45: https://discuss.saleae.com/t/logic-2-4-45/3788
- MCP: https://docs.saleae.com/mcp/guides/getting-started 、https://www.saleae.com/mcp
- 自動化の API: https://saleae.github.io/logic2-automation/ 、https://docs.saleae.com/automation/guides/getting-started

**DSView（§3、§4 の DSView の列）**
- 利用者の手引き v1.3.0: https://www.dreamsourcelab.com/doc/DSView_User_Guide.pdf
- 変更の記録（v1.3.2 まで）: https://raw.githubusercontent.com/DreamSourceLab/DSView/master/NEWS31
- ソース: https://github.com/DreamSourceLab/DSView

**PicoScope 7（§3、§4 の PicoScope 7 の列）**
- 利用者の手引き（早い版、2025-05）: https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf
- 同じ手引きのドイツ語版（2025-12）: https://www.datatec.eu/media/30/43/59/1764592228/Pico-PicoScope-7-Software-User-manual-HB-1_DE.pdf
- 製品の頁: https://www.picotech.com/products/picoscope-7-software
- 7.1.50 の新しい機能: https://www.cambridgenetwork.co.uk/news/new-stable-release-picoscope-7150-brings-advanced-tools-and-enhanced-performance
- 7.2（絞り込み・測定の指標）: https://www.qualitymag.com/articles/99313-pico-technology-picoscope-72-software （本文は取れず、検索の要約から）
- AI・MCP・PicoBridge・PicoSDK: https://www.picotech.com/ai-oscilloscope
