# wireskein-analysis/1: 役割の分かった取り込みデータのデコード結果

`wireskein decode CAPTURE --spec SPEC [--out FILE]`（CAPTURE は WireSkein のファイル、`.sr`、VCD、または追加した形式。Python では `wireskein.decode.decode_file(path, spec)`）がこの文書を書きます。保存して残すための形式で、データリポジトリに取り込みデータやそのテスト実行と並べて置き、wireskein の内部を知らないツールが後から読むことを想定しています。

`wireskein analyze` は取り込みデータに何が含まれているかを探し、証拠が裏付ける分だけを主張します。短いケース（転送が 1 回だけ）では主張するには証拠が足りず、主張は空になります。配線が分かっているときに欲しいのは、証拠が弱くても、その役割どおりのデコード結果です（verify も同じことをします）。`decode` はそれを出力し、あわせて信号がどれだけよく合ったか、analyze でも主張したかどうか、読めなかった所・見えなかった所を示します。

## 1. 指定（spec）

コマンドラインでは、バスだけのスペックを短く `--spec 'i2c(SCL,SDA) spi(clk=SCK,mosi=MOSI,cs=CS,mode=0) uart(RX,115200,8n1)'` と書けます。バスは `プロトコル(項目,...)` で、項目は線（`線`: 省けない役割の順に並べる。`役割=線`: どの役割でもよい）か、`params` の設定（`設定=値`。UART のボーレートとフレームの形式 `8n1` はそのまま書ける）です。プロトコルにない役割や設定はエラーです。文書の `spec` には、下の JSON の形で入ります。`analyze --require` のバスと線も同じ書き方です。

```json
{"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}},
           {"protocol": "spi", "pins": {"clk": "SCK", "mosi": "MOSI", "miso": "MISO", "cs": "CS"},
            "params": {"mode": 0}}],
 "lines": ["DRDY"],
 "devices": ["i2c/**"],
 "depth": "device"}
```

| キー | 意味 |
| --- | --- |
| `buses[].protocol` | アナライザーの名前（`i2c`、`spi`、`uart` など） |
| `buses[].pins` | 役割 → チャンネル名。すべてのピンが取り込みデータに存在しなければならない（なければエラー）。デコードにはちょうどこのピンの組み合わせのものを使う。アナログチャンネルはロジックとして読む（`thresholds`） |
| `thresholds` | 省略可。`{NAME: V または [LOW, HIGH]}`: アナログチャンネルをロジックとして読む電圧（2 つ書くとヒステリシス付き）。コマンドラインの `--threshold NAME=V` も同じ意味で、こちらを優先する。書かなければ、指定（spec）に名前のあるチャンネルはサンプルから見つけたしきい値で読む（`thresholds_found`、§2.1）。サンプルに 2 つの電圧レベルがないチャンネルはエラーになる。名前のないアナログチャンネルは読まない |
| `buses[].params` | 省略可。ヒントとして渡す（`uart` の `baud` など）。`uart` では `baud` を書く。設定を見分けるには通信が少なすぎる線（1 バイトだけ、同じバイトの繰り返し）も読めるようになる。`data_bits` と `parity` がなければ 8N1 で読む。1-Wire はリセット 1 回（デバイスの応答の有無は `presence`）、DALI は 1 フレーム、PS/2 は 1 バイトから読む。`spi` では、`mode`（0〜3）でサンプリングエッジを決める。省略すると信号からモードを読み取る（capture-test-guide §4.5。信号だけでは決まらないほど短ければ、データの変わり目から遠いほうのエッジ、データが変わらなければ立ち上がりで読む）。CS がアクティブ High なら `cs_active`。`bit_order`（既定の `msb` か `lsb`。ランダムなデータからは判別できない）、`freq_hz`（期待するクロック。レートに対して速すぎれば、`given_hz` 付きの `undersampled` として示す。§3.1）。データ線は `mosi` / `miso`。`data0` / `data1` もどちらの順でも受ける。バス同士で信号線を共有してよい: CS ごとにターゲットがつながった 1 本の SPI バスは、ターゲットごとに 1 つのバスとして書き、CLK、MOSI、MISO はそのすべてに書く（§3.3）。`i2c` では、`freq_hz`（SCL の周波数）で、1 つの遅いエッジがしきい値を横切る点がどこまで散らばってよいかを決める（その半周期の 1/3、最大 1000 ns、t_r。省略すると各エッジの周りのクロックから測る。5 MS/s 未満では行わない）。I2C は常に I2C の入力が見るとおりに読む: 50 ns（t_SP）より短いパルスは除く（ただし、クロックが来るべき位置にあり前後に完全な Low がある SCL の High は除かない。遅い立ち上がりで短く切られたクロックで、デバイスはクロックとして受け取っている）。しきい値を何度も横切る遅いエッジは、最後の変化で 1 回の変化として読む（これで何かが変わった場合は `params.deglitch` が `i2c_input`） |
| `split` | 省略可。長い区画を分割して読む方法（[長時間の取り込み](long-captures.ja.md) §3）: 辞書、`"key=value,..."`、または `"off"` |
| `buses[].layers` | 省略可。最終の層に加えて `result` に出す下位の層の名前（`bits`: すべてのサンプリングエッジ `t` とその値。`frames`。SWIO の `pulses`: パルスごとの開始・幅・短 / 長。`*`: すべて） |
| `buses[].idle_s` | 省略可。これより長く離れた信号の動きは別のバーストとする（§3.3）。既定はそのバスの 16 ビット時間、ビット時間のないバスでは 1 ms |
| `lines` | 変化として残すチャンネル（DRDY、INT など） |
| `devices` | バス上で試すデバイス定義（`analyze --devices` と同じ） |
| `depth` | 結果をどの層まで出すか: `transport`、`frames`、`protocol`、`device`（既定） |

コマンドラインでは、ここにないキーや、`buses` も `lines` もない指定はエラーになります。プロトコルにない設定を `params` に書くと、標準エラー出力で知らせ、結果は変わりません。

## 2. 文書

```json
{"format": "wireskein-analysis/1",
 "wireskein": "...",
 "spec": {...},
 "capture": {"file": "c0001.wireskein", "sha256": "...", "id": "...", "tick_hz": [1000000, 1],
             "complete": true, "layout": "timeline", "parts": 1},
 "parts": [{"part": 0, "ticks": 8192, "tick0": 0, "start_ns": 6061908000,
            "buses": [...], "lines": [...], "undeclared": [...], "claims": [...]}]}
```

| キー | 意味 |
| --- | --- |
| `format` | `"wireskein-analysis/1"` |
| `wireskein` | 書いた版。後の版のほうが同じ取り込みデータをよりよくデコードできることがあるので、作り直せるよう取り込みデータを残しておく |
| `spec` | 実際に使った指定。既定値を補ったもの: `lines`（`[]`）、`devices`（なければ null）、`depth`、各バスの `params`（`{}`）。`thresholds` と `split` は書いたときだけ |
| `capture.file`、`sha256`、`id` | どの取り込みデータか（ファイル名、バイト列のハッシュ、取り込みデータの ID） |
| `capture.tick_hz` | 1 秒あたりの tick 数（分子と分母） |
| `capture.complete`、`lost` | 取り込みデータのものと同じ（wireskein-format §3.4）。データが欠落した取り込みデータは失敗であり、取れた区画の結果は参考として残す |
| `capture.layout`、`parts` | 区画の並べ方と、その数 |
| `parts[]` | 区画ごとに 1 項目。隙間なく続く区画の連なりは 1 つとして読み、1 項目にする（wireskein-format §3.4）。解析は隙間をまたがない。変化の数が分割設定の `max_edges` より多い区画は分割して読み、`split` が付く（[長時間の取り込み](long-captures.ja.md) §3.2） |

単位: tick（`s`、`e`、`t`、`tick`、`*_ticks`、`lines[].edges` の要素。それ以外の `edges` は変化の回数）はすべて、区画の tick 0 からの取り込みデータの tick（`capture.tick_hz`）を数えた整数です。ただし `scl_low_ticks` は中央値なので数値（小数のこともある）です。`_ns` で終わるキーはナノ秒、`_hz` はヘルツ、`_s` と `analysis_seconds` は秒です。バイト列は小文字の 16 進文字列です。

### 2.1 区画

| キー | 意味 |
| --- | --- |
| `part` | 番号（0 から。区画の連なりでは最初の区画の番号） |
| `parts` | 区画をつないだ連なりのとき、最初と最後の区画の番号。tick は最初の区画の tick 0 から、ほかの区画をまたいで続く |
| `ticks` | 長さ（tick 数）。以下の tick はすべて、この区画の tick 0 から数える |
| `tick0` | 最初の区画の tick 0 からどれだけ後に始まるか（timeline のとき） |
| `start_ns` | この区画の tick 0 の、プローブの時計での時刻（取り込みデータにあるとき）。tick `s` の時刻は `start_ns + s / tick_hz` 秒 × 1e9 |
| `start_uncertainty_ns`、`boot_id` | 取り込みデータの区画にあればそのまま（wireskein-format §3.3） |
| `buses[]` | 指定のバスごとに 1 項目、指定の順（§3） |
| `lines[]` | `{"pin", "initial", "edges"}`: 区画の前のレベルと、各変化の tick |
| `undeclared[]` | 指定にないピンのうち変化したもの: `{"pin", "edges", "s", "e", "bursts"}`（1 ms より離れたものは別のバースト。分割して読んだ区画では `s` と `e` が null のことがある） |
| `split` | 分割して読んだ区画: どう分割したか（[長時間の取り込み](long-captures.ja.md) §3.2） |
| `thresholds_found` | 電圧の指定なしでロジックとして読んだアナログチャンネル: `{NAME: [LOW, HIGH]}`。その区画のサンプルから見つけたしきい値（ずっと変化のない区画では、最初に見つかった区画のもの） |
| `claims` | 指定にないピン上の analyze の主張。参考用（`analyze` のエクスポートと同じ形）。なければ省く |

## 3. バス

```json
{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"},
 "decoded": true,
 "params": {"sample_edge": "rise"},
 "fit": {"score": 0.0647, "claimed": false},
 "result": {"transactions": [{"s": 211, "e": 301, "addr": 80, "rw": "write", "addr_ack": false, "bytes": "",
                              "acks": [], "start_cond": "S", "end_cond": "P", "scl_low_ticks": 6.0,
                              "scl_waits": []}]},
 "uninterpreted": [],
 "idle_ticks": 160}
```

### 3.1 decoded、params、fit

- `decoded`: このピン上にこのプロトコルとしてデコードできるものが何もなければ `false`。そのとき `result` は空で、ピン上のバーストはすべて未解釈になります。黙って省かず、そう明示します。
- `roles_unknown`: クロックのあるプロトコル（I2C、SPI、RVSWD）に、そのプロトコルにない役割を渡したとき（RVSWD に `swdio`。RVSWD の役割は `clk`、`dio`）の `{"given": [...], "roles": [...]}`。そうした役割はヒントにならず、バスは信号線だけから見つかる所でしか読まれません。1 本のピンを 2 つのプロトコルで指定したバスは、それぞれ読みます（別々に解析）。
- `reads_as`: `decoded: false` のバスと、analyze なら主張せず、線の変化の半分より多くが読めていないバス（SPI のクロックとデータが逆など）について、何も指定せずに読むとその信号線が何として読めるか。`[{"protocol", "roles", "verdict", "params"}, ...]` で、その線だけで確定または有力になったバスです。SCL と SDA を逆に指定した、UART のボーレートが実際と違う、といった間違いがここでわかります。何も見つからないときと、分けて読んだパートにはありません。
- `params`: デコーダーが選んだもの（サンプリングエッジ、UART のボーレートなど）。UART の文字の最後のビットがほかのビットのパリティになっている場合は `parity`（`even` か `odd`）と `data_bits` があり、バイトはパリティを除いた値です（7 データビット + パリティは、パリティなしの 8 ビットと同じ長さ。`L` はスタートビットとストップビットを含む文字のビット数）。0 を短いパルスで送る UART（赤外線の IrDA、KNX のバス）には `pulses`（`irda` か `knx`）とパルスの長さ `pulse_s` があり、文字はそのパルスが表す元の UART のものです。ここと §3.2 に挙げたキーが形式で定めたもので、それ以外はエンジン固有のキーでエンジンによって異なります（§5）: Python のエンジンは I2C のバスに `sample_edge` と `declared` を、Rust のエンジンは `deglitch` を出します。
- `fit.score`: 信号がどれだけよく合ったか（0〜1、analyze の点数）。短いケースでは低くなります: 測っているのは証拠の量で、正しさではありません。
- `fit.claimed`: analyze が単独で探した場合に、まさにこのデコード結果を主張したかどうか。主張する場合は `fit.verdict` にその判定（`confirmed` / `likely` / `ambiguous`、確定 / 有力 / あいまい）が入ります。

