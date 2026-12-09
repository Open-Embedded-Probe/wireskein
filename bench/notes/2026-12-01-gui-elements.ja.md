# 画面の要素の洗い出し: Logic 2・DSView・PicoScope 7 と並べる（2026-12-01 調べ、2026-12-08 に WireSkein の列を今の 2 つのアプリに）

本番の GUI の設計に渡す材料。3 つの道具の**利用者が当然あると思う機能と画面の要素**を並べ、各道具がどうしているか、WireSkein の
アプリが今どこまで持っているかを比べる。

- **写さない:** 各社の見た目・名前（機能の商標名を含む）・アイコン・配置は写さない。ここでは「何ができるか」だけを書く。WireSkein の
  画面では、WireSkein の言葉と並びで作り直す。
- **調べた版:** Logic 2 は 2.4.4x（2025-12〜2026、Logic MSO 対応後）、DSView は v1.3.2（2024-04。GitHub の動きは 2024-11 で止まって
  いる）、PicoScope 7 は 7.1.50（2025-04）〜7.2（2025-12）。触って確かめたものではなく、各社の文書・リリースノート・フォーラムから。
- **凡例:** ◎ ある・よくできている / ○ ある（一部・弱い） / × ない / ? 文書で確かめられない。
  WireSkein の列は本番の 2 つのアプリ: **E**＝デスクトップ（crates/wireskein-gui、egui）、**W**＝web（web/、Solid＋dockview、
  wasm のコア）。どちらも GUI のコア（crates/wireskein-view）の `Command` で動くので、印が 1 つなら両方同じ。違う所だけ
  「E ◎ / W ×」のように分けた。2026-12-08 にコードを読んで付け直した（最初の版の「試作」の列は proto/ の 4 つの試作のもので、
  git の履歴に残る）。
- **優先:** must（3 つの道具の利用者にとって中心。ないと乗り換えない）/ should（多くの人が使う。早めに）/ could（一部の人・後で）。
  **★** は 3 つとも弱い・ない所で、WireSkein が越えられる所。
- WireSkein は今の所ロジアナ（デジタル）が主。アナログの線は描け、測定の表にも出て、縦の範囲を数・ドラッグ・ホイールで決め、目盛りが付く。オシロ寄りの要素（§4.2）は
  「機材がアナログを持ったときに要るもの」として優先を下げて付けた（拡張点は最初から残す: 消さない・後で足せる形に）。
- 取り込みはデスクトップのアプリだけ（ブラウザで動くドライバがない。web は「取り込みはネイティブのアプリで」と出す。WebUSB の口は
  web/src/capture.ts に空けてある）。§4.4 の W の列はそのため全部 ×。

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

## 2. 2 つのアプリが今持っている要素（2026-12-08）

出典: crates/wireskein-view/src/command.rs（`Command` と `CaptureCmd`）、crates/wireskein-gui/src、web/src、CHANGELOG.md の
Unreleased、bench/notes/2026-11-25-gui-study.ja.md §18.4〜§18.35。

最初の版（2026-12-01）のこの節は proto/ の 4 つの試作の表だった。その後、本番のコアと 2 つのアプリで §5 の穴の 1〜7 は全部
埋まった。今のまとまり:

- **波形:** 要約とタイルで 1e9 の変化、デジタル・アナログ・バスの値・注釈の帯・読めなかった所・グループ。拡大・移動・範囲で拡大・
  前の表示に戻る・数値で表示範囲、全体の地図（濃さ・誤りの割合・当たり・マーカー・データ落ち・比べる記録・限界の外れ）、時刻の基準
  （先頭・トリガ・マーカー・プローブの時計・壁時計）、トリガの印、ビューを複数（連動の入り切り）。
- **線の整理:** 名前・色・高さ・隠す・並べ替え・グループ（畳む、見つけたバスからも）・線を束ねたバスと基数・表示だけのグリッチの除去。
  `view/layout.json` に残る。
- **マーカーとカーソル:** カーソル 2 本と間の測定、マーカー（点と区間、何本でも、名前・メモ・色・動かす・エッジに吸い付く・飛ぶ・
  t=0）、ファイルの markers/ に書き戻す、メモ（notes/ に追記）。
- **解析:** 自動の推定（主張・層・確からしさ）、「違う」「これは…」「1 つのバス」で直して読み直す（ヒント、`view/hints.json`）、手で
  足すバス、定義のディレクトリ、結果の一覧（いくつでも、列・絞り込み・並べ替え・基数・連動、別の窓）、端末、言葉の検索、次 / 前の誤り・
  エッジ・グリッチ、解析と表の書き出し（CSV / JSON）。
- **波形の道具:** 測定の表（範囲を選ぶ、項目と合否の限界、外れを順に）、全周期とヒストグラム、2 つの線の間の遅れ、段のあるパターン
  検索（バスの値の条件も）、見つけたものを時間軸の帯に、各表の書き出し。