- `reading`: バスがどれだけ読めたかを、対処の判断に使える回数で示します（[上手に取り込むには](capturing.ja.md)）: `frames`（フレーム単位で読めた数）、`ok`（そのうちチェックが通った数）、`unanswered`（どのターゲットも応答しなかったフレーム）、`restored`、`repaired`（失われたクロックを補って読んだフレーム、グリッチのクロックを除いて読んだフレーム）、`unread` と `unread_edges`（どのフレームとしても読めなかった範囲と、その変化の数）、`empty_selections`（その数。下記）、`rate_ok`（どのクロック速度も十分なサンプリングレートで取れている）。`clk` の役割を持つバス（SPI、RVSWD、SWD など。クロックが `scl` の I2C は含まない）では、さらに `glitches`（クロックの半周期がそこまで短くならないほど遅い所での、クロックの 1 サンプル幅のパルス）と `ringing`（データ線 → クロックが遅くどのビットもそこまで短くならない所での、3 サンプル未満のパルス。クロック以外のすべての信号線で、CS も含む）、それらを数えた対象の変化の数（`clock_edges`、`data_edges`）とそのうちの該当する変化の数（`glitch_edges`、`ringing_edges`）、その割合 `glitch_share`、`ringing_share`（データ線 → 割合）があり、どれかが 1 % を超えると `noisy` が付きます。これはノイズ、反射、隣の信号線のクロストーク、グラウンドが遠いことなどを示します。回数は取り込みデータが長いほど増えるので、判断には割合を使ってください。I2C ではさらに `same_sample`: SDA が SCL のエッジと同じサンプルで変化した回数（セットアップ時間かホールド時間が 1 サンプル未満。存在しない START や STOP として読まれることがある。コントローラーの波形の問題か、それに対してサンプリングレートが低すぎる）。どのバスにも `line_changes`（信号線 → `changes`、最後の変化の tick `last`）があり、該当する場合は `stopped`（`line`、最後の変化の `tick`、`others_after`: その後にバスのほかの信号線が、休みをはさんで 16 回以上変化したのに動かなかった信号線。最後に動いた転送の残りの間だけ静かなものは含みません）と `oscillating`（`line`、`s`、`e`、`changes`: 直前の変化から 2 サンプル以内の変化が 1000 回以上続いた）も付きます。どちらも動作中のバスではなく、入力の張り付きや発振、信号線の外れを示します。プローブが信号線にフィルターを掛けたと取り込みデータにあれば、これらと一緒に `glitch_filter_ns` も付きます（グリッチフィルターは、遅くノイズの多いエッジで張り付いたり発振したりすることがある）。analyze の主張にも、`clk` の役割を持つものには `unread` を除いて同じものが付きます（RVSWD と SWIO の主張には `unread` も付く）。I2C と UART の主張には付きません（下のキーだけが付く）。分割して読む場合、回数は各分割単位でそれぞれの tick で数えて合計します。止まった信号線かどうかは、最後の変化より後の分割単位で判断します。フレームを切り出してから読むリーダーによる analyze の主張には、さらに `framed`（切り出したフレームの数。RVSWD: アイドルの間のクロックのバースト。I2C: START から STOP または繰り返し START まで。取り込みデータが途中で終わるものは除く。UART: スタートビットから始まる文字。SPI: チップセレクトの窓、セレクトがなければクロックのバースト。取り込みデータの始まりや終わりにかかる窓（バーストなら、どちらかの端からクロックの半周期の 4 倍以内にあるもの）は除く）、`fit`（そのうちプロトコルのフレームに合い、読めた数。RVSWD はいずれかの形式の長さ、I2C は 9n か 9n + 1 クロック（NACK の後だけクロックを 1 つ余分に出すコントローラーでは、9n + 2 も）、UART はストップビットの位置にストップビットがある、SPI は 8n 回のサンプリングエッジ）、RVSWD と I2C では `bit_coverage`（RVSWD: フレーム内のビットのうち読みで説明できた割合。I2C: 最初の START か STOP 以降の SCL のクロックパルス（前の Low と後の High がどちらもフレーム内の中央値の半分以上ある立ち上がり。スパイクは除く）のうち、数えたフレームの中にあるものの割合。閉じない START は、SCL が取り込みデータの終わりから半周期の 4 倍以内まで動いていれば（取り込みデータで切れた転送）除き、そうでなければそのパルスはどのフレームにも入らない: START / STOP を見失った所で動くクロックは読めていないものとする。0〜1）が付きます。RVSWD と SWIO の主張には `dm_checked` と `dm_broken` が付きます: デバッガの一連のメモリーアクセス（aampostincrement 付きの Access Memory コマンドで、autoexec により data0 へのアクセスごとに再実行されるもの）のうち、次のアドレスを書き込んだか読み戻したものの数と、そのアドレスが一連のアクセスで到達するはずのアドレスと異なるものの数（途中までしか読まれなかった、またはまったく読まれなかったバースト、失われた読み出しや余分な読み出し）です。上位の読みが読んだ内容をチェックできる主張には `upper_checked` と `upper_broken` が付きます: 行ったチェックの数と、通らなかった数です。SPI 上の SD（`sd`）: カードがチェックするコマンドの CRC7（CMD0 と CMD8、CMD59 で CRC を有効にした後はすべてのコマンド）と、CRC が有効な場合はデータブロック全体の CRC16。バスに合ったデバイス定義（`identified` か `consistent`）: 表に載っているかどうかの各コマンドと、その応答の各 CRC。いずれか（フレームの適合、ビットの説明、一連のアクセスの整合、上位のチェック）が 95 % 未満なら、点数にかかわらず主張は最高でも `likely` になります（[設計](design.ja.md) §3.3）。
- `empty_selections`（CS のある SPI）: `[{"s", "e"}]`。選択期間（CS がアクティブレベルの間）のうち、その中でバスのほかの信号線が変化しなかったもの。その CS の変化は未解釈にはしません。
- `clock_speeds`（`clk` の役割を持つバス）: 読めたフレームから求めたクロック速度（フレームごとの `period_ns` と `high_ns` は、そのクロックの中央値なので反射によるグリッチは数に入らず、フレームに付いている）。周期がある速度の最速の 1.25 倍以内にあるフレームは、どこにあってもその速度とします。速い順に、各速度の `period_ns`、`freq_hz`、`high_ns`、`low_ns`（中央値）、`frames`、`s` と `e`（最初のフレームの始まり、最後のフレームの終わり）、`rate_ok`: High か Low が 3 サンプル未満なら false（High が 2 つのサンプルの間に収まってクロックが失われることがある）。デバッガは途中で速度を変えます（WCH-LinkE はゆっくり接続してから高速に読む）。
- `undersampled`: サンプリングレートに対して速すぎる速度（`rate_ok` が false）があるとき: `clock`、`rate_hz`、`frames`（その速度で読んだフレームの数）、`period_ns`、`high_ns`、`low_ns`（そのうち最も厳しいもの）、`least_rate_hz`（High と Low の短い方に 3 サンプル入る: クロックを失わない）と `best_rate_hz`（5 サンプル: 対称なクロックなら 1 周期に約 10 サンプル）。どちらもこのレートで測った High と Low から求めます。`restored`（失われたクロックを補って読んだ RVSWD のフレームの数）。レートに対して速すぎるのがヒントの期待するクロック（SPI のバスの `freq_hz`）のときは `given_hz` が付き、High と Low はその周期の半分です。クロックが 1 つ足りないフレームは、読みが 1 つに決まる場合だけ読みます（クロックが失われた可能性のある、同程度にありそうなどの位置で補っても同じビットになり、チェックも通る場合）。それ以外は読めなかったものとします。`decode` と `analyze` は標準エラー出力にもその旨を出します。

### 3.2 result

analyze のエクスポート（`--mode final`、`depth` まで）の層で、tick は区画の tick 0 から数えます:

| プロトコル | 層 |
| --- | --- |
| `i2c` | `transactions`: `s`、`e`、`addr`、`rw`、`addr_ack`、`bytes`（16 進）、`acks`、`start_cond`（S / Sr）、`end_cond`（P / Sr / null: 区画の終わりで未完了）、`scl_low_ticks`、`scl_waits`（`[{after_word, bit, ticks, s}]`）、`restored`（Python のエンジンのみ、§5。補ったクロックの tick: 遅い立ち上がりで 1 サンプルより短く切られたもので、読みが 1 つに決まる位置に置く）。区画の終わりで切れたトランザクションには `complete: false` と `pending_bits`。クロックが 1 つ足りず、中に SCL のウェイトがあるトランザクションも同様で、`clock_lost`（ウェイトの tick: クロックを引き延ばすターゲットを待ちきれなくなったコントローラーが、見えないクロックを出した。ウェイト中のどこかは分からないので、その後のビットを両者が別々に数えた可能性がある）を付ける: ウェイトが入るワード（またはその直前のワード）以降は読まず、そのビットはサンプルしたまま `pending_bits` に入れる。`end_cond` はそのまま |
| 独自のプロトコル（[プロトコルの追加](protocols.ja.md)） | バスの下にその名前で: `{"messages", "checks_passed", "checks_failed"}`。チェックが通ったときに出し、そのときはそれがバスの最終の読みになる |
| `spi` | `transfers`: `s`、`e`（最初と最後にサンプルしたビット）と、データピンごとのバイト（16 進、チャンネル名の下）。記録の前から始まっていた転送は、終わりのほうからバイトに区切り、`s` は最初のそろったバイトの最初のビット。SD コマンドが読めた場合は横に `sd`（capture-test-guide §4.8）: `s`、`e`、`cmd`（`CMD17`、`ACMD41`）、`arg`、`r1`（null なら応答なし。8 バイト待っても応答がなければ `answered: false`）、`resp`、`ncr`、`crc_ok`、`blocks`、そして何をしてどうなったかの `text`（`CMD8 check voltage: ok`、`ACMD41 start: ready`、`CMD17 read block 0`、`CMD0 reset: no answer`）。一度も応答しないカードは、問い合わせだけで読む: CMD0 があり、すべてのコマンドの CRC7 が合っていること。CS がある場合は `modes`: SCK のアイドルレベルに合う 2 つのモードそれぞれについて `readable`（そのサンプリングエッジでどのデータ線も変化しない）と、そのモードで読んだ `bytes`（MSB から）。`modes_ok` は読めるモード。読めるモードが 1 つならモードが決まる。読めるモードが複数でもバイトが同じなら区別する必要はない。`params.load` は、入力用のシフトレジスター（74HC165、CD4021）の、転送の前ごとに入力を取り込むパルスの線。最初のビットは最初のクロックの前から出ていて、データは `miso`。役割は `clk`、`cs` と、向きで名付けたデータ線 `mosi`（コントローラーの線: もう一方の線が最初のバイトの間止まったまま自分だけが動く転送が、転送の過半で、しかも 2 本の乱数の線から偶然に出るのは 1 % 以下というほど多い線、またはデバイス定義がコマンドを読んだ線 `command_pin`。1 つのバスのセレクトごとの相手は、全部の転送から同じ名前を付ける）と `miso`。どちらでも決まらなければ線の名前（`MOSI`、`MISO`、`DI`、`DO` など。`params.direction: "names"`）で決め、名前からも分からなければ `data0` / `data1` のままで `params.direction: "unknown"`。液晶などの、コマンドとデータを分ける線（D/C、RS、A0）は `dc`: コマンドのバイトの間は Low（`00`）、続くデータの間は High（`ff`）、という組が 2 回以上ある線。送られた側の線が `mosi`。表示器にチップセレクトがないときと、データの前にコマンドがいくつも続くとき（小さな OLED）は、送られた内容が表示器のコマンドとして読めた場合だけ `dc` になる。`dc` のバイトも、ほかのデータピンと同じように `transfers` に入る。3 線式の液晶にはこの線がなく、バイトの前の 1 ビットで区別する。チップセレクトの窓のクロック数が 9 の倍数で、それが 3 回以上あるとき（I2C のクロックは除く）はそう読む: `params.word_bits: 9`、`params.dc: "first_bit"`。`transfers` にはその 1 ビットを除いたバイトと、横に `dc`（`00`、`ff`）、`words` にはそれぞれ `dc`（0、1）が入る。シリアルフラッシュのバスで、2 本か 4 本のデータ線を使うコマンド（dual、quad SPI）があるもの（`params.commands: "flash"`。Rust のエンジンだけ）は、コマンドごとに読み、最終の読みは `commands` になる: `s`、`e`、`command`（16 進。コマンドを前に 1 度だけ送る連続読み出しにはない）、`name`、`lines`（`"1-4-4"`: コマンド・アドレス・データの線の数。その部分がなければ 0）、`address`、`mode`、`data`（16 進。全部の線からまとめたバイト）、`ok`（クロックの数がコマンドの求める数と違えば `false`。コマンドが読めなかったところは `s`・`e` と `ok: false` だけ）。`phases` は各部の位置: `s`、`e`、`kind`（`command`、`address`、`mode`、`dummy`、`data`: 1 バイトずつ）と、`value`（16 進）か `clocks`。範囲は、最初のクロックの手前の中間から、最後のクロックの後の中間まで。データ線は IO0〜IO3 で、`data0`〜`data3`（2 本なら `mosi` と `miso`）。`params.unordered` は、順番を決めるものが記録の中になかった線（1 本だけで答える部分、続き番号のアドレス、チャンネル名のどれもない）の名前。チャンネルの並びのとおりとして読んでいて、それが合っていれば `data` も正しい |
| `uart` | `params` には `baud`（いちばん多くの文字の速度）が入る。途中で速度が変わる線では、`bauds` に、それぞれの速度を出てきた順に 1 回ずつ入れる（`[74880, 115200]`。ブート ROM とプログラムなど）。`nmea`（チェックサムが通った GPS のセンテンス: `s`、`e`、`sentence`、`text`。`text` は時刻と場所で、`GGA 12:00:00 48.11730 N 11.51667 E, 8 satellites, 545.4 m` のように出る。言葉にできない種類は元のまま）、`modbus_rtu`（CRC が通ったメッセージ。Modbus ASCII なら LRC が通ったもので、`ascii: true` が付く: `s`、`e`、`unit`、`function`、`kind`（`request` / `answer`。ファンクションから決められないものにはない）、`error`（断られたときのコード）、`bytes`（CRC も含む）、`text`。`text` は `unit 1: read holding registers 0 to 2` や `unit 1: holding registers 0 to 2 = 17, 4, 65535`）、`midi`（31250 baud のときだけ: `s`、`e`、`channel`（1 から）、`bytes`（省かれた最初のバイトを補ったもの）、`text`。`text` は `ch 1 C4 on, velocity 100` のように出る。ノート 60 が C4）、`rc`（ラジコン受信機のフレーム。SBUS、iBUS、CRSF: `s`、`e`、`kind`、`channels`（送られたままの値）、SBUS がそう知らせているときの `lost` と `failsafe`、`text`。`text` ではチャンネルを us に換算し、`SBUS: 1500 1200 ... us, failsafe` や `CRSF: link: quality 99 %, -60 dBm, SNR 9 dB` のように出る）、`modules`（線につながったモジュールのフレーム。§3.4: `s`、`e`、`module`、`text`、測定なら `values`）、`lines`（テキストの行。文字列で、tick はない。区切り方と時間は表の後）または `bytes`（`{"s": [...], "hex"}`。9 データビットなら `hex` は各文字の下位 8 ビット、`bit8` は 9 ビット目を順に `"0"` / `"1"` で表したもの: マルチドロップではアドレスフラグ）: 最終の読みは、この順で最初に読めたもの（GPS のセンテンスはテキストの行ではなく `nmea` になる）。`--mode all` ではさらに `chars`（`s`、`value`、`ok`: 文字ごと。値はデータビットだけ。パリティの合わない文字には `parity_ok: false` が付く）、`blocks`（`s`、`e`、`unit_samples`: 1 つのビット時間で読んだ範囲と、そのビット時間のサンプル数）、`breaks`（その tick） |
| `can` | `frames`: `s`、`e`、`id`、`ide`（1: 拡張 ID）、`dlc`、`data`（16 進。DLC が示すバイト。CAN FD では最大 64）、`ack`、`ok`。CRC は合ったが、その後でエラーフラグに切られたフレームは `ok: false` で、切られた場所 `error` が付く（`ack_delimiter`: 誰も ACK を返さず、送ったノード自身が切ったもの。`eof`: フレームの終わりで切られたもの）。`errors`（あるときだけ）: CRC より前でエラーフラグに切られたフレーム。`s`、`e`（フラグの終わり）、`ok: false`、`error`（どこまで読めたか: `arbitration`、`control`、`data`、`crc`）、それより前に読めていれば `id` と `ide`。CAN FD のフレームにはさらに `fd: true`、`brs`、`esi`、BRS がある場合は `data_ratio`（データフェーズのビットレートの公称ビットレートに対する比）。車の診断のフレーム（OBD-II 用の ID: `7DF`、`7E0`〜`7EF`、`18DB33F1`、`18DAxxF1`、`18DAF1xx`）には、問い合わせや返事を言葉にした `text` も付く（`engine speed?`、`engine speed 1726 rpm`、`stored codes: P0133`、`refused: read data, out of range`。VIN のように数フレームに分かれたものは最後のフレームに付く）。値があれば `values`（`name`、`value`、`unit`）も付く。FD のフレームがある信号線には `params.fd`、`bitrate`、`data_bitrate`（フレームが切り替わる先のビットレート） |
| `dali` | `frames`: `s`、`e`、`kind`（`forward`: コントローラーの 16 ビット、`backward`: 制御装置の 8 ビット）、`data`（コマンドまたはアークパワーのバイト。応答）、フォワードフレームの `addr_byte` とその読み `to`（`short` / `group` / `broadcast` / `special`）、`address`、`selector`（`command` / `arc_power`）、`ok`。役割は `dali`。記録の端で切れたフレームには、読みの代わりに `complete: false` と `bits`（読めたビット数）が付く |
| `dcc` | `packets`: `s`、`e`、`bytes`（16 進、最後が誤り検出バイト）、`address`（1〜127。14 ビットのロングアドレスは `long` 付き、`broadcast`、`idle`。アクセサリデコーダーの先頭バイトは `accessory` 付き）、`ok`（誤り検出バイトと終端ビットが正しい）。役割は `track`。途中で記録が終わったパケットには `ok` の代わりに `complete: false` が付く |
| `cec` | `messages`: `s`、`e`、`initiator`、`destination`（論理アドレス。15: ブロードキャスト）、メッセージにあれば `opcode` と `data`（16 進、オペランド）、`acked`（すべてのブロックが応答された: 宛先指定のメッセージは受信側が 0 にし、ブロードキャストは 1 のまま）、`complete`（最後のブロックの EOM を確認した）。役割は `cec` |
| `lin` | `frames`: `s`（ブレーク）、`e`、`id`、`data`（16 進）、`ok`（シンク、ID のパリティ、チェックサムが正しい）、`checksum: "classic"`（データだけのチェックサム。LIN 1 の方式。付いていなければ ID も含む方式。診断のフレーム 3C と 3D はいつもデータだけなので付けない）、`answered: false`（どのスレーブも応答しないヘッダー。データはない）。途中で記録が終わったフレームには `ok` と `answered` の代わりに `complete: false` が付く（`data` は読めた所まで） |
| `dmx512` | `packets`: `s`（ブレーク）、`e`、`start_code`、`data`（16 進。スロット）、`ok`（スタートコード CC の RDM のメッセージだけに付く。チェックサムが合うか）。信号のパルス幅から求めたレートではなく規格の 250 kbaud で読んだ場合は `params.rate_given: "dmx512"`（スロットが同じ値ばかりだとレートが求まらない）。`params.idle` は信号線のアイドルレベル（1。RS-485 の反転側の信号線では 0）。途中で記録が終わったパケットには `complete: false` が付く（スロットは読めた所まで） |
| `swd` | `packets`: `s`、`e`（最初と最後にサンプルしたビット）、`apndp`（`DP` / `AP`）、`rnw`（`W` / `R`）、`a`（A[3:2]）、`ack`（`OK`、`WAIT`、`FAULT`）、`data`（OK のときだけ）、`ok`。ラインリセットの後の DPIDR の読み出しに、どのターゲットも応答しないときは、`ack` が `NONE` で `answered: false` |
| `mdio` | `frames`: `s`、`e`（最初と最後にサンプルしたビット）、`op`（Clause 22: `W` / `R`。Clause 45: `ADDR` / `W` / `R` / `RINC`）、`phy`、`reg`（Clause 22）または `dev`（Clause 45 の MMD）、`data`、`ok`。Clause 45 の読み書きにはさらに `addr`（レジスター: そのポートとデバイスへの最後の `ADDR` で、`RINC` のたびに 1 進む。`ADDR` より前は省く）。どの PHY も応答しない Clause 22 の読み出し（ターンアラウンドもデータもすべて 1）には `answered: false` |
| `ps2` | `frames`: `s`、`e`、`data`（バイト）、`ok`（スタート、奇数パリティ、ストップ、ホストからデバイスへの通信ではアクノリッジが正しい）、`host`（true: ホストが送ったバイト。クロックの立ち上がりで読む。デバイスのバイトは立ち下がりで読む）、`text`（言葉にした内容。数バイトで 1 つのものは最後のバイトに付く。キーボードはキーの名前: スキャンコードセット 2、US 配列の呼び名で `A`、`A released`、`Up`。マウスは 1 回の報告: `left, x +5, y -2`。コマンドと返事: `set LEDs`、`ACK`、`LEDs: Caps`。キーボードともマウスとも言い切れないバイトには付けない）。役割は `clk` / `data` |
| `sdmmc` | `frames`（SD モードの CMD 線）: `s`、`e`、`dir`（`CMD` ホストからカード、`RSP` 48 ビットの応答、`R3` CRC なしの OCR、`R2` 136 ビットの CID / CSD）、`index` と `arg`（CMD / RSP）、`ocr`（R3）、`reg0`〜`reg3`（R2: CRC の前のレジスターの 120 ビット、32 + 32 + 32 + 24）、`ok`（CRC7 が正しい）。カードが入っていないとき（CMD0 から始まるコマンドに、応答が一度もない）は、各コマンドに `answered: false`。役割は `clk` / `cmd` |
| `sent` | `messages`: `s`、`e`、`tick_s`（同期パルスから求めたクロック tick）、`status`、`data`（データニブル）、`crc`、`ok`、`crc_kind`（`2010`: データの後にゼロのニブルを入れる推奨方式、`legacy`）。`params.data_nibbles`。役割は `data`。途中で記録が終わったメッセージには `crc` と `ok` の代わりに `complete: false` が付く（ニブルは読めた所まで） |
| `spdif` | `subframes`: `s`、`e`、`preamble`（`B`: ブロックの最初のフレームでチャンネル A、`M`: チャンネル A、`W`: チャンネル B）、`audio`（24 ビット: 補助 4 ビットと 20 ビットのサンプル、LSB から）、`v`、`u`、`c`、`ok`（偶数パリティが正しい）。役割は `data` |
| `swim` | `transactions`: `s`、`e`、`cmd`（`ROTF` / `WOTF` / `SRST`）、ROTF / WOTF では `count`、`addr`（24 ビット）、`data`（16 進。ROTF はターゲットの、WOTF はホストのバイト）、`ok`（すべてのフレームのパリティが正しく、アクノリッジされた）。役割は `swim`。途中で記録が終わったものには `ok` の代わりに `complete: false` が付く（`data` は `count` より短い） |
| `usb` | `packets`: `s`、`e`（パケットの最初の K と SE0）、`pid`（`SOF`、`IN`、`OUT`、`SETUP`、`DATA0` / `DATA1` / …、`ACK`、`NAK`、`STALL` など）、トークンの `addr` と `endp`、SOF の `frame`、データパケットの `data`（16 進、CRC16 は除く）、`ok`（CRC が正しい）、または `error`（`stuff`、`sync`、`pid`、`short`）。役割は `dp` / `dm`、`params.speed`（`low` / `full`）。最終の読みは `transactions`: `s`、`e`、`token`（`IN` / `OUT` / `SETUP` / `PING`、または `SOF` とその `frame`）、`addr`、`endp`、`data_pid` と `data`（データパケットがあれば）、`handshake`（`ACK` / `NAK` / `STALL` / `NYET`、あれば）。SETUP の 8 バイトは `setup` にも入れる（`bmRequestType`、`bRequest`、`wValue`、`wIndex`、`wLength`、`direction`、`type`、標準リクエストならその名前を `request`） |
| `usb_pd` | `packets`: `s`、`sop`（`SOP`、`SOP'`、`SOP''`、`Hard Reset`、`Cable Reset`）、`header`、`type`（`GoodCRC`、`Accept`、`PS_RDY`、`Source_Capabilities`、`Request`、`Vendor_Defined` など）、`id`、`power_role`、`data_role`、`spec_rev`、`objects`（データオブジェクト、各 32 ビット）、`ok`（CRC32 と EOP が正しい）、または `error`。役割は `cc`。途中で記録が終わったパケットには `ok` の代わりに `complete: false` が付く（ヘッダーと、全部読めたオブジェクトだけ） |
| `wiegand` | `frames`: `s`、`e`、`bits`（フレームの長さ）、`data`（送られた順のビット）、`value`（16 進）。26 ビットと 34 ビットのフレームには `ok`（前半の偶数パリティと後半の奇数パリティ）、26 ビットのフレームには `facility` と `card`。役割は `d0` / `d1` |
| `hx711` | `readings`（ロードセル用の変換 IC。HX711 のほか、HX710、ADS1232 なども同じ読み方）: `s`、`e`、`value`（24 ビット、符号付き）、`raw`（送られたままの 16 進）、`clocks`（25〜27）、`input`（その値の入力とゲイン。1 つ前の読み出しで指定されたもの。HX711 での呼び方で `A128`、`B32`、`A64`。最初の値にはない）、`next`（この読み出しのクロック数が次に指定するもの）、`ok`。クロックの High が 60 us 以上になると IC の電源が切れるので、その読み出しは `ok` が false で、起きたビット（0 から）が `off_at` に入る。`params.clocks`（最も多いクロック数）。役割は `clk` / `data`。1 本のクロックに何個もつないだもの（4 隅のはかりなど）は 1 つのバスになり、役割は `clk`、`data0`、`data1`、…、それぞれの値の `pin` がそのデータ線 |
| `caliper` | `readings`（デジタルノギス、ダイヤルゲージ、工作機械用のスケール。1 秒に何回か自分から送る）: `s`、`e`、`value`（単位は `unit` の `mm` か `in`）、`text`（`123.45 mm`。桁数は送られたとおり）。`params.format` は `24-bit`（よくあるノギスの 24 ビット。0.01 mm か 0.0005 インチ単位で、3 回以上の読みが必要）か `digimatic`（ミツトヨの 52 ビット）。トランジスターを通して反転した線なら `params.inverted`。役割は `clk` / `data`。Python のエンジンにはない |
| `joybus` | `frames`（NINTENDO 64 やゲームキューブのコントローラー。線は 1 本）: `s`、`e`、`command`（`INFO`、`BUTTONS`、`READ`、`WRITE`、`ORIGIN`、`RECALIBRATE`、`RESET`）、`data`（本体から送った内容、16 進）、`answer`（応答、16 進。応答がなければ省く）、`ok`（応答があったか）、`text`（`A + Start, stick 10, -10`）。`params.console` は `n64` か `gamecube`。役割は `data`。Python のエンジンにはない |
| `i3c` | `frames`（スタートから、次のスタートかストップまで）: `s`、`e`、`kind`（`command`: 全体か 1 つの部品への CCC、`give`: ENTDAA で割り当てたアドレス、`transfer`、`call`: 部品の側から始めたもの、`i2c`: 同じ線につないだ I2C の部品との通信）、`addr`、`rw`、`data`（16 進。コマンドを送る行では先頭がその番号）、`ok`（9 ビット目がすべて合っているか）、`text`（`all: RSTDAA`、`0x08 is given to 046a0000000b, BCR 44, DCR a0`、`0x08 read: 6c 33`）。最初の速さ（SDR）だけを読む。役割は `scl` / `sda`。Python のエンジンは読まない |
| `ssi` | `frames`（アブソリュートエンコーダーの位置）: `s`、`e`、`value`、`ok`（BiSS のチェックが合ったか）、`text`（`position 1000 of 8192`。BiSS では `, error`、`, warning` も）。役割は `clk` / `data`。`params` は `format`（`ssi`、`biss`）、`code`（`gray`、`binary`）、位置の `bits` |
| `hub75` | `frames`（LED マトリクスのパネル。上下の半分の 1 行ずつ）: `s`、`e`（ラッチの終わり）、`row`（上半分の行。下半分の行は `height / 2` を足した番号）、`upper`、`lower`（送った順に 1 画素 1 文字で、光っている色: 赤 `R`、緑 `G`、青 `B`、黄 `Y`、マゼンタ `M`、シアン `C`、白 `W`、消灯 `.`）、`ok`（ほかの行と同じ長さか）、`text`（`rows 3 and 11: 14 of 64 lit`）。`params` は `width`（1 行に送る画素数。つないだパネルの分も入る）と `height`。役割は `clk`、`lat`、`oe`、`a`〜`e`（行の番号、最下位から）、`r1`、`g1`、`b1`、`r2`、`g2`、`b2`。Python のエンジンは読まない |
| `sht1x` | `readings`（Sensirion の古い湿度センサー SHT10、11、15、71、75。I2C に似た 2 本線だが I2C ではない）: `s`、`e`、`command`（`temperature`、`humidity`、`read status`、`write status`、`reset`）、`raw`、`values`（`temperature` か `humidity`。データシートの 3 V の式で計算。5 V なら温度は 0.5 °C 低い。湿度は直前の温度で補正）、`text`（`25.9 °C`、`28.4 %`）、`ok`（センサーが応答しない `temperature: no answer`、測定が終わらない、検査値が合わない場合は false）。役割は `clk` / `data`。Python のエンジンは読まない |
| `parallel` | `transfers`（並列バス。8 本以上の線を、クロックやストローブが一度に取り込むもの）: `s`、`e`（最初と最後の値を取り込んだ所）、`words`（値の数）、`data`（値を並べた 16 進。1 つの値は、ビット数に足りるバイト数で書く。12 ビットなら `01a5`）。クロックが 8 回分休むか、CS が変わると、次の転送とする。値が有効な間を示す線（カメラの HREF、液晶の DE）があれば、役割 `en` として、その間の値だけを読み、有効になるたびに 1 つの転送とする。`params.data_bits`、`params.sample_edge`（`rise` / `fall`。線の変化から遠いほうのエッジ）、`params.en_active`（`en` が有効を示すレベル。`en` があるときだけ）。役割は `clk`、`data0`（最下位のビット）から上、取り込んであれば `cs`。線の順は、名前の終わりの番号（`D0`〜`D7`）、番号がなければ記録の順。ほとんど動かない線も、名前の番号から同じバスの線とわかれば入れる（`D0`〜`D5` が動いていれば `D6` と `D7`。クロックも同じ並びの名前なら、機材の付けた名前とみて入れない）。確かめる手がかりのないバスなので `likely` まで。8 本より少ないものは、ヒントで線を指定すれば読む（`clk`、`data0`…、`params.sample_edge`）。`--mode all` では `bits` と `words`（`s`、`e`、16 進の `value`）も出る |
| `sync_unknown` | `transfers`（クロックに合わせて動くが、どの種類とも分からないバス。`unknown-sync`）: `s`、`e`（最初と最後に読んだビット）、`bits`（ビット数）と、データ線ごとにその名前で読んだ値（16 進。先に来たビットが上位。12 ビットなら `1a5`）。どこで区切り、どちらのエッジで読んだかは `params`（`delimiter`: クロックの休み `gap`、`startstop`、`select`。`sample_edge`）。波形から見てそうだというもので、逆のエッジで読む部品なら 1 ビットずれる。一部を SPI として読め、その読み方で説明できない線が残るバスでは、`summary` だけ |
| `dshot` | `frames`（フライトコントローラーからモータードライバーへの指令）: `s`、`e`、`value`（16 ビット、16 進）、`throttle`（0〜2047。0 は停止、1〜47 はコマンド、48 以上が速さ）、`telemetry`（テレメトリーを求めているか）、`ok`（チェックサム）。`params.rate`（150、300、600、1200 kbps）。役割は `data`。待機が High の双方向 DShot は読まない |
| `ook` | `frames`（433 MHz の受信機の出力や送信機の入力に出る、リモコンやセンサーの符号。EV1527、PT2262 など）: `s`、`e`、`bits`（ビット数）、`data`（送られた順のビット）、`value`（16 進）。ビットはどれも同じ長さで High から始まり、High が短ければ 0、長ければ 1。`params.bits`、`params.bit_s`。役割は `data`。誤りを調べる符号がないので、同じ符号が 2 回以上送られたときだけ読む |
| `microwire` | `transactions`（シリアル EEPROM。93C46、C56、C66、C76、C86 とその仲間）: `s`、`e`、`op`（`READ`、`WRITE`、`ERASE`、書き込みの許可と禁止の `EWEN`・`EWDS`、全体の消去と書き込みの `ERAL`・`WRAL`、これらの後で IC が `do` に出す処理中の間は `BUSY`）、`addr`、`data`（16 進。`params.data_bits` ビットの値が `words` 個）、`ok`。`ok` が false で `op` のないものは、この幅のコマンドに当てはまらないクロック。`params.address_bits`（6〜11）と `params.data_bits`（16 か 8）はコマンドの長さから決める。役割は `clk` / `cs`（コマンドの間 High）/ `di` / `do`。1 本の線を両方に使っているときや `do` を取っていないときは `do` が出ず、取っていないときの読み出しには `data` がない。全体をバイト単位にそろえて送るものは `spi` として読む |
| `hd44780` | `messages`（4 本か 8 本のデータ線に直接つないだ文字液晶。1602、2004 など）: `s`、`e`、`command`、`text`（読める形。`"Hello"`、`row 2, column 1`、`clear` など）、文字（`TEXT`）とドット（`PIXELS`）では `bytes`（16 進）、`CURSOR` と `GLYPH` では `address`。`command` は `TEXT`、`PIXELS`、`CURSOR`、`GLYPH`（文字の形の登録）、`SETUP`、`DISPLAY`、`ENTRY`、`SHIFT`、`HOME`、`CLEAR`。`params.data_bits` は 4 か 8。役割は `e` / `rs` / `d4`〜`d7`。8 本では `d0`〜`d7`（1 行目に英数字だけを書いた記録など、一度も動かない `d7` は出ない）と、液晶に処理中かどうかを聞いているときの `rw`（答えの値は出さない）。どの線がどれかは、すべての並べ方を試し、液晶のコマンドと文字として最も筋の通るもので決める。同じくらい通るものがほかにあれば `likely` までで、データ線は記録での順とする。I2C の基板を通したものは `i2c` の `devices` で読む。8 本のときは、D0〜D7 が記録の順か、その逆の順に並んでいるものとして読む |
| `lcd8080` | `writes`（8 本のデータ線につないだ表示器。8080 のバス。WR の立ち上がりで 1 バイトを取り込み、D/C がコマンドとそれに続く値を分ける）: `s`、`e` と、`command`（コマンドの 1 バイト。16 進）か `data`（続く値をまとめたもの。16 進）。`params.data_bits` は 8。役割は `wr` / `dc` / `d0`〜`d7` と、取り込んであれば `cs`。どの線が D/C か、8 本のうち D0 が記録の先頭側か末尾側かは、バイトの中身で決める。どの並びでも表示器のコマンドにならなければ、候補を出さない。順番どおりでない配線は、ヒントで線を指定すれば読む。表示器への指示を言葉にしたものは、SPI と同じく `devices` に入る（MIPI のコマンドを使う ILI9341・ST7789 など、SSD1306、SSD1680） |
| `i2s` | `frames`: `s`、`e`、`left`、`right`（符号付き、`params.word_bits` ビット）。`params.format`（`i2s`、`left`、`right`: ワードがスロットのどこにあるかで、パディングから判断する。ワードがスロットを埋めていて判断できない場合は I2S とみなし、`format_assumed`）、`slot_bits`。WS が最初に変化する前のスロットは読まない。TDM（`params.format: "tdm"`。1 フレームに 1 回のフレーム同期と 3 つ以上のスロット）: `frames`: `s`、`e`、`slots`（フレームのワード、符号付き）。`params.slots_per_frame`、`slot_bits`、`word_bits`、`offset`（1: フレーム同期がアクティブになってから 1 ビット後に最初のスロットの MSB、DSP モード A。0: 同時、モード B）、`fs_active`（フレーム同期のアクティブレベル）、パディングが前にある場合は `justify: "right"`。パディングからスロット幅（32 ビット）やオフセット（1）が判断できない場合は `format_assumed` |
| `j1850` | `frames`（SAE J1850 VPW）: `s`、`e`、`bytes`（16 進、最後が CRC8）、`ok`（CRC8 が正しい）。`params.variant` は `vpw`。役割は `data` |
| `jtag` | `scans`: `s`（Capture ステート）、`e`、`type`（`IR` / `DR`）、`bits`、`tdi`、`tdo`（16 進。シフトした順のビットで、最初にシフトしたビットが最下位）。`params.ir_bits`（IR スキャンの通常の長さ）。TMS によって TAP のステートが確定する前のスキャンは読まない。2 線の cJTAG（IEEE 1149.7、OScan1）: 役割は `tckc`、`tmsc`、`params.cjtag: "oscan1"`、`scans` は同じ（OScan1 のオンラインアクティベーション後のサイクルから。TCKC の 3 サイクルで JTAG の 1 サイクル） |
| `rgb_led` | `frames`（リセットからリセットまでの 1 回の送信）: `s`、`e`（最後のビットの終わり）、`bits`、`data`（16 進。送られた順で、WS2812B なら緑・赤・青）。ロール `data`。`params.bit_s`。途中で記録が終わったフレームには `complete: false` が付く |
| `dht` | `readings`: `s`（ホストの開始信号）、`e`、`bytes`（16 進、5 バイト）、`checksum_ok`、`rh`（%）、`t`（℃）。`params.model`（`dht11`: 整数と小数第 1 位が別のバイト。`dht22`: 0.1 単位。AM2301/AM2302/AM232x、RHT03 も同じ） |
| `onewire` | `resets`: `s`（リセットの立ち下がり）、`e`（最後のスロットの終わり）、`reset_ticks`、`presence`、`data`（16 進。リセットの後のバイトで LSB から。読み出しスロットは運んだビットとして読む）、`text`（その意味: `skip ROM, convert temperature`、`match ROM DS18B20 28ff641e8d1603bd, read scratchpad: 25.0625 °C`。知らないコマンドならバイトのまま）。バイトの中にあれば `rom`（16 進）、`checksum_ok`（ROM と温度計のスクラッチパッドの CRC）、`values`（`[{name, value, unit}]`。DS18B20 とその仲間の温度）も付く。`params.speed`（`standard` / `overdrive`）。標準速度で Overdrive Skip / Match ROM を送った後は、`overdrive_after_bits`（切り替え前に読んだビット数）と、その後のリセットに標準の長さのリセットが来るまで `speed: "overdrive"`。バイトの途中で記録が終わったリセットには `complete: false` が付く。デバイスが応答する前に記録が終わったときは、`presence` もない |
| `ir_nec` | `frames`（NEC フォーマットの赤外線リモコンの符号。実験的）: `s`、`e`、`repeat`（ボタンを押し続けている間のもの。符号は持たない）、`bits`、`addr`、`ext`（16 ビットのアドレス）、`cmd`、`cmd_ok`（コマンドとその反転が合う）。途中で記録が終わった符号には `complete: false` が付き、`addr` と `cmd` はない |
| `rvswd`、`swio` | WCH のデバッグ用トランスポート（2 線と 1 線）。その上の層は RISC-V のもので、どちらでも同じ。`dmi`: 運ばれた RISC-V の DMI アクセスで、`s`、`e`（RVSWD: フレームの最後のサンプリングエッジ）、`op`（`R` / `W`）、`addr`、`reg`（RISC-V Debug Specification 0.13 でのレジスター名。仕様外の WCH のレジスターは `wch_7c`〜`wch_7f`、どちらでもないアドレスは null）、`data`、`ok`（フレームのチェックが通った）。RVSWD ではさらに `form`（`short`: WCH の 52 ビットのフレーム、`long`: CH32V103 が受け付ける 85 クロックのフレーム）と `status`（long 形式での DMI の結果。0 は完了、2 は失敗、3 はビジー）、どのターゲットも応答しなかった long のフレームには `answered: false`（その `data` と `status` は null: 要求されただけで実行されていない）。RVSWD ではさらに `bits`（フレームのビットを don't-care のものも含めてサンプルしたまま。フレーム同士をビット単位で比べるため）、`period_ns`（クロックのサンプリング間隔の中央値）、`fields`（フレームのフィールドを名前ごとにビット列で: short は `addr rw header_parity park ctl data data_parity park2 status pad stop` と `header_parity_ok` / `data_parity_ok`。バーストは `header`、`aux`（ワードごとの 6 ビット）、`trailer`。long は `host_addr host_data op bit41 target_addr target_data status bit83 last`）、`repaired`（どの形式にもない長さのフレームを、グリッチのクロックを除いて読めた場合の、除いたクロックの tick）、`restored`（形式より 1 クロック足りないフレームを、2 つのサンプルの間で失われたクロックを補って読めた場合の、その推定 tick: `undersampled`、§3.1）。SWIO ではさらに `fast`（data0 を連続して読む 33 パルスのフレーム。data0 の読み出しの後でだけ採用する。LinkE が接続前に送るような単独の 33 パルスのバーストは未解釈）、`space_ns`（パルス間のアイドル時間の中央値。ビットによらず同じ）、`pitch_1_ns` / `pitch_0_ns`（1 の後と 0 の後の、パルスの始まりから次のパルスの始まりまでの中央値。パルスの Low と間隔の和なので、0 の方が長い）、`short_median_ns` / `long_median_ns`、そしてフレームのパルスを短い（1）Low と長い（0）Low の境界（`params.split_ns`。信号線のパルス幅の 2 つのクラスタから決める）と比べた値: `short_max_ns`（短い Low のうち最長のもの）、`long_min_ns`（長い Low のうち最短のもの）、`rw_low_ns`（R/W ビットの Low。長い Low が縮んで境界を越えると、読み出しが書き込みに変わる）、`rw_gap_ns`（R/W ビットの終わりから最初のデータパルスまで。ターゲットが応答する読み出しの方が長い）。応答のあった long のフレームには `answer_delay`（`median`、`max`）: ターゲットが SWDIO をエコーするビットに切り替えた時点を、そのビットの前の立ち上がりエッジからのクロック周期数で表したもの（0〜1 なら間に合っている。1 を超えるとサンプリングされるエッジより後）。エコー（ホストのアドレス、書き込みではその後のデータ）が変化する所で測る。`answer_delay_ns` は同じものを ns で表したもの。中央値が 1 を超えると `late: 1`（応答が 1 クロックずれた: 読んだビットはターゲットのものではない。CH32V103 はリセット中にときどきこうなる）。`dm`: デバッガが hart に対して行ったことを RISC-V の Debug Module から読んだもの（抽象コマンドと、プログラムバッファーで実行したプログラム。データレジスターがメモリーのどこにあるかは hartinfo から、なければプログラムから推定する: 最も多くのメモリーを読むアドレス）: `op`（`MEMR` / `MEMW` / `REGR` / `REGW`。データレジスター以外のレジスターのバーストは `BURST`。data0 のバーストはその読み出しとして 1 回ずつ `MEMR`）、`addr`（メモリーアドレス、または Access Register のレジスター番号）、`value`（null: 信号上に現れなかった）、`size`（バイト数）、`s`（それを起こした DMI アクセスの tick: 抽象コマンド、プログラムの実行）、`e`（値が現れた読み出しの tick） |
| その他 | `analyze` のエクスポートと同じ |

UART のテキストの行（`lines`）は、バイトを LF（0x0a）ごとに区切ったものです。LF の直前の CR（0x0d）は 1 つだけ LF といっしょに除きます: CR LF も LF も行の終わりです。CR だけでは行は終わらず、テキストに残ります（端末で行の頭に戻ること。進み具合の行が自分を書き直すときなど）。最後の LF の後の、終わっていない行は入れません。空の行は `""` です。テキストには区切りの文字を含めませんが、行の時間を出すところ（ビューアの帯、マーカー書式が読む行）では、最初のバイトの始まりから LF の終わりまでです: 区切りの文字は行の時間に入るので、行の帯は線の上でその行が使った文字を全部覆い、行と区切りの間に残るバイトはありません。`--window` は最初のバイトが範囲の中にある行を残します。

上位の読みは、下位の読みを横に残します（`sd` と `transfers`）。`depth: "device"` では、`devices` にバス上で一致したデバイスを挙げます（`analyze --depth device` と同じ）。I2C と SPI のバスでは、`--mode all` のとき、すべてのデバイス定義の一致を層 `devices` として出します（`device`、`level`: `identified` / `consistent` / `address_only`、`evidence`、`address_only` 以外では `messages`。`depth: "device"` のときのバスの `devices` と同じ形）。ほかの上位の読みと同じく、バス自身の層の横に置きます（レジストリ: `i2c_devices`、`spi_devices`）。スイッチ（TCA9548A）のあるバスでは、デバイスの `evidence` に `behind`（`{"channel": 3, "switch": 112}`）が付きます。その部品と通信している間、いつも開いていたチャンネルです。同じアドレスの部品が複数のチャンネルにあれば、チャンネルごとに分けて読み、別々のデバイスとして出します。どのチャンネルも開いていないときに通信した部品や、チャンネルごとに分けると何の部品か決められないものは、スイッチの手前にあると見なして `behind` を付けません。手前にある部品でも、いつも同じチャンネルが開いているときにだけ通信していると、その先にある部品と区別できません。TM1637（4 桁の表示器）は、区切り方は I2C と同じですが、アドレスがなく、各バイトを下位ビットから送ります。そのためバスは `params.device: "TM1637"` の付いた `i2c` で、`transactions` はそれだけでは意味を持ちません（コマンド `40` が `addr` 1 になります）。送られた内容はデバイスの `messages` にあります: `command`（`WRITE`、`DIGITS`、`KEYS`、`ON`、`OFF`）、`digit`（書き始めの桁、1 から）、`bytes`（部品が受け取るとおりの値）、`brightness`（1〜8）、それらをまとめた `text`（`"12.34"`: 表示される文字。点が光る桁の後に `.`）。HD44780（16 桁 2 行や 20 桁 4 行の文字液晶）を、よくある裏面の基板と同じ配線（PCF8574。P0 が RS、P2 が E、P4〜P7 がデータ）で I2C につないだものは、基板への書き込みから、E が下がるたびに 4 ビットずつ読みます。`messages` には `command`（`TEXT`、`CURSOR`、`CLEAR`、`HOME`、`ENTRY`、`DISPLAY`、`SHIFT`、`SETUP`、`GLYPH`、`PIXELS`）、`text`、`bytes`（`TEXT` と、作った文字の形の `PIXELS`）、`address`（`CURSOR` と `GLYPH`）が入ります。`evidence.address` は基板のアドレスです。小さな OLED（SSD1306、SH1106）も同じように読みます。`command` は `DISPLAY`、`CONTRAST`、`INVERT`、`SHOW`、`MIRROR`、`ORDER`、`ROWS`、`OFFSET`、`LINE`、`COLUMN`、`PAGE`、`SCROLL`、`PUMP`、`SETUP`、`NOP` と、`PIXELS`（`count` は続けて描いたバイト数）で、`text` は `contrast 207`、`columns 0 to 127`、`pixels, 1024 bytes` のようになります。初期化が記録に入っていれば `identified`、描画だけなら `consistent` で、送った内容がどちらにも合うときの名前は `SSD1306 / SH1106` です。SPI につないだ同じ表示器も、D/C 線かバイトの前の 1 ビットを使って読みます。MIPI のコマンドを使うカラー液晶（メーカー独自の設定で見分けて `ILI9341` か `ST7789`、それ以外は `MIPI display`）、カラー OLED（`SSD1351`）、白黒の液晶（`PCD8544`、`ST7565 / UC1701`）、電子ペーパー（`SSD1680`、`UC8151` とその仲間）も同じです。`command` は `RESET`、`SLEEP`、`DISPLAY`、`INVERT`、`COLUMN`、`ROW`、`PIXELS`（`count` 付き）、`MIRROR`、`COLOUR`、`SCROLL`、`BRIGHTNESS`、`SETUP`、`REFRESH` など。メーカー独自のコマンドはそのバイト（`0xcf`）で、表にないものとバイト数が合わないものには `known: false` が付きます。`text` は `columns 16 to 23`、`240 x 320 pixels`、`setting 0xcf: 0x00 0xc1 0x30` のようになります。1 件の範囲は、コマンドの最初のビットから、続くデータの最後のビットまでです。`evidence` には `command_pin` と `dc_pin` が入ります（3 線式では `dc_pin` なし）。デバイスの `messages` には、どれも `s`、`e`、`text` があります。SPI の部品（フラッシュ、無線、カードリーダー、CAN コントローラー、センサー。定義で読みます）では、どの転送かを示す `frame`（`transfers` の番号）と、`command` と `length_ok`、`address`、`jedec_id`、または `write` / `read` と `value` も付きます（`read ID: Winbond, 16 MB (ef 40 18)`、`erase 4 KB at 0x001000`、`status: 0x03 (busy, writing enabled)`、`read VersionReg: 92`）。`evidence.command_pin` は、コマンドを送る線です。測った値だけを返す部品（MAX31855、MAX6675、MCP3008、MCP3208）では、各メッセージに `values`（`name`、`value`、`unit`）と、測る対象を指定するものには `channel` が付きます（`temperature 100.25 °C, chip 24.06 °C`、`channel 3: value 551`、`thermocouple not connected`）。その `evidence` は `readings`（回数）、`different`（違う値の数）、`answer_pin`（返事の線）で、`command_pin` は指定を送るものだけにあります。Ethernet コントローラー（W5500）では `write` か `read`（最初のレジスターか、バッファーの名前）、`value`、`address`、`socket` です（`socket 0: write Sn_PORT: 80`、`write GAR: 192.168.1.1, SUBR: 255.255.255.0`）。レジスター表の部品では `write` か `read`（レジスターの名前）と `value`（16 進）、コマンド表の部品では `command`（表にないものは `known: false`）か、`response_to` と `bytes`、`crc_ok` です。定義に換算が書いてある返事には `values`（`name`、`value`、`unit`）が、時計の時刻の読み書きには `time`（`2026-12-27 15:31:05`）が付きます。合わせた後に止まっていたと時計が知らせている所には `stopped`（true。時刻を合わせた後は、印が消えていないだけなので付けない）が、起こす前のセンサーを読んで値がすべて 0 だった所には `asleep`（true）が付きます。識別番号のない部品（LM75 / TMP102、AS5600、INA219、PCA9685、Wii ヌンチャク）は、レジスターの決まっているはずのビットで見分けて `consistent` とします。その数が `evidence.fixed_bits` です。MLX90614 は、値ごとに付く検算（`crc_passed`）で `identified` になります。メモリー（`EEPROM (24Cxx)`。FRAM も同じ読み方）には、場所（`0x0010`）の入った `write` / `read` と `value`、書き込み中で答えなかった所の `BUSY`（`count` は聞いた回数）があります。`evidence` は `pointer_bytes`（1 か 2）、`read_back`（書いたとおりに読めたバイト数）、`busy` です。書き込みがページの終わりを過ぎたと読み返しから分かるときは `page`（ページのバイト数）も付き、その書き込みには `past_page`（はみ出したバイト数）と `lands_at`（書かれた所）が付きます。モニターのもの（`EDID`）は、内容を言葉にします: `read at 0x00: monitor DELL U2415 (DEL), 1920 x 1080`。