- **記録:** .wireskein・.sr・VCD・合成、区画の切り替え、隙間とデータ落ち、保存（元のファイルへ・コピーへ、ディスクで変わったら聞く・
  知らせる）、範囲を記録に書き出す・切る（範囲だけ・前・後・表示の外）、PNG、タブ（名前・並べ替え・別のウィンドウ）、2 つの記録を
  時刻で合わせて比べる（違いを探す、組にする線）、試験の run を開き区間ごとに OK / NG を時間軸と一覧に。
- **取り込み（E だけ）:** 機材の一覧と素性、能力から作る欄（線・速さ・長さ・1 回 / 繰り返し / 流し・トリガと前の長さ・閾値・
  間引き・アナログの線と電圧のトリガ・機材の設定）、ソフトウェアのトリガ（段のあるパターン・パルス / 間隔の幅・UART / I2C / SPI の値）、
  今すぐトリガ、取りながら見る、データ落ちで止める / 続ける、プリセット、前回と同じに。
- **土台:** コマンドパレット・キーの一覧と割り当て、ドッキングと名前付きのレイアウト、ダーク / ライト、英語 / 日本語、自動化の口
  （E は HTTP、W はページの `window.wireskein`）、MCP（`wireskein mcp`）。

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

各表の出典は表の下に。版と調べ方は冒頭。WireSkein の列の出典は §2 と同じ。

### 4.1 波形の表示

| 要素 | Logic 2 | DSView | PicoScope 7 | WireSkein | 優先 | 備考 |
|---|---|---|---|---|---|---|
| デジタルの線 | ◎ | ◎ | ◎（MSO の機種） | ◎（1e9 の変化） | must | |
| 線の名前・色・並べ替え・高さ | ◎ 名前・並べ替え・高さ・色 | ◎ 名前・色・ドラッグで並べ替え、複数選んで動かす、最大の高さ | ◎ 名前・色 | ◎ 名前・色・高さ・隠す・並べ替え（`view/layout.json` に残る）、選んだ線をまとめて上下に（§18.66）、チャンネルのパネルの行をドラッグで（選んだ線はまとめて、§18.67）、波形の名前の列でも Ctrl+クリックで選んでまとめて（§18.74） | must | |
| グループ（線の組・畳む） | × ?（要望の段） | ○ 並べ替えのみ | ◎ デジタルのグループ（表示の選択肢あり） | ◎ グループと畳む、見つけたバスからグループ（`GroupClaim`） | must | ★ 推定したバスでグループ |
| バスの値の列（パラレル） | ○ パラレルの解析で | ○ パラレルの decoder | ◎ グループを値で表示 | ◎ 線を束ねたバス、基数 | should | |
| アナログの線 | ◎ デジタルと同じ時間軸 | ◎（オシロのモード） | ◎ | ◎ 点・最小最大の帯、同じ時間軸、縦の範囲（E・W） | should | §4.2 |
| ホイールで拡大・ドラッグで移動 | ◎ ホイール・矢印・`=`/`-` | ◎ ホイール、慣性、PageUp/Down | ◎ ホイール・ピンチ・手の道具 | ◎ ホイール・ドラッグ・キー・PageUp/Down | must | |
| 範囲を選んで拡大 | ◎ アナログで X / Y / XY | ◎ 右ドラッグ、右ダブルクリックで全体と戻る | ◎ 拡大ボタン | ◎ 範囲で拡大、前の表示に戻る（`ViewBack`） | must | |
| 数値で倍率を決める | ◎ 100 px あたりの時間 | ○ 横の分解能（オシロ） | ◎ 時間 / div | ◎ 表示範囲を数値で（`ViewTime` / `ViewTimeText`） | should | |
| 全体の地図（ミニマップ） | ? MSO の timeline view | × スクロールバー | ○ 拡大中だけ縮図、ドラッグで範囲 | ◎ 濃さ・誤りの割合・当たり・マーカー・データ落ち・比べる記録・限界の外れ | must | ★ |
| 時間の目盛りと基準 | ◎ 記録の先頭 / トリガ / 解析のトリガ / マーカーを t=0、壁時計 | ○ トリガの位置 | ○ トリガからの時間 | ◎ 先頭・トリガ・マーカー・プローブの時計・壁時計（`SetTimeBase`） | must | 複数の時計（プローブと DUT）の対応は★（2 つの記録の合わせ込みまで） |
| カーソル・マーカー | ◎ 1 本とペア、色・メモ、削除 | ◎ 何本でも、エッジに吸い付く、目盛りから飛ぶ | ◎ 時間・信号・位相の定規、追いかける定規（7.1.50） | ◎ カーソル 2 本、マーカーは何本でも（点・区間、名前・メモ・色・動かす・吸い付く・飛ぶ・t=0） | must | |
| 2 点の差・区間の測定 | ◎ ペアの差、区間の測定（拡張で増やせる） | ◎ 距離、エッジの数 | ◎ 定規の凡例、区間の測定 | ◎ カーソルの差、測定の表を選んだ範囲で | must | |
| マウスの所の測定 | ◎ 幅・周期・周波数 | ◎ 幅・周期・周波数・デューティ | ○ 値の吹き出し | ◎ | must | |
| 次 / 前のエッジ | ◎ 線の端のボタン、Ctrl+←/→ | ◎ 探す（エッジの検索） | × | ◎ 次 / 前のエッジ（立ち上がり・立ち下がり）、グリッチ | should | |
| 波形の形の検索（パターン） | × | ◎ 線ごとのエッジ / レベルの組を探す | × | ◎ 段のあるパターン、幅、バスの値の条件 | should | |
| 不具合の自動の印（グリッチ・規格外の幅） | × | × | ○ マスク・測定の合否の限界 | ◎ 注釈の状態と割合、測定の限界の外れ、次のグリッチ、表示のグリッチ除去で消した所の印（E・W） | should | ★ |
| トリガの位置の表示 | ◎ 印、Ctrl+J で飛ぶ | ◎ 位置の % | ◎ 印と遅れの矢印 | ◎ 印（`Scene::trigger`）、時刻の基準をトリガに | must | |
| 波形の上のメモ | ○ マーカーのメモ | × | ◎ 矢印付きの文字の箱（画像にも残る） | ◎ マーカーのメモ（ファイルの markers/）、記録のメモ（notes/）、線の時刻や範囲（帯）を指す矢印付きの文字の箱、色、波形の上で直す、箱の大きさ、1 つの箱から複数の線への矢印（`view/callouts.json`、§18.68・§18.74・§18.80） | should | ★ ファイルに残る |
| 区画・隙間・データ落ちの表示 | ×（輪のバッファで古い所を捨てる） | × | ○ バッファの 1 本ずつ | ◎ 区画の切り替え（記録のパネル）、隙間とデータ落ちを地図と記録のパネルに | must | ★ |
| 大きさに依らない速さ | ○ メモリに載る範囲 | ○ 流しの上限 16G サンプル | ○ バッファ 4 万本 | ◎ 1e9 の変化、メモリは要約だけ | must | ★ |

出典: https://github.com/saleae/gitbook-docs（navigating-your-data、time-bar-settings、measurements-timing-markers、capture-modes）、https://www.saleae.com/logic-mso 、https://www.dreamsourcelab.com/doc/DSView_User_Guide.pdf（§2.6〜2.7）、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf（§5.2、§6.1〜6.3、§7.1、§9.2）

### 4.2 アナログ・オシロ

| 要素 | Logic 2 | DSView | PicoScope 7 | WireSkein | 優先 | 備考 |
|---|---|---|---|---|---|---|
| 線ごとの縦の大きさ・位置 | ◎ Y の拡大・合わせる、MSO は利得・位置・帯域・AC/DC | ◎ V/div のつまみ、ラベルをドラッグで位置、AC/DC | ◎ 範囲、軸の大きさと位置、自動で並べる | ◎ 範囲を数で（`0..3.3`、空でデータの最小・最大。E・W、`view/layout.json`）、Alt とドラッグ・ホイール、表示に合わせる、V/div の目盛り（§18.45）。測定のレベルを表示の縦の % で（§18.51）、線ごとのレベルと記録に残す（§18.52） | should | |
| プローブ・減衰 | ○ MSO | ◎ x1/x10 | ◎ 独自プローブの定義、単位 | ○ 線ごとの減衰比とオフセット（E・W、`view/layout.json`、表示・測定・CSV に効く。§18.50）、単位を変える（電流プローブの A など、§18.55）。CLI の `convert OUT.csv` と比べる記録の線にも（§18.61） | could | |
| 自動で合わせる（autoset） | ◎ MSO | ◎ | ◎ 自動の範囲 | ○ ≈・`view.autoset`: 最初のアナログの線の 5 周期をビューに、立ち上がりを真ん中に、アナログの線を縦に合わせる（E・W、§18.85）。記録を見る道具なので機材の設定（レンジ・サンプルの速さ）は変えない。アナログの線がなければ最初のデジタルの線の立ち上がりで（§18.90） | could | |
| 算術の線 | × 約束のみ | ○ 四則 | ◎ 式・関数・フィルタ・電力など | ○ 線の名前・数・四則・括弧の式（E・W、`view/layout.json`、描く・測る・CSV・閾値の元に。§18.63）、関数 abs・sqrt・積分・微分・移動平均、CLI の `convert OUT.csv` にも（§18.70）、アプリの CSV も CLI と同じ値（§18.72、行のプローブと閾値の線も §18.76）、フィルタ lowpass・highpass・median（§18.75） | could |  |
| FFT・スペクトル | × 約束のみ | ◎ 窓 5 種、16384 点まで | ◎ スペクトルのビュー・測定 | ○ スペクトルのパネル（窓 5 種、2^20 点まで、dB、最大とポインタの所。演算の線も、§18.75） | could | 分割の平均・最大の保持・ビンの間のピーク・マーカー 2 つと差も（§18.79）。対数の周波数軸・位相・半分重ねる分割も（§18.82）。時間をまたいで重ねる最大の保持（繰り返し・リングの取り込みが来るたび、ビューを動かしたとき）も（§18.87） |
| 残光（重ね描き） | × 約束のみ | × | ◎ 頻度 / 新しさの色 | ○ 残光のパネル（記録の中の周期を立ち上がりで切り出して重ねる、1〜16 周期、頻度を対数の明るさで、E・W、§18.91。トリガの向きとレベル・縦を線の表示の範囲に、§18.92。ホールドオフ、§18.96） | could | 新しさの色はしない |
| 測定の表（周波数・デューティ・立ち上がりなど） | ◎ 区間の測定、拡張で増やす | ◎ 20 種から 10 枠 | ◎ 多数、統計、合否の限界、表示の指標（7.2） | ◎ デジタルとアナログ（最小・最大・平均・RMS・p-p・立ち上がり / 立ち下がり・周波数）、合否の限界、アナログのレベルを線ごとに・記録に残す（§18.52）、表の行で打つ（§18.60）。アナログにオシロの基本の項目（AC RMS・トップ・ベース・振幅、周期ごとの High / Low の幅・デューティ・オーバーシュート・アンダーシュート、レベルは振幅の割合に、§18.97） | should | |
| 全周期の測定（周期ごとの表） | × | × | ◎ 100 万周期まで、並べ替え・CSV | ◎ 全周期の表とヒストグラム、2 つの線の間の遅れ | should | ★ |
| 参照波形（取っておく線） | × | × | ◎ | ○ 2 つ目の記録を同じ時間軸に（比べる記録。演算の線も主の記録の式か自分の式で、§18.78。閾値の線も同じ規則で、§18.81） | could | |
| マスクの試験 | × | × | ◎ 波形から自動でマスク、失敗の数 | ○ 残光のパネルの中で: 回から作る帯（列の中央値に左右・上下の幅）か保った帯で回ごとに試し、外れた回・サンプルを数えて描き、外れへ移る（E・W、§18.94）。手で描く多角形（入ってはいけない所、帯と一緒か多角形だけ、E・W、§18.101）、角を動かす・1 つずつ消す、記録に残す（`view/mask.json`、§18.104） | could | 試験と繋ぐなら verify の側で★ |
| XY | × | ◎ リサージュ | ◎ | ○ XY のパネル（アナログの線どうし、範囲を選んで、4096 点まで、⇄ で入れ替え、E・W、§18.89。カーソル 2 つと差・傾き、時刻で色、§18.93） | could | |
| 閾値でデジタルに直す | ◎ MSO（閾値とヒステリシス） | × | ◎ 復号の閾値・ヒステリシス | ◎ 閾値とヒステリシスで `名前_d`（E・W、`view/layout.json`、解析・検索・測定・CSV が読む。§18.57）。演算の線からも（§18.63）、CLI の `convert OUT.csv` にも（§18.65） | should | アナログを持つ機材で |