クロックのあるバス（I2C、SPI、RVSWD、`sync_unknown`）の下位の層は、`--mode all` のときと、指定の `layers` で名前を挙げたときに出ます。これはバスをどこで区切ったかを示すもので、何を読んだかではありません:

- `bits`: `clock`、`data`（読んだデータ線、順に）、`sample_edge`（`rise` / `fall`）、`t`（すべてのサンプリングエッジの tick）、`values`（データ線ごとの、各 `t` でのレベル）、`deglitch`（読む前に信号線を整えた幅、tick 単位。0 は取り込んだまま。Python のエンジンは代わりにビューの名前を出すことがある。`"i2c_input"` など）
- `frames`: `s`、`e`（フレームの最初と最後のサンプリングエッジの tick）、`bits`（その数）
- `conditions`（I2C）: `kind`（`S`、`Sr`、`P`）、`s`
- `words`: `pin`、`s`、`e`、`value`: 各フレームのビットをワードにしたもので、上位ビットから（I2C: 9 ビットで、バイトとそのアクノリッジ。SPI: 8 ビット）

RVSWD には `bits` と `frames` だけがあります。

### 3.3 uninterpreted

`[{"s", "e", "edges"}]`: バスのピン上の信号の動きのうち、デコードしたどの項目にも含まれないもの。バスのすべてのピンの変化を、`idle_ticks` の間変化がない所で区切ってバーストにします。その中で（またはその `idle_ticks` 前以内に）始まる項目がなく、どの項目の中にもないバーストが未解釈です: START なしで動く SCL のクロック、デコーダーが読めなかった転送、ノイズなど。クロックのあるバスのフレームのように項目に終わり（`e`）がある場合は、項目を含むバーストの中も調べます: どの項目（とその前後の 1、2 クロック）にも入らない変化を、`idle_ticks` の間変化がない所で区切って未解釈とします（読めたフレームの間にある、どのレイアウトでも読めなかったフレーム）。クロックのあるバスの `bits` と `frames` は、バスをどこで区切ったかを示すもので何を読んだかではないので、ここでは何も覆いません。

指定のほかのバスと信号線を共有するバス（1 本の SPI バスの、CS ごとのターゲット）では、ほかのバスが読んだ変化は未解釈ではなく `shared` に入れます: `[{"s", "e", "edges", "bus"}]`（`bus` はそのバスの指定内での番号、`edges` はそのバスが読んだ変化の数）。`reading` はこれを数え（`shared`、`shared_edges`）、`unread` は残りだけを数えます。ほかのターゲットへの転送が続く間に自分の信号線（CS）が動かなくても、止まった信号線（`reading.stopped`）とはしません。指定から省いたターゲットの時間は未解釈のままになります。

区画と `capture.lost` を合わせて、次の 3 つを区別します:

- **何も起きなかった**: 区画の中で、ピンに変化がない
- **見えなかった**: 区画と区画の間、またはデータ欠落の中
- **読めなかった**: 未解釈のバースト

### 3.4 UART のモジュール

UART でつなぐモジュールのフレームを `modules` として読みます。1 種類のフレームが線の上のバイトの 6 割以上を占め、検査値も合うときだけです: `{"module": "PMS5003", "text": "PMS5003: PM1.0 5, PM2.5 12, PM10 14 ug/m3", "values": [{"name": "PM1.0", "value": 5.0, "unit": "ug/m3"}, ...], "s", "e"}`。モジュールへの指示（もう一方の線）も `PMS5003: read` のように読みます。モジュールの名前は主張の `devices` と要約にも出ます。ほかのもの（`nmea`、`modbus_rtu`、`midi`、`rc`）として読めた線と、文字だけの線は対象にしません（文字で話す SDI-12 を除く）。検査の弱い種類（STM32 のブートローダー、スマートカード、Bluetooth HCI、UPDI、MAVLink）は、同じフレームが繰り返されるだけでは、その機器とは読みません。読むのは Rust のコアです（Python のエンジンも Rust のコアを呼びます）。

| `module` | 何か | `values` の名前 |
| --- | --- | --- |
| `RDM6300` | 125 kHz のタグリーダー（RDM6300、RDM630、ID-12）。タグの番号 | `tag` |
| `PMS5003` | Plantower の粒子センサー（PMS3003、5003、7003、A003） | `PM1.0`、`PM2.5`、`PM10` |
| `SDS011` | Nova の粒子センサー | `PM2.5`、`PM10` |
| `MH-Z19` | Winsen の CO2 センサー（MH-Z14、MH-Z19） | `CO2`、`temperature` |
| `DFPlayer` | カードの曲を鳴らすモジュール（DFPlayer Mini、YX5200） | - |
| `TFmini` | Benewake の距離センサー（TFmini、TF-Luna） | `distance`、`strength`、`temperature` |
| `WT901` | WitMotion の姿勢センサー（WT901、JY901） | `acceleration x`、`acceleration y`、`acceleration z`。`roll`、`pitch`、`yaw`。`pressure`、`height` |
| `u-blox` | u-blox の GPS の独自フレーム（UBX） | `satellites`、`latitude`、`longitude`、`height` |
| `Dynamixel` | 1 本の線につなぐサーボ（Dynamixel のプロトコル 1 と 2、Feetech の STS と SCS） | - |
| `R30x` | 指紋リーダー（R30x、AS608、ZFM-20） | - |
| `PN532` | NXP の NFC リーダーの UART 接続 | `UID` |
| `XBee` | Digi の無線モジュールの API モード（エスケープなし） | - |
| `LD2410` | Hi-Link の人感レーダー | `moving`、`still` |
| `MAVLink` | ドローンのテレメトリー（バージョン 1 と 2） | `battery`。`roll`、`pitch`、`yaw`。`latitude`、`longitude`、`height` |
| `MSP` | フライトコントローラーの設定（MultiWii、Betaflight、INAV） | `roll`、`pitch`、`yaw` |
| `Tuya` | 家電に入っている Tuya のモジュール。データポイントの値 | - |
| `ESP bootloader` | esptool と、ESP32 や ESP8266 のブートローダーとのやり取り | - |
| `STK500`、`STK500v2` | Arduino のブートローダー（Uno、Mega）と AVR の書き込み器 | - |
| `TMC2209` | Trinamic のステッピングモータードライバー（TMC2208、2209、2225）。レジスターの読み書き | - |
| `LX-16A` | Hiwonder のバスサーボ | - |
| `A02YYUW` | 自動で送ってくる超音波の距離センサー（A02YYUW、JSN-SR04T） | `distance` |
| `CSE7766` | スマートプラグの電力計（CSE7766、HLW8032） | `voltage`、`current`、`power` |
| `Nextion` | Nextion と TJC のタッチ画面。画面への書き込みと、触れた部品 | `number` |
| `K-line` | 車の故障診断の K ライン（ISO 9141-2、KWP2000）。中身は OBD-II として読む | `engine speed` など、OBD-II の値 |
| `UPDI` | Microchip の AVR に 1 本の線で書き込むときの通信 | - |
| `S.Port` | FrSky のテレメトリー。センサーへの問い合わせと値 | `altitude`、`climb`、`current`、`voltage`、`temperature`、`rpm`、`fuel`、`speed`、`course`、`rssi`、`receiver`（どれか 1 つ） |
| `Pelco-D` | 首を振るカメラ | - |
| `VISCA` | Sony のカメラ | - |
| `M-Bus` | 有線の M-Bus（EN 13757）につなぐ熱量計、水道メーター、電力量計 | - |
| `DL/T 645` | 中国の電力量計 | - |
| `JBD BMS` | JBD（Xiaoxiang）の電池基板 | `voltage`、`current`、`charge`、`temperature 1`、...。`cell 1`、... |
| `Daly BMS` | Daly の電池基板 | `voltage`、`current`、`charge`。`highest cell`、`lowest cell`。`cell 1`、... |
| `LD2450` | 3 人まで追うレーダー（Hi-Link） | `x 1`、`y 1`、... |
| `RTCM 3` | 測位の補正データ（RTK）。メッセージの番号と種類 | - |
| `SML` | 光で読む電力メーター（EDL21、SML 1.04） | `energy in`、`energy out`、`power`、`voltage L1` など（ほかは番号: `1.8.3`） |
| `EnOcean` | EnOcean の無線（ESP3） | - |
| `Zigbee (TI)` | TI の Zigbee 無線（CC2531、CC2652 の Z-Stack、ZNP） | - |
| `Z-Wave` | Z-Wave の USB スティック | - |
| `Bluetooth HCI` | Bluetooth チップとホストの間（H4。検査値はない） | - |
| `STM32 bootloader` | STM32 内蔵のブートローダーへの書き込み | - |
| `Spektrum satellite` | サテライト受信機（DSMX、DSM2）。チャンネルをパルスの長さで、取りこぼしたフレームの数も | - |
| `SUMD`、`SRXL2` | ラジコン受信機（Graupner、Spektrum）。チャンネルを us で示す | - |
| `PPP` | シリアル線の PPP（モデムなど）。LCP、IPCP、IP の送り元と宛先 | - |
| `Smart card` | IC カード（ISO 7816 の T=0）。カードの最初の応答（方式、メーカーのデータ）、コマンドごとのデータと結果（`select: a0 00 00 00 04: ok, 32 bytes more to fetch`） | - |
| `SDI-12` | 土壌や気象のセンサー。コマンドと応答の組（`sensor 0: measure: 3 values in 1 s`、`sensor 0: values 0: 22.1 1013.2`） | - |
| `KNX` | KNX（EIB）のツイストペア。どの機器がどのグループアドレスに書いた・尋ねた・答えたか、その値、受け取られたか。2 バイトの値は KNX の数としても出す | - |
| `SWO (ITM)` | Cortex-M のトレース（UART と同じ形式の SWO。マンチェスターは対象外）。プログラムがポート 0 に出した文字（`ITM_SendChar`）を 1 行ずつ、ほかのポートの値、例外、実行中のアドレス、取りこぼし | - |