出典: https://github.com/saleae/gitbook-docs（navigating-your-data）、https://www.saleae.com/logic-mso 、https://discuss.saleae.com/t/missing-mso-features/3671 、https://www.dreamsourcelab.com/doc/DSView_User_Guide.pdf（§3）、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf（§5.1・§6.4・§7.2〜7.7）

### 4.3 プロトコルの解析

| 要素 | Logic 2 | DSView | PicoScope 7 | WireSkein | 優先 | 備考 |
|---|---|---|---|---|---|---|
| 解析を足す（線と設定を選ぶ） | ◎ 一覧から足す、設定、表示の基数 | ◎ 検索して足す、線の割り当て・設定・区間 | ◎ 手順の案内つき、約 30 方式 | ◎ 手で足すバス（方式・役・設定、`registry.toml` から） | must | |
| 自動の推定 | × | × | × | ◎（主張、層） | must | ★ |
| 確からしさの表示 | × | × | × | ◎ 確定・おそらく・あいまい、読めなかった活動、戻したクロック | must | ★ |
| 積み重ね（上の段） | ◎ HLA（Python） | ◎ sigrok の stack、上を選ぶと下を足す | ○ 方式の中の段 | ◎ 層（ビット / フレーム / 取引 / デバイス） | must | ★ |
| 波形の上の注釈 | ◎ 吹き出し、縮小で合わせて数を出す | ◎ 段ごとの帯 | ◎ 波形の時間軸に、上下にドラッグ | ◎（塊・状態の色と割合） | must | |
| 結果の表 | ◎ 全解析を 1 つの表、列を隠す、検索で色 | ◎ 一覧、行と波形の対応 | ◎ 表、高度な絞り込み（7.1.50〜7.2） | ◎（いくつでも、仮想） | must | |
| 表と波形の連動 | ◎ 行の矢印で波形へ、波形からキーで行へ | ◎ | ◎ ダブルクリックで表の行に | ◎（連動を切れる、別の窓） | must | ★ |
| 端末の表示（テキストの行） | ◎ ターミナル | × | × | ◎ 端末のパネル（16 進、絞り込み、付いていく） | should | |
| 検索 | ◎ 列を選んで、文字の当たりに色 | ◎ 文字、複数バイト（UART / I2C / SPI） | ◎ | ◎（フィールドの言葉、日本語） | must | ★ |
| 絞り込み（表を減らす） | ○ 解析・列を外す | × | ◎ 選んだ包みだけ | ◎ 主張・層・言葉で絞る | must | |
| 区間だけ解析 | × | ◎ カーソルの間 | ◎ 定規の間 | ◎ 選んだ範囲だけ（E・W、範囲の外の変化を除く。§18.58）、記録に残す（`view/analysis.json`、§18.64） | could | |
| 解析の書き出し | ◎ 表を CSV、解析ごとに TXT/CSV | ◎ CSV、複数の列を時刻順に 1 つへ | ◎ CSV・表 | ◎ 一覧を CSV / JSON、解析の文書、注釈をファイルに | must | |
| 基数（16 / 10 / 2 / ASCII） | ◎ 解析ごと | ◎ | ◎ | ◎ 全体・一覧ごと・バスごと | must | |
| プロトコルでトリガ | ◎ 解析の結果でトリガ（対応方式のみ） | ◎ 直列のトリガ（シフトレジスタの型） | ×（MSO でも） | E ◎ ソフトウェアのトリガで UART / I2C / SPI の値（流す機材）/ W × | should | |
| 解析をやり直す | ◎ 再起動 | ○ | ○ | ◎ ヒントで直して読み直す | should | ★ |

出典: https://github.com/saleae/gitbook-docs（using-protocol-analyzers、data-table-and-terminal、exporting-data、capture-modes の Trigger View）、https://www.dreamsourcelab.com/doc/DSView_User_Guide.pdf（§2.8）、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf（§7.6）、https://www.cambridgenetwork.co.uk/news/new-stable-release-picoscope-7150-brings-advanced-tools-and-enhanced-performance

### 4.4 取り込みの設定

W は取り込みを持たない（冒頭）。印は E のもの。

| 要素 | Logic 2 | DSView | PicoScope 7 | WireSkein（E） | 優先 | 備考 |
|---|---|---|---|---|---|---|
| 機材の一覧・状態 | ◎ 接続の状態・型番・校正 | ◎ 機材の選択、USB 2/3 の印、デモ | ◎ 機材の接続、デモ | ◎ ドライバごとの一覧（探せない理由も）、素性 | must | ★ 1 つの口で各社の機材 |
| チャンネルの入り切り | ◎ | ◎ チャンネルのモード | ◎ | ◎ 線ごと、記録する名前 | must | |
| 速さと長さ | ◎ デジタル / アナログ別、変えると片方も変わる警告 | ◎ 長さ・速さ、モードで上限 | ◎ 時間 / div、サンプル数、分解能の強化 | ◎ 選んだ線で取れる速さ、サンプル数か秒 | must | |
| 閾値の電圧 | ◎（Pro） | ◎ 0〜5 V、0.1 V 刻み | ◎ デジタルの閾値 | ◎（機材が持てば） | must（機材が持てば） | |
| 簡単なトリガ（エッジ・レベル） | ◎ エッジ・パルス＋他の線の状態 | ◎ 線ごとのエッジ / レベル（AND）、位置 % | ◎ | ◎ 機材のトリガ、ソフトウェアのトリガの線ごとのレベル・エッジ | must | |
| 高度なトリガ | ○ パルス幅 | ◎ 16 段の段トリガ、カウンタ | ◎ 窓・間隔・パルス幅・ドロップアウト・立ち上がり時間・論理 | ◎ ソフトウェアのトリガ: 段（前の段からの時間）、パルス幅、変化のない長さ、周期、ドロップアウト（その場で） | should | 段ごとの時間は両方のパターンのパネルと取り込みのパネルの欄で（§18.46） |
| アナログのトリガ | ◎ MSO（エッジ・パルス、ヒステリシス、ホールドオフ） | ◎ レベル・位置・ホールドオフ・感度 | ◎ | ○ 電圧（機材の種類のトリガ） | could | |
| 流し / 機材のバッファ | ◎ 流し（PC の RAM）、輪 | ◎ バッファ / 流し、RLE | ○ 流しのモード | ◎ 1 回・繰り返し・流し | must | |
| 繰り返し・輪・区切って取る | ◎ 輪（RAM の上限）、タイマ、トリガ | ◎ 1 回 / 繰り返し / 輪（流れる表示） | ◎ 自動 / 繰り返し / 1 回 / 高速の連続（rapid）、ETS | ◎ 繰り返し（区切って K 回）、前回と同じに、輪（止めるまで流し最後の N を残す。流せる機材で） | should | 輪の間も流れを描き、止めたら残る所の印（§18.43、§18.48。全体図にも §18.54） |
| トリガの前後の長さ | ◎ 前を削る、後の長さ | ◎ 位置 % | ◎ 遅れ | ◎ 前のサンプル数、ソフトウェアのトリガは前後をサンプルか時間で | must | |
| すぐ取る（トリガを無視） | × ?（タイマで代わり） | ◎ | ◎ 強制トリガ | ◎ 今すぐトリガ（ソフトウェアのトリガ、できる機材） | should | |
| 取りながら見る | ◎ | ◎（流し・輪で） | ◎ | ◎（終わりに付いていく、追い付かない分は数で） | must | |
| グリッチの除去（表示の上だけ） | ◎ 線ごと、幅を時間で、元は変えない | ○ 1 サンプルのみ（機材） | ◎ ローパス | ◎ 線ごとに幅を時間で（E・W とも。`view/layout.json`）、除いた所をレーンの下の帯で、機材の除去は機材の設定で | should | ★ |
| データ落ちの扱い | ? 失敗で止まる | ? | ? | ◎ 取れた所は残す、止める / 続けるを選ぶ、失敗と出す | must | ★ |
| 一部を消す・切る | ◎ 前 / 後 / 画面の外 / マーカーの外を消す | ○ 範囲を保存・書き出し（1.3.2） | ○ バッファから選んで保存 | ◎ 範囲だけ・前・後・表示の外（E・W とも、マーカー・メモも持っていく） | should | |
| 設定のプリセット | ◎ 名前を付けて、書き出して共有 | ◎ セッション（設定）の保存・既定・自動で前回 | ◎ .pssettings、起動時に工場 / 利用者 / 前回 | ◎ 取り込みの欄に名前を付けて保存・読む・消す、ファイルへ書き出し・読み込み、欄は前回のまま起動（E だけ） | should | §4.5 の行をここへ |