## 4. analyze が見つけるもの

`wireskein analyze CAPTURE`（Python では `wireskein.decode.analyze_file(path, hints, ...)`）は、役割を与えずに同じ系統の文書を書きます: `format`、`wireskein`、`capture`（§2）、`parts[]` を持ちますが、`spec` の代わりに `hints`（試すよう指示したもの。`--hint` / `--devices`）を持ち、各区画には `buses` の代わりに次のものがあります:

| キー | 意味 |
| --- | --- |
| `part`、`ticks`、`tick0`、`start_ns` など | §2.1 と同じ |
| `claims[]` | 証拠が裏付けるもの: `protocol`、`roles`（役割 → チャンネル）、`verdict`（`confirmed` / `likely` / `ambiguous` / `named`（§4.0） / `unknown-sync`）、`score`、`margin`、`params`、それに `result`（`--mode final`、`--depth` まで）、`layers` と `evidence`（`--mode all`。`evidence` はエンジン独自の測定値で、キーはエンジンによって異なり、形式で定めたものではない）または `--select` で指定した層、`reading`、`clock_speeds`、`undersampled`（§3.1。`clk` の役割を持つ主張に付く）、`devices`（通信の内容から分かった部品: `device`、`level`、I2C では `address`、値が読めたときは `values`（それぞれの最後の値。`name`、`value`、`unit`、変換器の `channel`）。`--depth device` では全部。§3）、`runner_up`（`--alternatives`）。CS ごとにターゲットがつながった 1 本の SPI バスでは、ターゲットごとに主張を出し、すべて同じ `bus` を持つ（共有の CLK とデータ線はどれにも入る）。tick は区画の tick 0 から |
| `relations[]` | 組にして読んだ主張（コマンドの信号線とその応答）: `scpi` とその `exchanges`、UART の組の上のユーザー定義のプロトコル（`uart_pair`、[プロトコルの追加](protocols.ja.md) §3.1）とその `messages`、`checks_passed`、`checks_failed` |
| `thresholds_found` | 指定がなくてもロジックとして読んだアナログチャンネル（デジタルの信号であるもの）: `{NAME: [LOW, HIGH]}`。サンプルから見つけたしきい値（ボルト）。`--threshold` で変えるか、読まないようにできる |
| `findings` | 気を付けて見たい所（§4.2）。なければキーごとない |
| `other_lines` | どの主張にも入らない線が、それぞれどうだったか（§4.3）。すべての線がどれかの主張に入っていれば省く |
| `analysis_seconds` | 最上位: 解析にかかった時間（実行ごとに変わる） |
| `window`、`segment`、`events` | `--window` / `--segment` を指定したとき（1 つの区画の中の範囲。区画が複数あれば `--part` で選ぶ） |

試しに実行できる例が tests/data/examples にあります（WCH-LinkE による SWIO と RVSWD のセッション、生成した I2C と SPI のバスを並べたもの）。それぞれ、含まれるバスを `<名前>.truth.json` に書いてあります: `wireskein analyze tests/data/examples/mixed-0.wireskein`。WireSkein のファイルは区画ごとに解析し、`.sr` や VCD は 1 つの区画として扱います。何をどの程度の確かさで主張するかは版によって変わることがあります（解析は評価用コーパスで調整しているため）。キーは維持します。

### 4.0 線の名前やヒントの指定から読んだバス

SPI のコマンドが 1 つか 2 つだけでは、信号から何のバスかは決められません。クロック 8 回と、その間に動く線の組は、ほかの信号にもよくあるからです。そこで、線の上に `confirmed` や `likely` の主張がなく、線の名前が役割を示しているとき（`CLK` か `SCK`、`CS`、`MOSI`、`MISO`。部品側の名前の `DI` と `DO` など。`SDI` と `SDO` はどちら側の名前か分からないので、向きは決めません。`SPI1_SCK` と `SPI1_MISO` のような組も可。シフトレジスター 74HC595 の名前は、ラッチの線 `LATCH`、`RCLK`、`STCP` があるときに限り、`DATA`、`SER`、`DS` をデータ、`SRCLK`、`SHCP` をクロックとする）は、名前どおりのバスとして読み、`named` という別の判定を付けます。これは証拠ではないので、`--require` では見つかったバスに数えず、ほかの判定に上がることもありません。読むのは、ちょうどバイト単位になっている転送だけです。JTAG も、線の名前が `TCK`、`TMS` と、`TDI` か `TDO` なら（`TMS/SWDIO` のような名前も可）同じように読みます。JTAG と決める証拠は命令（IR）のスキャンにあり、デバッガーが同じレジスターを繰り返し読んでいるだけの間は 1 つも流れないからです。ヒントに `"names": false` を入れると、この読み方をしません。

ヒントで線ごとに役割を指定した SPI と JTAG（`spi(clk=D0,cs=D2,miso=D1)` など。クロックとデータの線が 1 本ずつは必要で、JTAG では `tms` も必要）も、信号だけでは決められないとき（コマンドが 2 つしかない、セレクトが無効の間に同じ 2 本の線を別のバスが使っている、など）は、指定どおりに読んで `named` の判定を付けます。

どちらも Python のエンジン（`WIRESKEIN_RUST=none`）にはありません。

### 4.1 ヒント

`--hint`（と `analyze_file` の `hints`）はオブジェクトで、どのキーも省略できます。どれも試す対象を絞るだけで、読みを主張するのはあくまで証拠があるときだけです。コマンドラインでは、ここにないキーはエラーになります。プロトコルにない設定は標準エラー出力で知らせ、結果は変わりません。

| キー | 意味 |
| --- | --- |
| `protocols` | これらのプロトコルだけを試す（`--hint uart,spi` はこれだけを指定したもの） |
| `pins` | `{線: {"protocol", "role", "baud", ...}}`: そのチャンネルをそのプロトコルとその役割としてだけ読む。`baud` は検出したボーレートの代わりに使う。ほかのキーは設定（下記） |
| `buses` | `[{"protocol", "pins": {役: 線}, "params": {...}}]`: バスの指定。クロックのあるバスは、信号線がバスに見えない場合（クロックが少しだけ）でもグループとして試す。`params` はその設定（下記）。コマンドラインでは、スペック（§1）と同じ書き方の `--hint 'uart(TX,9600)'` がこれだけを指定したもの |
| `exclude_pins` | 除外するチャンネル |
| `reject` | `[{"protocol", "lines": [...]}]`（または読みの `"pins": {役: 線}`）: ちょうどそのチャンネルの組み合わせでのそのプロトコルは試さない（ビューアの「これではない」） |
| `groups` | `[[線, ...]]`: 1 つのバスを成すチャンネル。読みはすべてのチャンネルを 1 つのグループの中から取るか、まったく取らない |
| `devices` | パスのパターンで選ぶデバイス定義（`--devices`） |
| `names` | `false`: 線の名前からバスを読まない（§4.0） |

チャンネルに対してプロトコルに与えた設定（バスの `params`、ピンのヒントのキー）は、`reject` と同じくそこでの読みを絞ります: ほかの設定での読みは試さないか残さず、与えた設定で読めたものも、ほかの読みと同じく証拠があるときだけ主張になります（パリティが合わなければ UART は残りません）。

| プロトコル | 設定 |
| --- | --- |
| `uart` | `baud`（そのボーレートのビット時間で読む）、`data_bits`（5〜9）と `parity`（`none`、`even`、`odd`）: その長さの文字だけを読み、パリティはそのとおりに読む（`none` はパリティを探さない）、`stop_bits`（1、1.5、2: 次の文字がストップビットの中で始まる文字はフレームにしない）、`idle`（0: 反転した信号線。1） |
| `spi` | `mode`（0〜3）、または `cpol` と `cpha`、または `sample_edge`: そのサンプリングエッジだけで読む（モード 0 と 3 は立ち上がり）。`cs_active`（0、1。バスか、そのチップセレクトのチャンネルに指定）: チップセレクトがそのレベルの窓で読む（`params.cs_active`）。`word_bits`（2〜64）: そのビット数のワードで読み（`words`、`params.word_bits`）、転送はビット数がそのワードの整数倍のときに合うものとする。`transfers` は信号上のとおりのバイトのまま（データ線が 1 本で 9 なら、3 線式の液晶として読む。§3.2）。`bit_order`（`msb`、`lsb`: 各ワードを最下位ビットから読む。`words` と `transfers`（ワードが整数バイトならワードごとのバイト）、`params.bit_order` に反映） |
| `i2c` | `freq_hz`: SCL の周波数。入力ビューで遅いエッジの横切りがどこまで散らばってよいかを決める（decode と同じ）。`addr_bits`（7、10）: 10 なら、アドレスバイトが `11110xx0` のトランザクションは最初のバイトをアドレスの下位 8 ビットとし（`addr` は 10 ビット、`addr_ack` は両方のアクノリッジ、`bytes` はその後）、同じ上位ビットのトランザクションの直後の繰り返し START での `11110xx1` の読み出しはそのアドレスから読む。それらには `addr_bits: 10` が付き、同じバス上の 7 ビットアドレスのものはそのまま（`params.addr_bits`） |
| `can` | `bitrate`: その公称ビットレートで信号線を読む（UART の `baud` と同じ。FD のフレームのデータフェーズはそれとの比で）。その 3 % 以内の読みだけ |
| `parallel` | `sample_edge`（`rise`、`fall`。なければ `rise`）: 値を取り込む `clk` のエッジ。`en_active`（1、0。なければ 1）: `en` の線を書いたとき、値が有効なレベル |

ビューアは与えられたヒントを記録に保存します（`view/hints.json`、[ファイル形式](wireskein-format.ja.md) §5.6）。

### 4.2 気づいた点（findings）

analyze が、読めた内容と線の変化から自分で見つけた、見る価値のある所です。1 件ずつに、種類、重さ、どのバスのどの線か、どこからどこまでかがあります。マーカー（人が置くもの）とは別で、記録には保存しません。

```json
{"kind": "clock_stretch", "level": "note", "claim": 0, "lines": ["SCL"], "s": 7100, "e": 19255,
 "addr": 64, "after": 0, "bit": 0, "rw": "read"}
```

- `kind`: 種類（下の表）。`level`: `note`（正しい動きだが、知っておくとよい）、`warn`（動いている、または動くかもしれないが、余裕がない）、`error`（何かがうまくいかなかった）。
- `claim`: 同じ区画の `claims` の何番目か。バスに入っていない線（`other_lines`）のものは null。`lines`: どの線の話か。`s`、`e`: tick。
- 時刻の順。1 つのバスの同じ種類は、多くても 200 件（ノイズの多い線では何千件にもなり、最初の分だけで分かるため）。
- 判定が `ambiguous` と `named` のバスは調べません。1 ビットに 10 サンプルない線では、細いパルスとばたつきを調べません。
- 分割して読んだ区画（`split`）でも出ます（`led_changed` だけは出ません）。Low のまま動かない線は、始まった所を読んだ部分が、その部分の終わりまでを 1 件として出します。
- `--mode select`、`decode`、Python のエンジン（`WIRESKEIN_RUST=none`）では出ません。

| `kind` | 重さ | 何か | ほかの値 |
| --- | --- | --- | --- |
| `clock_stretch` | note | I2C の SCL が、その転送のふだんの Low の 4 倍より長く Low だった。相手が待たせているか、マスターが休んでいるか（線からは区別できない） | `addr`、`rw`、`after`（何バイト目の後か。0 はアドレス、-1 はその途中）、`bit` |
| `no_answer` | error | そのアドレスに誰も応えず、記録のどこでも応えていない | `addr`、`rw`。アドレスのない部品（TM1637）では `device`。問い合わせに応答しない DHT も同じ（`other_lines` の `asked`。`claim` は null） |
| `address_busy` | note | 応えなかったが、記録のほかの所では応えている（処理中など） | `addr`、`rw`。書き込みの処理中のメモリーなら `writing`: true |
| `address_scan` | note | 応えないアドレスが 8 個以上: 部品探し。1 件にまとめる | `silent`（応えなかった数）、`answered`（応えたアドレス） |
| `data_nak` | warn | 書き込みのバイトを相手が受け取らなかった | `addr`、`byte`（何バイト目か） |
| `sda_held`、`scl_held` | error | 通信していないのに、SDA（SCL）が約 10 クロック分より長く Low | |
| `clock_stopped` | error | SCL の変化が途中で止まり、SDA だけが続いている。バスはそこまでしか読めない | `others_after`: その後の SDA の変化の数 |
| `spike` | warn | 1 ビット（I2C は SCL の Low）の 5 分の 1 より細いパルス。SPI ではクロックの線だけを見て、その転送のクロックのふだんの High と Low の、短い方の 3 分の 1 より細いもの。線は元のレベルに戻る | `changes` |
| `bounce` | warn | 1 つのエッジが、しきい値を何度もまたいだ | `changes` |
| `speed_off` | warn | UART の速度が、よく使う速度から 2〜7.5 % ずれている（8 文字以上読めたとき） | `baud`、`usual`、`percent` |
| `inverted` | note | UART の休みのレベルが Low（もともと反転して送る SBUS は除く） | |
| `uneven_bits` | warn | UART や CAN の線で、片方向のエッジだけが 1 ビットの 15 % 以上遅れている。Low がどれも長く、その分 High が短い（またはその逆）。弱いプルアップ、フォトカプラー、レベル変換が原因のことが多い。しきい値が振れ幅の中央から大きく外れていても、こうなる。データはこのまま読めるが、受け側に残る速度の誤差の余裕は減る | `late`（`rise` か `fall`）、`late_ns`、`percent`（1 ビットに対する割合） |
| `break` | note、warn | UART の線が、1 文字より長く待機と逆のレベルにあった（ブレーク）。そのまま記録の終わりまで戻らなければ warn（送り側の電源か配線が切れている、など）。記録の始まりから続いているものは出さない | |
| `bad_character` | warn | ストップビットかパリティの合わない文字 | `value`、`parity`（パリティが合わない） |
| `error_frame` | error | CAN のフレームがエラーフラグで切られた | `id`、`error` |
| `no_ack` | error | CAN のフレームに誰も ACK を返さなかった | `id` |
| `bad_frame` | error | CAN のフレームのほかの誤り | `id`、`error` |
| `id_no_answer` | warn、note | SPI で識別番号を読み出したのに（`9F`。フラッシュメモリーの命令）、何も返ってこない。応答の線が同じレベルのまま（warn）か、記録したどの線にも応答がない（note。記録していないだけかもしれない） | `command` |
| `cs_each_byte` | warn | `9F` の後と、その応答を読むための各バイトの後で、チップセレクトが戻っている。部品は 1 バイトずつを別の命令と受け取る | `command` |
| `odd_clocks` | warn | SPI のチップセレクトの間のクロックの数が、1 バイト（1 ワード）の倍数でない。ほかの転送はほとんどが倍数のとき（全体が見えている転送の 4 分の 3 以上、かつ 3 件以上）。クロックに乗ったパルスか、失われたクロックで、その後のビットがずれて読まれる | `clocks`（クロックの数）、`word`（1 ワードのビット数） |
| `led_paused` | warn、error | RGB LED の列へのデータが、途中でしばらく途切れている（割り込みや無線の処理など）。LED がこれを終わりと見なすと、そこから後の LED は前の色のままで、続きのデータは先頭の LED から入る。ちらつきになる。途切れた部分の長さを足すとその列のいつもの長さになるとき、または、バイトの途中で終わり、続きが次にあるときに出す。300 us 以上の休みは途切れとは見ない。50 us 以上ならどの LED も終わりと見なすので error（9 us から見なすものもある） | `led`（途切れた所の LED。1 から数える）、`leds`（全部の数） |
| `led_timing` | warn | 0 の High が 500 ns より長い、または 1 の High が 550 ns より短い。WS2812B のデータシートが許す範囲の外で、0 と 1 を取り違える LED があるかもしれない。800 kHz の列だけが対象で、1 つの列に 1 回だけ出す | `bit`（0 か 1）、`high_ns`（High の長さの中央値）、`limit_ns` |
| `led_changed` | error | RGB LED の入力と、その LED の出力の両方が記録にあって、送られた色と違う色が次へ渡った | `led`（何個目か）、`sent`、`got` |
| `modbus_refused` | error | Modbus の機器が、頼まれたことをできないと答えた（コード 5「受け付けて処理中」は除く） | `unit`、`function`、`error`（コード） |
| `modbus_no_answer` | error | 応答も流れている線で、Modbus RTU の要求の次に、応答ではなく別の要求が来た。全員あて（ユニット 0）と、記録の最後の要求は除く | `unit`、`function` |
| `lin_no_answer` | error | LIN のマスターのヘッダーに、どのスレーブも応答しない。記録の最後のものは除く | `id` |
| `names_crossed` | note | 線の名前が、読み取った役割と違う。`SDA` という名前の線がクロックだった、`MISO` にコントローラーの送信が出ていた、など。プローブの配線か、付けた名前が逆になっている。I2C、SPI、JTAG、SWD で調べる。`SDI` や `SO` のような部品側の名前は、コントローラー側から見た名前としても使われるので調べない。記録に 1 つ | `roles`: `[{line, role}]` |
| `ten_bit_address` | note | I2C: 10 ビットアドレスの始まりに当たる 0x78〜0x7B が応答していて、そこへの書き込みがいつも同じバイトで始まる。`addr_bits` に 10 を指定するまでは 7 ビットのアドレスとして読む | `addr`（10 ビットとして読んだアドレス）、`read_as` |
| `nobody_answers` | error | MDIO、SWD、SD: ホストが問い合わせても、一度も応答がない（PHY、ターゲット、カードがない）。記録に 1 つ | |
| `bad_checksum` | error | LIN、J1850、DCC、DShot、NEC のフレーム、DHT の値、1-Wire の部品のバイト、名前の分かった I2C の部品の応答で、チェックサムが合わない（LIN では、シンクと ID のパリティも含む） | I2C の部品では `device`、`addr` |
| `never_right` | error | 名前の分かった I2C の部品の応答が、長さは正しいのに、2 回以上のどれもチェックサムが合わない。同じアドレスの部品が 2 つあって同時に答えている（どちらかが Low のビットは Low になる）か、別の部品。記録に 1 つ、最初の応答の所 | `device`、`addr`、`answers`（応答の数） |
| `page_wrap` | error | I2C のメモリー（24Cxx）への書き込みが、ページの終わりを過ぎた。はみ出したバイトは同じページの先頭に戻って上書きし、次のページは元のまま残る。読み返した値からそうと分かるときに出す | `addr`、`page`（ページのバイト数）、`bytes`（はみ出したバイト数）、`at`（書かれた所。ページの先頭） |
| `not_kept` | error | I2C のメモリー（24Cxx）が、書き込みに応答したのに残していない。そこを読むと前の内容のまま（8 バイト以上）。たいていは WP ピンが High | `addr`、`at`（書き込んだ所） |
| `too_early` | error、warning | ADS1115 / ADS1015 の結果を、測定を頼んでから、設定の速さで 1 回測るのに必要な時間より早く読んだ。値は 1 つ前の測定のまま。1 つ前が別の入力か別の範囲だったとき、または測定がまだなかったときは error。DHT11 を 1 秒以内、DHT22 を 2 秒以内に読み直したときは note（1 件だけ）。値は前のままか、応答がない | `device`、`addr`（I2C のとき）、`waited_s`、`takes_s` |
| `time_lost` | warning | I2C の時計 IC（DS3231、DS1307、PCF8563 など）が、時刻を合わせた後に止まっていたと知らせている。電源が切れていて、読める時刻は正しくない。時計ごとに 1 件。時刻を合わせた後には出さない | `device`、`addr` |
| `asleep` | warning | 名前の分かった I2C のセンサー（MPU-6050、ADXL345、LSM6DS3 とその仲間）の値がすべて 0。プログラムが起こすまで測らない部品で、起こした記録がない。センサーごとに 1 件。書き込みの後は改めて出す | `device`、`addr` |
| `not_measured` | warning、note | BME280 / BMP280 の値が、最初の測定の前にレジスターに入っている値（0x80000、湿度は 0x8000）のまま。測定を始める設定を書いていないか、測り終わる前に読んだ。1 つの値だけがそうなら note で、その値を測る設定になっていない（BME280 の `ctrl_hum` は、次に `ctrl_meas` を書いたときに効く）。値ごとに 1 件。書き込みの後は改めて出す | `device`、`addr`（I2C のとき）、`what`（`all`、`pressure`、`humidity`） |
| `not_calibrated` | warning | INA219 / INA226 で、シャント抵抗に電圧が出ているのに電流が 0。校正（calibration）のレジスターが 0 のまま。書いていないか、部品が再起動して消えた。記録に 1 件 | `device`、`addr` |
| `still_off` | warning、note | 表示器やドライバーを、オフのまま使っている。「表示オフ」やリセットの後に描いた OLED（SSD1306、SH1106、SSD1351）とカラー液晶（ILI9341、ST7789 とその仲間。`11` と `29` の両方が必要）、シャットダウン中（電源を入れた直後もそう）に数字を送った MAX7219、スリープ中に出力を設定した PCA9685 で、その後 0.2 秒以上オンにしていないもの。note（`pump`）は、昇圧回路（チャージポンプ）をオフにしたまま表示をオンにした OLED で、外から電圧を与えていなければ光らない。記録に 1 件 | `device`、`addr`（I2C のとき）、`why`（`off`、`pump`） |
| `no_line_end` | warning、note | UART で送った AT コマンドの後ろに CR LF がない。モジュールは続きを待っている。記録の中の別の UART から 1 秒以内に応答がなく、0.5 秒以上何も続かないときに出す。LF だけで終わっているときは note（両方を必要とするモジュールがある） | `ends`（空、または `LF`） |
| `no_device` | error | 1-Wire のリセットに、どの部品も応答しない（リセットしかない線では `claim` は null。`other_lines` の `asked`） | |
| `power_on_value` | warning | 1-Wire の温度センサーの値が 85 ℃。電源が入った直後の値で、最初の変換が終わる前に読んだか、変換中に電源が落ちた | `value` |
| `rc_failsafe` | error | ラジコン受信機が、SBUS で、フェイルセーフの状態だと知らせている。送信機の電波が届かず、そのときのために決めた値を送っている。続いたフレームは 1 件にまとめる | `frames`（フレームの数） |
| `rc_lost` | warning | ラジコン受信機が、SBUS で、フレームを受け取れなかったと知らせている（フェイルセーフではない）。続いたフレームは 1 件にまとめる | `frames` |
| `no_fix` | note | GPS が、センテンス（NMEA）で、まだ位置が分からないと知らせている。衛星を探している途中。続いたセンテンスは 1 件にまとめる | `in_view`（見えていると言っている衛星の数。言っていれば） |
| `chip_off` | error | HX711 の読み出しの途中で、クロックの High が 60 us 以上続いた（割り込みなど）。IC の電源が切れるので、その値は正しくない | `bit`（起きたビット。0 から数える）、`high_ns`、`limit_ns` |
| `out_of_range` | warn | HX711 の値が 24 ビットの端になっている。センサーの線が外れているか入れ替わっている、または測れる範囲を超えている | `value` |
| `low_high` | note | 電圧から作った線で、High が 2.0 V に届かない。3.3 V や 5 V のロジックの入力は High と読まないことがある。一部の High だけが 3 つ以上続けて低いときも出す（warn） | `volts`（High の電圧）。一部だけのときは、`usual_volts`（ほかの High の電圧）と `runs`（その数）も付く |
| `high_low` | warn | Low が 0.8 V より下がらない。1 本の線に出力が 2 つつながっている、など。一部の Low だけが 3 つ以上続けて高いときも出す。別の部品が、ときどき同じ線に出力している（MISO を離さない SD カードのモジュールなど）。そのとき通信していたバスに付ける | `volts`（Low の電圧）。一部だけのときは、`usual_volts`（ほかの Low の電圧）と `runs`（その数）も付く |
| `short_setup` | warn | I2C の SDA が、SCL の立ち上がりの直前に変わっている。準備時間が、その速さの規格の下限（100 kHz まで 250 ns、400 kHz まで 100 ns、1 MHz まで 50 ns）より短い。バスごとに 1 件、いちばん短い所。下限が 5 サンプルに満たない記録では調べない | `setup_ns`、`limit_ns`、`bits`（下限を割ったビットの数） |
| `slow_rise` | warn | I2C の線の立ち上がり（30 % から 70 %）が、その速さで許される時間より長い（100 kHz まで 1000 ns、400 kHz まで 300 ns、1 MHz まで 120 ns）。プルアップが弱い | `rise_ns`（立ち上がりの中央値）、`limit_ns` |
| `ringing` | warn | エッジの後、電圧が行き過ぎて戻る。その振れ幅が、High と Low の差の 40 % を超える（1 本の線に 1 つ、いちばん大きい所） | `volts`（振れ幅）、`edges`（起きたエッジの数） |
| `not_read` | warn | 分割して読んだ区画のうち、そのバスとしてほとんど、またはまったく読めなかった所（理由は `split.doubtful`）。途中で速度が変わった、別のものが同じ線を使った、など | |
| `contact_bounce` | note | ボタンやスイッチ、ロータリーエンコーダーの接点（`other_lines` の `contact`、`encoder`）が、閉じるときや開くときに何度も変化している。最初の変化から最後の変化まで | `changes` |
| `no_echo` | warn | 超音波センサーのエコー（`other_lines` の `ultrasonic`）が 25 ms 以上ある。反射が返らなかったときのもので、距離ではない | |
| `both_on` | warn | ブリッジの上と下（`other_lines` の `bridge`）が同時に ON になっている。その間、電源が短絡する | |
| `enable_early` | error | イネーブル（`other_lines` の `enable`。RS-485 の DE など）が、データの線がまだ送っている間に無効になった。最後の文字が全部は送られない。範囲は、そこからデータの最後の変化まで | `with`（データの線） |
| `dir_late` | warn / note | ステッピングモーターのドライバーの DIR（`other_lines` の `steps`）が、ステップの直前に変化している。ドライバーが、そのステップを逆向きに受け取ることがある。範囲は DIR の変化からステップまで。warn は DRV8825 が必要とする 650 ns（A4988 は 200 ns）より短いとき。note は、入力にフォトカプラーのあるケース入りのドライバー（DM542 など）が必要とする 5 us より短いときで、小さな基板のドライバーなら足りている。その時間が 5 サンプルより短い記録では調べない | `setup_s`、`limit_s` |
| `odd_pulse` | warn | サーボのパルス（`other_lines` の `servo`）のうち 1 つだけ、長さが違う。前後のパルスは同じ長さ。サーボがピクッと動く。割り込みが待たされたときなどに起こる | `usual_s`（ほかのパルスの長さ） |
| `supply_dip` | warn | 電源の電圧が、ふだんの 90 % より下がって、また戻る。`3V3`、`+5V`、`VCC`、`VBAT` のような電源らしい名前の、単位が V のアナログの線が対象 | `volts`（最も低い電圧）、`usual_volts`（ふだんの電圧） |
| `floating` | warn | 電圧から作った線が、商用電源と同じ 50 Hz か 60 Hz で、出力の信号にはないなめらかさで上下している。どの部品も電圧を決めていない線（プルアップのないボタン、抜けた線）が、周りの電線の影響で動いている。範囲は最初の波から最後の波まで。4 波以上続き、-0.6 V より下がらないものだけ（商用電源そのものを測った線は下がる） | `hz`（50 か 60） |

### 4.3 バスに入らない線（other_lines）

どの主張にも入らない線がどうだったかを、1 本に 1 件ずつ出します（`--mode select` と、時間を区切って読んだときを除く）。分割して読んだ長い区画では、最初のチャンクの間の様子です。どの tick まで見たかは `split.other_lines_to` にあります。バスの隣で一度も動かない線、PWM、割り込みの線などです。両方のエンジンで出ます。`claims` が空なら、すべての線が並びます。バスがない理由は、多くの場合これで分かります。

```json
"other_lines": [{"line": "SDA", "does": "still", "level": 0}, {"line": "SCL", "does": "still", "level": 1}]
```