出典: https://github.com/saleae/gitbook-docs（capture-settings、capture-modes、software-glitch-filter、delete-data）、https://www.saleae.com/logic-mso 、https://www.dreamsourcelab.com/doc/DSView_User_Guide.pdf（§2.2〜2.5、§3.3）、https://raw.githubusercontent.com/DreamSourceLab/DSView/master/NEWS31 、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf（§5.1〜5.3、§6.3）

### 4.5 セッションとファイル

| 要素 | Logic 2 | DSView | PicoScope 7 | WireSkein | 優先 | 備考 |
|---|---|---|---|---|---|---|
| 保存・開く | ◎ .sal | ◎ .dsl | ◎ .psdata（設定・測定・注釈ごと） | ◎ 元のファイルへ・コピーへ（マーカー・レイアウト・ヒント・測定ごと）。W は `wireskein gui` へ書き戻すかダウンロード | must | |
| 複数のセッション・タブ | ◎ タブ、名前を変える | × 1 つ | × 1 つ（計器の切り替え） | ◎ タブ（名前・並べ替え・別のウィンドウ） | should | |
| 記録を比べる | × | × | ○ 参照波形 | ◎ 2 つの記録を時刻で合わせ、違いを探す | should | ★ |
| メモ（記録全体） | ◎ メモの欄 | × | ◎ メモの欄（ファイルに残る） | ◎ notes/ に追記（消さない） | should | ★ |
| マーカー・区間をファイルに | ○ ? | × | ○ 注釈 | ◎ markers/ を開いて出す・書き戻す | should | ★ |
| 生データの書き出し | ◎ CSV・バイナリ・VCD・MATLAB、線と範囲を選ぶ | ◎ CSV・VCD・gnuplot、範囲 | ◎ CSV・TXT・MATLAB・PNG、一括変換（CLI） | ◎ 範囲を .wireskein / .sr / .vcd に（W は .wireskein のダウンロード）、見えている線（デジタルとアナログ）を CSV に（E・W）、`convert OUT.csv`（両方の CLI）、一定の間隔の行（`--every`、E・W の「CSV: 行の間隔」）、CSV を読み戻す（§18.49）、Logic 2・DSView の CSV も読む（§18.59） | must | |
| 画像・印刷 | ? | ◎ 画面の写真 | ◎ 画像・印刷・文字で写す | ◎ ビューの PNG（範囲と大きさも） | should | |
| 他社の記録を開く | × .logicdata も開けない | × .dsl のみ | × | ◎ .sr・VCD | must | ★ |
| 試験の記録（run）を開く・OK / NG を時間軸に | × | × | ○ マスク・測定の合否 | ◎ run を開くと区間ごとの OK / NG を時間軸の帯と一覧に、次の NG へ。◎ 記録だけを開いたときも（verify --mark が `verify/verdicts.json` に書いた区間ごとの合否、§18.42）。その表と NG で絞る（§18.47）、列で並べる（§18.53）、run と記録の合否を並べる（§18.60）、その行を押して区間へ（§18.64） | should | ★ |