| `does` | 何か | 数値 |
| --- | --- | --- |
| `still` | 一度も変化しない。配線の外れ、GND・電源・プルアップの不足、または、その間は何も送られていない | `level`（0 か 1）。電圧の線では `volts` |
| `clock` | 一定の繰り返しだけ。クロックや PWM | `freq_hz`、`duty`（1 周期のうち High の割合。変わるときは全体での割合で、`duty_range` に最小と最大）。休みの後に 64 個以下だけ続くときは `pulses`（個数。1 回の転送のクロックなど）。名前がファンの回転信号（`TACH`、`FG`、`RPM`）なら `rpm`（1 回転に 2 パルスとして） |
| `servo` | 0.4〜2.6 ms のパルスが 1 秒に 40〜60 回。サーボの角度の指令 | `freq_hz`、`duty`、`high_s`（いちばん短いものと長いもの） |
| `pulses` | 時間の 1 割以下のパルスの繰り返し（トリガー、エコー、ストローブ） | `freq_hz`、`duty`、`high_s`（いちばん短いものと長いもの）。Low のパルスなら `low_s` |
| `bursts` | 1 つの周波数の波が、休みをはさんでかたまりで続く。読めない形式の赤外線リモコンの搬送波（30〜60 kHz）など | `freq_hz`、`bursts`（かたまりの数）、`burst_s`（いちばん短いものと長いもの） |
| `i2s_clocks` | そろって動く 2 本の一定の波。片方の 1 周期がもう片方の 32・48・64 周期にあたり、遅い方が音声のサンプリング周波数で、バスに入らない線のどれにもデータがない。データ線が無音か、データ線を取り込んでいない I2S の、ビットクロックと WS。1 本に 1 件ずつ | `freq_hz`（サンプリング周波数）、`slot_bits`（16・24・32）、`with`（もう 1 本） |
| `ultrasonic` | 超音波距離センサー（HC-SR04 など）。片方の線に短いパルスが出て、いつも同じ時間の後に、もう片方の線に音の往復時間と同じ長さのパルスが出る。2 本の線それぞれに 1 件 | `part`（`trigger`、`echo`）、`with`（もう片方の線）、`count`（エコーの数）。反射があれば `distance_cm`（最短と最長。音速 343 m/s で計算）と `last_cm`。`out_of_reach`（25 ms 以上のエコーの数。反射が返らなかった回数） |
| `contact` | ボタンやスイッチの接点のばたつき（チャタリング）。押したときと離したときに、10 ms 以内の間隔で何度か変化し、最後は反対のレベルに落ち着く | `changes`、`presses`（押した回数）、`bounce_s`（ばたつきの最長。これより短い時間で判定すると、1 回を何回にも数える）、`held_s`（押していた時間の最短と最長） |
| `counter` | 1 ずつ増える（または減る）数の各ビットになっている 3 本以上の線。スイッチ IC のチャンネルや表示の行を選ぶ線、分周器の出力など。1 本に 1 件ずつ | `bit`（0 が最下位）、`of`（最下位から順の線の名前）、`top`（最大の数。その次は最初に戻る）、`down`、`freq_hz`（1 秒に進む回数） |
| `keys` | キーマトリクス（キーパッド）。3 本以上の線が順番に選ばれ、それを繰り返す（行）。そのどれかと同じ間だけ同じレベルになる線がある（列）。キーが押されたときだけ出る。各行と、反応した列に 1 件ずつ | `part`（`row`、`column`）、`freq_hz`（1 秒に全体を読む回数）。行には `rows`（選ばれる順の線の名前）。列には `keys`: それぞれ `row`、`presses`（押した回数）、`held_s`（押していた時間の最短と最長） |
| `digits` | 桁を順番に点灯する数字表示（7 セグメント。専用 IC なし）。3 桁以上が順番に選ばれ、それに合わせて 5 本以上のセグメントが変わる。1 本に 1 件ずつ | `part`（`digit`、`segment`）、`freq_hz`（1 秒に全体を点灯する回数）、`digits`（桁の線の名前）。セグメントの線に名前（`A`〜`G`、`DP`、`seg_a` など）があるか、その順に並んでいれば `shows`（表示した内容を順に、最初の 16 個）。順番に点灯しない 1 桁だけの表示は、セグメントの線にこの名前があり、3 種類以上の文字を表示したときに読む。付くのは `part` と `shows` だけ |
| `bridge` | ブリッジの上と下（モーターや電源の駆動）。片方が ON の間、もう片方は OFF。1 本に 1 件ずつ | `with`（もう 1 本）、`freq_hz`、`on`（ON のレベル。ふつうは 1。両方 Low になる時間がなければ 0）、`dead_s`（両方 OFF の時間の最短と最長）、`both_on`（両方が同時に ON になった回数。場所は気づいた点の `both_on`）、`phase`（同じ周波数のブリッジがちょうど 3 組あるとき、三相モーターの何番目か。1〜3） |
| `halls` | ブラシレスモーターのホールセンサー 3 本。電気角で 3 分の 1 回転ずつずれる。1 本に 1 件ずつ | `order`（回る順の線の名前）、`steps`（多いほうの向きのステップ数と、逆向きのステップ数）、`freq_hz`（1 秒あたりの電気角の回転数。最も遅いときと速いとき） |
| `steps` | ステッピングモーターのドライバーの STEP と DIR。線の名前で見分ける（`STEP` と `DIR`、`X_STEP` と `X_DIR` など）。1 本に 1 件ずつ | `part`（`step`、`dir`）、`with`（もう 1 本）、`steps`（DIR が High のときと Low のときのステップ数）、`most_hz`（最も速いときの 1 秒あたりのステップ数） |
| `tones` | 周波数が変わる方形波。ブザーのメロディやサイレン、回り始めのファンの回転信号、モーターの速度など | `freq_hz`（最低と最高）、`changes`。メロディのときは `notes`: 音の名前を順に（`C4` など。A4 が 440 Hz）、最初の 32 個 |
| `pdm` | PDM マイクのデータ（0.3〜5 MHz）とそのクロック。1 本に 1 件ずつ。データはクロックのエッジでだけ変わり、1 の割合は隣どうしでほとんど変わらない（細かく刻んだ音の特徴） | `part`（`clock`、`data`）、`with`（もう 1 本）、`freq_hz`、`channels`（2 なら、両エッジに 1 個ずつのマイク）、`level_db`（それぞれの音の大きさ。0 が出せる最大の正弦波） |
| `encoder` | 4 分の 1 周期ずれた 2 本。ロータリーエンコーダーや、ステッピングモーターの 2 相など。1 本に 1 件ずつ | `with`（もう 1 本）、`steps`（この線が先に動いたステップと、もう 1 本が先のステップ）、`changes`。接点がばたつくとき（ロータリーエンコーダー）は `bounce_s`（最長） |
| `asked` | センサーに何度も問い合わせているのに応答がない。ふだんは High の線が、DHT の開始（20 ms）か 1-Wire のリセット（480 us）の長さだけ Low になり、ほかの変化がない | `to`（`dht`、`onewire`）、`count`（回数）、`low_s`（最短と最長） |
| `latch` | バスのクロックの転送と転送の間に 1 回ずつパルスが出て、転送の中では動かない。シフトレジスターのラッチ（74HC595）やロード（74HC165、ゲームのパッド）、変換の開始など | `with`（クロックの線）、`pulses`（回数）、`low`（Low のパルスか）、`width_s`（長さ）、`when`（転送の `before` か `after` か。近いほう） |
| `enable` | バスのある線が動いている間だけ、決まったレベルになる。RS-485 の DE や、どのバスにも入らなかった選択の信号など | `with`（動いている線）、`count`（回数）、`low`（動いている間が Low か）、`early`（相手が最後の文字を送り終える前に無効になった回数。なければ付かない） |
| `flow` | 線が決まったレベルになると、バスのデータがすぐ止まり（3 文字以内。あと 1 文字出ることが多い）、その間は動かず、戻るとすぐ再開する。フロー制御（RTS / CTS）や、部品のビジーの信号 | `with`（待つデータの線）、`count`（回数）、`low`（待つのが Low の間か） |
| `dimmer` | 商用電源のゼロクロスと、その少しあとにオンになるトライアックのゲート（遅れが変わるもの）。調光器など | `part`（`zero`、`gate`）、`with`、`mains_hz`（50 か 60）、`delay_s`（遅れの最小と最大）、`power`（電球のような抵抗の負荷での、全体に対する電力の割合。最小と最大） |
| `phases` | 順番に入れ替わる 4 本。ステッピングモーターの 4 相（28BYJ-48 と ULN2003 など）。1 本ずつの場合は、数字表示の桁の切り替えかもしれない。1 本に 1 件ずつ | `phases`（回る順の線の名前）、`mode`（`wave`: 1 本ずつ、`full`: 2 本ずつ、`half`: 1 本と 2 本を交互に）、`steps`（多いほうの向きのステップ数と、逆向きのステップ数）、`freq_hz`（1 秒あたりのステップ数） |
| `same` | バスの線と同じ信号を、もう 1 か所で取ったもの。レベル変換やバッファーの後ろ、戻りのクロック（JTAG の RTCK）など。バスの全部の線を 2 か所で取ったときは、それぞれが 1 つの主張になる | `with`（バスのほうの線）、`late_s`（どれだけ遅れて変化するか。先に変化するなら負） |
| `ppm` | ラジコン受信機の全チャンネルを 1 本の線で順に送るもの。短いパルスが 4〜12 個続き、その後に休み | `freq_hz`（フレームの繰り返し）、`channels_s`（チャンネルごとの、パルスから次のパルスまでの時間の中央値） |
| `radio_clock` | 電波時計の受信モジュールの出力。JJY（日本）、DCF77（ドイツ）、MSF（イギリス）、WWVB（アメリカ）。反転していてもよい。1 秒ごとのパルスの長さで見分ける。時刻は、分の始まりの印から 1 分がそろい、パリティ、決まった値のビット、曜日がすべて合ったときに出す | `stations`（局。分の印がまだないうちは 2 つ）、`seconds`（秒の数）。読めた最初の分について、`time`（`YYYY-MM-DD HH:MM`。送られたとおり）、`zone`（`CET`、`CEST`、`GMT`、`BST`、`JST`、`UTC`）、`time_s`（その分が始まる位置。先頭からの秒数）、`minutes`（これと合う分の数） |
| `fast` | 変化の半分以上が、前の変化から 3 サンプル以内にある。レートを上げて取り直す | `changes` |
| `moves` | 変化はあるが、読めるプロトコルではない | `changes`。変化がすべて UART の文字（8N1、よく使う速度）に合うのに、数が少ないか同じ文字ばかりで UART と言い切れないとき（毎秒 1 文字だけ送る線など。§1 の指定で `baud` を与えれば読む）は `as_uart`: `baud`、`hex`（最初の 16 文字。すべて同じなら 1 文字）、`count`。同じ長さのパルスが 6 個以上なら（流量計、回転計、モータードライバーへのステップなど。間隔はばらばらでよい）、`pulses`（個数）、`high_s` か `low_s`（最短と最長）、`apart_s`（次のパルスまでの最短と最長）。そのほかで変化が 40 回以下なら、`high_s` と `low_s`（変化から変化までの、High と Low それぞれの最短と最長） |
| `voltage` | デジタルの信号ではない電圧 | `low`、`high`、`unit` |

## 5. フィールドセットと 2 つのエンジン

[analysis-format.fields.json](analysis-format.fields.json) は、これらの文書のフィールドセットをファイルにしたものです: オブジェクトごとに、常にあるキー、あってよいキー、その型、そして I2C・SPI・UART の層を定めています。tests/test_analysis_format.py は、生成した取り込みデータを使って両方のエンジンの文書（decode、`--mode final` と `all` の analyze）をこれと照合します: キーの欠落、型の誤り、対象のオブジェクトにファイルにないキーがあれば失敗です。文書を変えるときは、このファイルとこのページを一緒に変えます。ファイルの対象外のもの（`params` と `evidence` のエンジン固有のキー、ほかのプロトコルの層）は、上の表が文書の説明になります。

既定は Rust のエンジンで、`WIRESKEIN_RUST=none` にすると Python のエンジンで読みます。両者で文書の書き方が異なる点:

- I2C: SDA が SCL の立ち上がりと同じサンプルで変化した場合、Rust はデータビット、Python は STOP と読みます（このとき Rust のほうがワードが 1 つ多くなる）。
- I2C の点数: Python は、SCL がどれだけクロックらしいかと、SDA がデータとしてどれだけそれに従っているかも考慮し（それぞれ 0.75 + 0.25 × その値を掛ける）、START / STOP が SCL のエッジから離れていること（読みのビューの SCL と、周期の 4 分の 1 より近い変化をまとめた SCL の、よい方の割合）と、SDA の 1 ビットあたりの変化をそのまま掛けます。Rust は前の 2 つを考慮せず、後の 2 つは緩やかに掛けます。トランザクションが 1、2 個の取り込みデータは Python のほうが点数が低く（0.5〜0.6 で、多くは ambiguous。Rust は 0.7 で likely）、バスの複数のビューがほぼ同じくらい読める場合（遅くバウンスのあるエッジを 20 MS/s で取った取り込みデータ）、Python はバスのアドレス（少なくともときどきアクノリッジされる）の点数によって Rust とは別のビューを残すことがあります。
- I2C のビューは両方のエンジンで同じ組です（信号線そのまま、幅で短いパルスを除いたもの、入力ビュー、各変化のバウンスを最初の変化にまとめたもの、クロックを組み立て直したもの）。幅でパルスを除くこととバウンスをまとめることは、周囲のクロックがそれに耐えられるほど遅い所でだけ行います（クロックの速度が変わる取り込みデータでも速いクロックを消さない）。異なるのは選び方です: 同じ点数のビューの間では、Rust は先に読んだものを残し（20〜40 MS/s では入力ビューが先）、Python は主張の選択に任せます。クロックを組み立て直したビューは、Python ではほかのビューより良く読める場合だけ残します。バウンスのある取り込みデータでは、同じトランザクションでもビューによって `s` / `e` が数サンプル異なることがあります。
- I2C は、どちらのエンジンでも SDA がデータとして SCL に従っている所で読みますが、Python ではさらに事前の調査（survey）が SCL をクロックとみなした場合に限ります: SCL がクロックとみなされないトランザクション 1 つだけの取り込みデータは、Rust だけが読みます。
- SPI: 遅いサンプリングで取った速いクロックは、逆のエッジで読まれることがあります（`bits.sample_edge`）。
- `params` と `evidence`: 文書化したキー以外は、エンジンごとに異なります（I2C: Python は `sample_edge`、`declared`、Rust は `deglitch`、`clean`: I2C の入力が見るとおりの信号線で読んだ場合は `i2c_input` で、Python の同じ名前のビューに相当。SPI: どちらもチップセレクトがあれば `cs_active` に読んだセレクトのレベル、Python は `declared`、`delimiter`、Rust は `clean`）。
- `bits.deglitch`: Python はビューの名前を出すことがあります。RVSWD の `frames`: Python は読みがフレームとして切り出したもの、Rust は読んだ START…STOP です。

## 6. 安定性

形式の番号は、互換性のない変更があっても版 1 までは 1 のままです。読む側は `format` を確認し、知らないキーは無視します。