出典: https://github.com/saleae/gitbook-docs（navigating-the-software、saving-loading-and-exporting-data、exporting-data、measurements-timing-markers）、https://www.dreamsourcelab.com/doc/DSView_User_Guide.pdf（§2.9）、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf（§7.5、§8、§9、§12.3）

### 4.6 拡張・自動化

| 要素 | Logic 2 | DSView | PicoScope 7 | WireSkein | 優先 | 備考 |
|---|---|---|---|---|---|---|
| 解析の拡張 | ◎ HLA（Python）、C++ の SDK | ◎ sigrok の Python の decoder | × | ○ 定義のディレクトリ（デバイスパック、decl）を選ぶ（W はブラウザで選ぶ）。画面の中で書く道はない | should | |
| 測定の拡張 | ◎ アナログ / デジタルの測定（Python） | × | × | ○ 自分の項目を式で（範囲か線の周期ごと（アナログの線も §18.111）、ほかの項目を読む（§18.112）、限界、記録に残す。provider の口 §18.106、E は Python の関数も §18.113（項目ごとにプロセス、W はまだ）） | could | |
| マーケット | ◎ 中で探して入れる | × | × | × | could | |
| 自動化の API | ◎ Python（gRPC）、取る・解析・書き出し・保存 | × | ◎ PicoSDK（Python・C・C#・LabVIEW・MATLAB） | ◎ E はローカルの HTTP（コアのコマンドそのまま、画像、事象）、W はページの `window.wireskein`。画像はビューとパネル（E・W とも同じ名前、§18.98・§18.102）。CLI・JSON | should | |
| AI から操る（MCP） | ◎ 実験的（取る・解析・書き出し・問う） | × | ○ 開発中、PicoBridge（β） | ◎ `wireskein mcp`（道具・リソースと購読・プロンプト。アプリなしのファイルも） | could | ★ |
| 動作の自動化（事象で動く） | × | × | ◎ 取るたび・バッファ満杯で保存・止めるなど | ○ 事象の口（外のスクリプトが受けて動く）。アプリの中で決める道はない | could | |

出典: https://github.com/saleae/gitbook-docs（extensions-apis-and-sdks）、https://saleae.github.io/logic2-automation/ 、https://docs.saleae.com/mcp/guides/getting-started 、https://github.com/DreamSourceLab/DSView 、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf（§7.8）、https://www.picotech.com/ai-oscilloscope

### 4.7 使い勝手

| 要素 | Logic 2 | DSView | PicoScope 7 | WireSkein | 優先 | 備考 |
|---|---|---|---|---|---|---|
| キー操作と一覧 | ◎ `?` で一覧 | ○ 1 文字でドック（O・T・R・M・D） | ◎ 基本 / 詳しいの 2 組 | ◎ コマンドパレット、キーの一覧、割り当てを変える | must | ★ パレット |
| パネル・ドッキング | ○ 横のパネルの開け閉め | ○ ドック、窓を並べる | ◎ 8 ビューまで、タブ、別の窓、パネルを左右に | ◎（分ける・タブ・浮かせる・別の窓、同じ種類を複数、名前付きのレイアウト） | must | ★ |
| ダーク / ライト | ◎ | ◎ | ◎ 線の太さも | ◎ | must | |
| 言語 | × 英語 | ○ 中・英 | ◎ 27 言語 | ◎ 英語・日本語 | must（英・日） | |
| 高 DPI・大きな画面・タッチ | ○ | ○ DPI の改善（1.3.2） | ◎ どの大きさでも、タッチ・ピンチ、全画面 | ○ 高 DPI、ピンチの拡大（E はタッチパッド、W はタッチの画面の 2 本の指で拡大と移動 §18.105、長押しでメニュー・長押しからのドラッグで範囲 §18.108、タッチで使う間はパネルの部品を指の大きさに §18.115） | should | |
| 単位と表示の形 | ◎ 時間の設定、基数 | ○ | ◎ 単位系（メートル / ヤード・ポンド） | ◎ 時間の自動の単位、表の書き出しは秒と刻み | should | |
| 大きな記録の速さ | ○ RAM に比例、輪のバッファの上限を利用者が決める | ○ | ○ | ◎ 1e9 の変化、要約から最初の絵 | must | ★ |
| デモ（機材なし） | ◎ 機材なしで Start すると作り物 | ◎ デモの機材 | ◎ | ◎ E はデモの機材（取り込みの欄から）、両方で合成の記録 | could | |
| アクセシビリティ | ? | ? | ? | E ○ eframe の accesskit、パネルはタブの名前で、どの部品にも名前（§18.71・§18.73）/ W ○（パネルと表は DOM） | could | ★ 読み上げ |
| 自動更新 | ◎ | × | ◎ 更新の確認 | ◎ ファイルが変わったら帯で知らせ、読み直す・自動で読み直す（未保存は先に聞く。E・W、W は `wireskein gui` のサーバーのファイル、§18.69） | should | |

出典: https://github.com/saleae/gitbook-docs（keyboard-shortcuts、color-themes、capture-modes の Looping）、https://www.dreamsourcelab.com/doc/DSView_User_Guide.pdf（§1.4、各節のキー）、NEWS31、https://www.tehencom.com/files/brands/pico/picoscope7/pico-technology-picoscope7-software-user-guide.pdf（§6.1、§12.3、§14.3）、https://www.picotech.com/products/picoscope-7-software

## 5. 大きな穴（2026-12-08 に見直し、同じ日に 1〜6 と残りの 1〜3、その残り（§18.47〜§18.66）を入れた）

最初の版の 7 つ（取り込み一式、線の整理、マーカー、手で解析を足す道と基数、保存・書き出し、時間の基準、キーの一覧と英語）は
全部できた。見直しで挙げた次の 6 つも同じ日に入れた（gui-study §18.36〜§18.41）:

1. ~~輪の取り込み~~ → 取り込みのモード「輪」（ソフトウェアのトリガ `end`、§18.36）。流している間も描く（§18.43）。
2. ~~周期・ドロップアウトのトリガ~~ → `period(LINE)>T`、`idle>T`（その場で、§18.37）。パターンの検索にも。
3. ~~グリッチの除去で消した所の印~~ → レーンの下の帯（§18.38）。
4. ~~生データの CSV~~ → 見えているデジタルの線の変化を CSV に（§18.39）。アナログの線と CLI の `convert` も（§18.44）。
5. ~~アナログの縦の大きさと位置~~ → 範囲を数で（§18.40）。Alt とドラッグ・ホイール、表示に合わせる、V/div の目盛り（§18.45）。
6. ~~プリセットの書き出し・読み込み~~ → ファイルへ・ファイルから（§18.41）。

残る穴（価値の高い順）:

1. ~~記録だけを開いたときの OK / NG（★）~~ → verify --mark が `verify/verdicts.json` に区間ごとの合否を書き、両方のアプリが
   run を開いていないときに試験の区間として出す（§18.42）。その一覧（区間と確かめの表、NG で絞る）も run のパネルに（§18.47）。
   列の見出しで並べ替え（両方の表、§18.53）。run を開いたときに記録の合否と並べる（§18.60）。
2. ~~段ごとの時間を画面で~~ → 前からあった（パターンのパネルと取り込みのパネルの欄、§18.46）。表の記述が古かった。
3. ~~CSV の残り~~ → アナログの線と `convert OUT.csv`（§18.44）。読み込みと一定の間隔の行（§18.49）。Logic 2・DSView の CSV（§18.59）。CLI の CSV に layout の単位（§18.61）。
4. ~~アナログの細かい所~~ → 測定のレベルを線ごとに、記録に残す（§18.52）。単位を変える（§18.55）。輪の残る窓を全体図にも
   （§18.54）。表の行でレベル（§18.60）、比べる記録にも単位（§18.61）。
5. そのほか（could・後で）: ~~閾値でデジタルに直す~~（§18.57）・~~算術の線~~（§18.63、関数 §18.70、フィルタ §18.75）・~~FFT~~（§18.75）、~~自動更新~~（§18.69）、
   ~~E のアクセシビリティ（accesskit）~~（§18.71・§18.73）、~~区間だけ解析~~（§18.58、記録に残す §18.64）、W の取り込み（WebUSB）、
   ~~複数の線を選んでまとめて動かす~~（§18.66、ドラッグ §18.67）、~~波形の上の矢印付きの箱~~（§18.68、色・範囲・その場で直す §18.74、箱の大きさ・複数の線への矢印 §18.80、折り返し・矢印ごとの色 §18.83、和文の禁則 §18.86）、
   ~~自動で合わせる（autoset）~~（§18.85）、~~XY~~（§18.89）、~~残光~~（§18.91）、~~マスクの試験~~（§18.94、手で描く多角形 §18.101、角を直す・記録に残す §18.104、丸ごと動かす・写す・辺に角を足す §18.107）。残る could: ~~測定の拡張~~（式の自分の項目 §18.106。E の Python の provider §18.113、W は後）、マーケット。
6. 2026-12-09 の見直し（§18.105）: まだの should は解析の拡張（画面の中で書く道）、タッチ（W のピンチ、長押しのメニューと範囲は入れた §18.108。パネルの部品の大きさ §18.115）、W のプロトコルでトリガ（WebUSB の取り込みが先）。could は測定の拡張（設計だけ）、動作の自動化、アナログのトリガ。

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
- proto/gui/README.md、proto/gui-web/README.md、proto/gui-iced/README.md、proto/gui-makepad/README.md、各試作の src（最初の版）
- crates/wireskein-view/src、crates/wireskein-gui/src、web/src、CHANGELOG.md の Unreleased（2026-12-08 の見直し）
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
