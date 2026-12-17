# コマンドラインと Python の API

[English](interface.md)

この文書は、WireSkein が利用者に、その上に組み立ててよいものとして出すものを書きます: `wireskein` と `wireskein-rs` のコマンド（サブコマンド、オプション、終了コード、標準出力と標準エラー、環境変数）と、公開の Python の API です。ファイルの形式は、それぞれの文書にあります（[ファイル形式](wireskein-format.ja.md)、[記録の形式](run-format.ja.md)、[分析の形式](analysis-format.ja.md)）。

> **状態: 1.0 に向けた約束です。** 各項目に **S**（安定: 1.0 に向けて保つ）か **P**（暫定: 1.0 の前にも後にも変わりうる）を付けました。文書（README、docs/）に書かれ、試験（tests/）があり、作り直しの途中でないものを S、ほかを P にしています。事実は今の版のものです。§3 の決まりは `tests/test_cli_contract.py` が両方のコマンドで確かめます。

「安定」の意味（案）: 1.0 から、安定の項目は、同じ大きい版の中で消したり意味を変えたりしません。足すこと（新しいサブコマンド、オプション、JSON のキー、検査、プロトコル）は変更ではありません。1.0 までは互換のない変更をしてよいので（[設計の決定](design.ja.md) §1）、ここの S は 1.0 の前に固める一覧で、0.x の間の約束ではありません。

## 1. 二つのコマンドライン

| コマンド | 何か | 状態 |
| --- | --- | --- |
| `wireskein` | Python のパッケージの入り口（`wireskein.cli:main`。`python -m wireskein` でも）。部分ごとに、wheel に組み込んだ Rust のコアか、Python の実装で動きます（§5） | S |
| `wireskein-rs` | Rust だけのコマンドライン、Python なし（crates/wireskein-cli）。GitHub のリリースごとに付けます。`wireskein` のサブコマンドを、同じ引数、出力、文言、終了コードで持ちます。§6 に挙げるものを除く | S（名前と、`wireskein` に揃うこと）。P（足りないもの、§6） |

二つは tests/test_rust_cli.py で並べて比べます: 共通のサブコマンドごとに、標準出力、標準エラー（プログラムの名前を除く）、終了コードが同じです。

## 2. サブコマンド

| サブコマンド | すること | オプション | 状態 |
| --- | --- | --- | --- |
| `analyze CAPTURE` | バスを見つけて復号し、分析の文書（`wireskein-analysis/1`）を出す | `--mode final\|all\|select`、`--select PATH...`、`--hint NAMES\|JSON\|@FILE`、`--alternatives`、`--depth transport\|frames\|protocol\|device`、`--devices PATTERN...`、`--out FILE`、`--threshold NAME=V\|NAME=LOW,HIGH`（繰り返し可）、`--window FROM TO`（秒）、`--segment PATH`、`--markers JSON`、`--events`、`--split SPEC\|off`、`--items FILE`、`--pins A,B`、`--part K` | S（コマンド、`--mode`、`--select`、`--hint`、`--out`、`--threshold`、`--window`、`--segment`、`--pins`、`--part`）。P（`--alternatives`、`--depth`、`--devices`、`--split`、`--items`、`--events`、`--markers`） |
| `decode CAPTURE --spec JSON\|@FILE\|FILE` | 指定のバスを、指定の役割のとおりに復号する（`wireskein-analysis/1`） | `--out`、`--split`、`--items`、`--pins` | S（コマンド、`--spec`、`--out`、`--pins`）。P（`--split`、`--items`） |
| `segments CAPTURE` | マーカーの区間の木と、区間ごとの動き | `--hint`、`--threshold`、`--markers JSON`、`--results`、`--events`、`--out` | P |
| `verify RUN_DIR` | 記録した試験を照合する（[記録の形式](run-format.ja.md)） | `--json FILE`、`--junit FILE`、`--log`、`--allow-unchecked`、`-v`/`--verbose`、`--mark` | S |
| `survey CAPTURE` | 長さによらず、1 回読んだキャプチャの概観 | `--pins`、`--bins N`、`--top N`、`--plan`、`--split`、`--json`、`--out` | P |
| `states FILE\|RUN_DIR` | ロジックの線ごとの、続く状態（レベル、波）とその間の外れたパルス | `--section GLOB`、`--pin P`（繰り返し可）、`--part K`、`--tol X`、`--min-periods N`、`--max-odd N`、`--json` | P |
| `convert IN OUT` | キャプチャを別の形式で書く: OUT の拡張子で `.sr`・`.vcd`・`.csv`、ほかは WireSkein。CSV は線を文字にしたもので、両方のコマンドラインで同じ: `time_s,tick,` の後にロジックの線ごとに 1 列（0 / 1）、アナログの線ごとに 1 列（`名前 (単位)`: ボルト、できなければ `raw`。最後のサンプルの値、最初のサンプルより前は空）。刻み 0 と、どれかの線が変わる所・アナログのサンプルの所に 1 行（GUI の「線を CSV で保存」と同じ）。`--every S` なら代わりに S 秒ごと（刻みに丸める）に 1 行、その時の各線のレベルと値。アナログの線の値と単位は記録の見方のとおり（`view/layout.json` のプローブ・オフセット・単位、[ファイル形式](wireskein-format.ja.md) §5.5。GUI の保存と同じ）。そこで閾値から作るデジタルの線（`derived`）も、記録のロジックの線の後の列に（サンプルを書く刻みで作る）。式で作るアナログの線（`math`、§7）も、記録のアナログの線の後の列に（それぞれ最初に出てくる線のサンプルで、その後でその線の行のとおりに見せる値に（プローブ・オフセット・単位。ほかのアナログの線と同じで、後の線と閾値もそれを読む）。記録の線や前のものと同じ名前のもの、読めない式、ない線を使う式は入れない）。閾値はそこからも作れます。IN は中身で見分け、この形の CSV（`time_s,tick,...`）も読む（両方のコマンドラインと両方のアプリで）: 刻みは最初の行から、刻みの速さは時刻と刻みの列から、`0` と `1` だけの列はロジックの線、ほかはアナログの線（`名前 (単位)`。サンプルが行の上に等間隔に並ぶこと、でなければ断る）。終わりは最後の行。ほかの道具の線の CSV も同じに読む: Logic 2 の書き出し（デジタル `Time [s],名前,...`、`X` は前のレベルのまま、`X` だけの列は除く。アナログ `Trigger [s],Time [s],名前,...` はボルト。刻みは行の時刻がすべてその整数倍になる最大のナノ秒）と DSView の書き出し（`;` の行の `; Sample rate: 250 MHz` から刻みの速さ、`Time(s), 名前, ...`、行の時刻×速さを丸めた刻み） | `--from S`、`--to S`、`--pins A,B`、`--part K`、`--every S`（CSV だけ） | S |
| `info FILE` | ファイルの中身: チャンネル、レート、欠落、meta、添付、メモ | なし | S（コマンド）。P（その文面） |
| `measure FILE` / `measure RUN_DIR` | 記録が持つ測定の表の自分の項目（`view/measures.json`、[ファイル形式](wireskein-format.ja.md) §5.7）をアプリと同じに求める（両方のコマンドラインで同じコアなので同じ値）: 区画か窓で、項目ごとの値（周期ごとの項目は平均と n・最小・最大・σ）、限界と合否、求められないものは理由。JSON は `wireskein-measures/1`（`{"part", "range", "items": [{"name", "provider", "expr", "unit", "each", "value", "n", "min", "mean", "max", "sd", "windows", "nan", "error", "limit", "checked", "failed", "pass"}], "table"}`）。run のディレクトリ（か run.json）は区間ごとに求める: 区間ごとの取り込み（そのファイルが持つ項目）・区画・窓で、`{"format", "sections": [{"path", "status", "file", "part", "range", "items", "table"}]}`（テキストは区間ごとに `section PATH (STATUS): FILE, ...` の塊。取り込みの無い区間は除く）。`--sections` は記録が持つ区間（`verify --mark` の `verify/verdicts.json`）で同じことをする。`--section GLOB` はパスが合う区間だけ（`states --section` と同じ: `pwm*/value=*`。それだけで区間ごとに。合う区間が無ければ終了コード 1）。区間ごとのとき `--from`・`--to` は区間の中の窓で、区間の始まりからの秒、終わりで切る（区間の終わりより後なら、そのパスを付けて終了コード 1）。限界を外れたもの（どこかで）があれば標準エラーに `PROG measure: limits failed: NAME FAILED/CHECKED, ...`（区間ならそのパスを前に）と出し、結果は書いたうえで終了コード 1 | `--part K`、`--from S`、`--to S`、`--sections`、`--section GLOB`、`--measures FILE.py`（繰り返し可、無ければ `WIRESKEIN_MEASURES`: provider `python` の項目の Python の関数。`wireskein-rs` は `WIRESKEIN_PYTHON`、無ければ python3 で、`wireskein` は自分の Python で動かす）、`--json`、`--all`（表の全体も、JSON）、`--out FILE` | P |
| `note FILE TEXT` | メモを足し、その番号を出す | `--json`（TEXT が JSON）、`--kind K` | S |
| `attach FILE NAME [SRC]` | ファイルを `attach/NAME` として入れる | `--text TEXT`、`--replace` | S |
| `annotate FILE` | 復号をビューア用の行にする（`decode/annotations.json`） | `--save`、`--hint`、`--threshold` | P |
| `align FILE` | アナログの線をロジックの刻みに、またはファイルを別のファイルに合わせる（`attach/alignment.json`） | `--reference CH`（必須）、`--via CH`（必須）、`--to OTHER`、`--threshold`、`--max-ppm X`、`--max-offset T`、`--apply-to A,B`、`--save` | P |
| `capture` | 機材から取ってファイルにする | `--source KIND:ADDRESS`（必須）、`-o`/`--output OUT`（必須）、`--list`（今ドライバから見える機材を `SOURCE<TAB>LABEL` で。`--source KIND` で絞る。ほかは要らない）、`--threshold VOLTS`（ロジックの閾値。閾値を設定できる機材、Rust のドライバ）、`--channels`、`--analog`、`--rate`、`--samples`、`--analog-rate`、`--analog-samples`、`--trigger`、`--pretrigger`、`--arm pretrigger\|now`、`--mode oneshot\|stream\|repeat`、`--segments K`、`--duration T`、`--on-loss stop\|continue`、`--glitch-filter NS`、`--timeout S`、`--fast RATES`、`--note TEXT`、`--soft-trigger SPEC` と `--post N\|T`（ホストで決める流しのトリガ。流す機材なら使える: パターン、幅、段、UART のバイト、I2C のアドレス、SPI の値。`--pretrigger` と `--post` はサンプル数か時間、`--segments K` 個の区切り、0 なら `--duration` まで。[うまく取る](capturing.ja.md) §5） | S（コマンド、`--source`、`-o`、`--channels`、`--rate`、`--samples`、`--trigger`、`--pretrigger`、`--mode`、`--duration`、`--on-loss`、`--note`）。P（ほか。`--list`、`--threshold`、`--soft-trigger` と `--post`、取り込み元の種類とそのアドレス） |
| `gui [PATH]` | web のアプリ（§7）をブラウザで。手元のサーバ（127.0.0.1、起動ごとのトークン）。PATH: 記録（`.wireskein`、`.sr`、`.vcd`）はアプリの `?file=` で開く。run のディレクトリはアプリの `?run=` で開く（サーバが照合した run）。ほかのディレクトリは、その下の記録と run の一覧のページ（2 つ選ぶと比べる、`&ref=`）。アプリはこのサーバを通して記録を元のファイルに保存する（§7） | `--port N`、`--no-browser` | P（GUI は作り直し中） |
| `mcp` | AI のエージェントのための stdio の MCP のサーバ: デスクトップのアプリの自動化の API（§7.2）と、アプリなしの analyze / decode | `--file PATH`、`--timeout S` | P |

全体のオプション（サブコマンドの前）:

| オプション | 意味 | 状態 |
| --- | --- | --- |
| `--version` | `PROG VERSION`（`wireskein 0.1.1`、`wireskein-rs 0.1.1`）を出し、終了コード 0 | S |
| `--definitions DIR` | 定義のディレクトリ（プロトコル、`devices/`、`markers/`。[独自の分析](extending.ja.md)）。繰り返し可。`WIRESKEIN_DEFINITIONS` に足す | S |

値の共通の書き方（S）: `--pins A,B`（チャンネルの名前、コンマ区切り、空は落とす）。`--threshold NAME=V` か `NAME=LOW,HIGH`（ボルト、ヒステリシス）。時刻はキャプチャ（または区間）の始まりからの秒（`--window`、`--from`、`--to`）。`--part K` は 0 から。`--hint` はプロトコルの名前（`uart,spi`）、JSON、`@file.json`。オプションは `--opt value` でも `--opt=value` でもよい。

## 3. 決まりごと

**終了コード**（S）:

| コード | いつ |
| --- | --- |
| 0 | 済んだ（`verify` では、落ちる結果が無い）。`-h` / `--help`（標準出力に） |
| 1 | コマンドが失敗した: 誤りを標準エラーに `PROG CMD: MESSAGE` と出す（ファイルが無い、読めない、断った）。`verify` で落ちる結果がある（`ng`、または `--allow-unchecked` なしの `unchecked`）。`measure` で限界を外れたものがある（結果は書く）。`capture` でデータが落ちた（ファイルは残し、欠落を標準エラーに出す）。`segments` でマーカーの流れが無い |
| 2 | 使い方の誤り: 知らないサブコマンドやオプション、足りない引数、選択肢に無い値（標準エラーに `PROG CMD: error: MESSAGE`） |

**標準出力と標準エラー**（S）:

- サブコマンドの結果は標準出力へ: JSON の文書（`analyze`、`decode`、`segments`、`survey --json`、`states --json`）か、読むための行。
- `--out FILE` では文書をファイルに書き、標準エラーに `N bytes -> FILE`（N は文字数）を出します。
- 誤り、警告、注意は標準エラーへ（`note: ...`、キャプチャの欠落、取り込みが粗すぎるかもしれないチャンネル）。
- 人が読む行（`info`、`--json` なしの `survey` と `states`、`verify` の結果の行と集計、`capture` の要約、`--save` なしの `annotate`）は形式ではありません: 形は変わりえます（P）。プログラムは JSON の文書を読みます。その形式には番号があり（`wireskein-analysis/1`、`wireskein-report/1`、`wireskein-annotations/1` など）、読み手は知らない番号を断ります。
- ファイルは名前でなく中身で見分けます（[ファイル形式](wireskein-format.ja.md) §2.3）。出力は、名前が `.sr` か VCD で終わればその形式で、ほかは WireSkein のファイルで書きます。

## 4. 環境変数

| 変数 | 読むもの | 意味 | 状態 |
| --- | --- | --- | --- |
| `WIRESKEIN_DEFINITIONS` | 両方 | 定義のディレクトリ。パスの区切り文字で区切る。`--definitions` がここに足す（分けて読むときの作業プロセスにも渡る） | S |
| `WIRESKEIN_ENGINE` | `wireskein` | `python` でエンジンとすべての部分を Python の実装で動かす（`WIRESKEIN_RUST=none` と同じ）。`rust`（Rust のコアが組み込まれていれば既定） | P（二つの実装が並ぶ間の逃げ道） |
| `WIRESKEIN_RUST` | `wireskein` | どの部分を Rust のコアにするか: 無し（組み込まれていれば全部）、`none`、`all`、または `engine`、`io`、`write`、`verify`、`analyze`、`decode`、`split`、`mark`、`states`、`survey`、`annotate`、`align`、`segments`、`note`、`attach`、`capture` のコンマ区切り（src/wireskein/_rust.py）。知らない名前は誤り | P（二つの比較と開発のため） |
| `WIRESKEIN_CAPTURE_FLOW`（古い名前 `WIRESKEIN_OEP_FLOW`） | Rust の取り込み | ストリームの流れの形。例 `budget=MIB`、`split=stream`（[取り込み機材](devices.ja.md)） | P |
| `WIRESKEIN_FIRMWARE_<KIND>`、`WIRESKEIN_FIRMWARE_DIR` | Rust の取り込み | 機材のファームウェアのファイルを探す場所（[取り込み機材](devices.ja.md)） | P |
| `WIRESKEIN_I2CDB` | `wireskein`（Python のエンジン） | アドレスだけのデバイスの候補に使う I2CDeviceDB の `chips/` | P |
| `WIRESKEIN_WEB_DIR` | `wireskein gui` | ビューアの別のビルド | P |
| `WIRESKEIN_TABLES` | デスクトップのアプリ | `python` で、アプリで書いた方式の表をコアの代わりに Python の `python -m wireskein.tables --serve`（WIRESKEIN_PYTHON か python3）で動かす。2 つを比べるため（§7） | P |
| `OEP_BROKER` | `wireskein capture` | OEP のもの（ホストの手引き §7.2）で、WireSkein のものではない: あるとブローカーがプローブを受け持ち、取り込みは oep-client-python を通る | 口に含めない |
| `WIRESKEIN_BENCH_DIR`、`WIRESKEIN_RS`、`CARGO_TARGET_DIR` | ベンチと試験 | ベンチのファイルの置き場、試験が動かす `wireskein-rs` | 口に含めない |

`wireskein-rs` は `WIRESKEIN_ENGINE` も `WIRESKEIN_RUST` も読みません: 全部 Rust です。

## 5. Python の API

`import wireskein` は `__version__` を持ちます（S）。公開のモジュールは下のものです。ほか（`wireskein._engine`、`wireskein._core`、`wireskein._rust`、`wireskein.cli`、`wireskein.gui`、`wireskein.split`、`_` で始まる名前、挙げていない名前）は版の間で変わりえます。

| モジュール | 名前 | 状態 |
| --- | --- | --- |
| `wireskein.capture` | `read`、`write`、`Capture`、`Part`、`Channel`、`Events`、`Reduced`、`Analog`、`logic`、`events`、`analog_raw`、`analog_volts`、`from_interleaved`、`pack`、`attach`、`attachments`、`note`、`notes`、`markers`、`add_markers`、`annotations`、`write_annotations`（その `__all__`）。読み書きは標準ライブラリだけ | S |
| `wireskein.runlog` | `Recorder`（と、その `section`、`heading`、`capture`、`armed`、`expect`、`result`、`probe_lines`、`use_clock`、`close`）、検査を作る関数（`becomes`、`square`、`level`、`starts`、`ends`、`only_moving`、`pulses`、`i2c`、`i2c_timing`、`spi`、`qspi`、`uart`、`rs485`、`can`、`lin`、`onewire`、`ir`、`rgb_led`、`i2s`、`spdif`、`quadrature`、`sd_spi`、`phase`、`skew`、`dead_time`、`voltage`、`protocol`、`trim`）、`FORMAT`。標準ライブラリだけ | S（`Recorder` と検査を作る関数の全部。[キャプチャで試験する](capture-test-guide.ja.md) §4 と [プロトコル](protocols.ja.md) のとおり） |
| `wireskein.verify` | `verify`、`sections`、`failed`、`dumps`、`junit`、`summary_line`、`REPORT_FORMAT`。`lines`（文面は人のため） | S。`lines` の文面は P |
| `wireskein.decode` | `analyze_file`、`decode_file`、`analyze`、`export`、`dumps`、`annotations`、`annotations_file`、`as_logic`、`states`、`states_file` | S（`analyze_file`、`decode_file`、`analyze` と `export`）。P（ほか。分けて読む、項目、深さのキーワード引数） |
| `wireskein.sources` | `Request`、`Result`、`capture`、`run`。取り込み元の種類 `oep:`、`sigrok:`、`demo:` | P（機材を足していく途中: [取り込み機材](devices.ja.md)） |
| `wireskein.plugins` | `add_definitions`、`remove_definitions`。`definitions`、`protocols`、`buses`、`registry` | S（[独自の分析](extending.ja.md) に書いた `add_definitions`、`remove_definitions`）。P（ほか） |
| `wireskein.states`、`wireskein.survey`、`wireskein.annotate`、`wireskein.align` | 同じ名前のサブコマンドが使うもの | P |
| `wireskein.gui_remote` | `Client`（`state`、`claims`、`rows`、`measure`、`periods`、`delays`、`pattern`、`commands`、`command`、`open`、`tabs`、`tab`、`info`）、`connect`、`RemoteError`: デスクトップのアプリの自動化の API（§7.1）を Python から。標準ライブラリだけ | P |
| `wireskein.mcp` | `wireskein mcp` のサーバ（§7.2）: `main`、`serve`、`Server`、`TOOLS`、`PROMPTS`、`RESOURCE_TEMPLATES`。標準ライブラリだけ | P |

## 6. 二つのコマンドラインの違い

`wireskein-rs` にまだ無いものと、その文言が短いところです。§3 の決まり（終了コード、標準出力と標準エラー、`-` で標準出力）は両方で同じです。

| どこ | `wireskein` | `wireskein-rs` |
| --- | --- | --- |
| `gui` | ビューア | 終了コード 2: 「gui is not in the Rust command line yet: use `wireskein gui`」 |
| `--definitions DIR` の方式の表（`protocols/*.toml`）とマーカーの方言（`markers/*.toml`） | Python の `_declared` と上の段（Rust のエンジンの主張の上で） | コアの `declared` をエンジンの後に、方言はアプリと同じに読む（`wireskein_view::drafts::dialect_value`）: 同じ文書（分けて読む部分 `--split` も）と、`verify` の自分の方式の確かめの同じ報告（tests/test_rust_cli.py で比べる）。方言のパターンは Rust の `regex`（先読み・後読み・後方参照なし）。誤りの表はコアの言葉で言う（TOML の誤りの文は違う）。UART の組の SCPI で上がった主張の点数と margin は両方で同じ（Rust のコアの上の段も、Python がコアの主張を取るのと同じに、書いた丸めた点数から上げる） |
| `capture` の取り込み元 | `oep:`（できれば Rust のクライアント、ほかは oep-client-python: ブローカー、ポートなしの `tcp://HOST` など）、`sigrok:`、`demo:` | `oep:`（USB bulk、HID、CDC、TCP、DNS-SD、シリアルポート）、`sigrok:`（Python と同じプログラム: PATH の sigrok-cli と、ツールのファイルか `WIRESKEIN_SIGROK_CLI` のフォーク）、`demo:`。ほかは `wireskein capture` を指して断る |
| 使い方の誤りの 1 行目 | argparse の全部の使い方 | `usage: wireskein-rs CMD ... (see wireskein-rs --help)`（誤りの行は同じ形） |
| `CMD -h` | 各オプションとその意味 | 受け取るオプションと、`wireskein CMD -h` とこの文書への案内 |
| エンジン | 既定は Rust。`WIRESKEIN_ENGINE=python` や `WIRESKEIN_RUST` で Python | 常に Rust |

## 7. アプリ

| アプリ | 何か | 状態 |
| --- | --- | --- |
| `wireskein-gui [FILE \| RUN_DIR]` | デスクトップのアプリ（crates/wireskein-gui、egui）。リリースのアプリのアーカイブに `wireskein-rs` と並んで入る。記録（`.wireskein`、`.sr`、`.vcd`）か試験の run を開く。`--part K`、`--lang en\|ja`、`--light` / `--dark`、`--version`、`-h` | S（コマンド、FILE、`--part`、`--lang`、`--version`）。P（画面、ほか） |
| | 計測と開発のためのオプション: `--synth N`、`--lines L`、`--bench FILE`、`--shot FILE`、`--size WxH`、`--backend`、`--present`、`--latency`、`--layout`、`--no-config` | P（計測用。報告の行は変わりうる） |
| | 自動化の API（§7.1）: `--listen`（または ファイル → 「ローカルの API を開く」、gui.json に残る）、`--port N`、`--listen-file PATH` | P |
| | 設定: OS の設定のディレクトリの `gui.json`（`$XDG_CONFIG_HOME/wireskein/` か `~/.config/wireskein/`、`%APPDATA%\wireskein\`、`~/Library/Application Support/wireskein/`）。言語、テーマ、最近のファイル、並べ方、キー、取り込みのパネルの設定の保存と最後の設定（保存した設定は別のファイル `{"wireskein_presets": 1, "presets": [{"name", "settings"}]}` に書き出し・読み込みもでき、別の機械へ持っていける。読み込むと同じ名前のものは置き換わる）、解析が読む定義のディレクトリ（その `devices/` のデバイスの定義と、`protocols/*.toml` の方式の表: 表は `wireskein --definitions DIR analyze` と同じにエンジンの後にコアが回す。`markers/*.toml` のマーカーの方言: UART のバスのマーカーの行の区間を、`wireskein --definitions DIR segments` と同じに読み、そのバスの層に深さごとに出す。アプリの書き出しには入れない。解析の設定の「マーカーの区間」で、マーカーの流れの線と方言を `--markers` と同じに選び、区間の一覧から一つを `analyze --segment PATH` と同じに解析し、`segments --results --events` と同じに書き出す（`NAME.segments.json`。両方のアプリ。docs/markers.ja.md §5。流れと区間は記録に残さない）。表と方言ごとの結果をディレクトリの下に出す。解析し直すとディレクトリを読み直す。設定が無いときは `WIRESKEIN_DEFINITIONS`）、アプリの中で書いた定義（解析の設定の「ここで書く」: デバイスの定義・方式の表・マーカーの方言を、定義のディレクトリの中の場所と中身で。ひな形から書き（欄は TOML を色付けし、カーソルの所に書けるもの: その表のキー・キーの値・節を出す。クリックで入れるか、キーで: Ctrl+Space で一覧を開いて最初を選ぶ（1 つだけならすぐ入れる）、上下で選び、Enter で入れ、Esc で閉じる）、「当てる」ですぐ今の記録に効き、それぞれの結果を下に出す: デバイスの定義はどのバスで見つかったか、マーカーの方言はどのバスの区間か（この記録のマーカーの行をほかの方言で読んだならその方言）、方式の表は当たるバスごとの確かめの通り・落ちと、上げたバスの点数: 当たった表は `wireskein --definitions DIR analyze` と同じにバスの点数・margin・判定を上げる。書き出し（解析を書き出す・注釈を残す）にもコマンドと同じに表を当てる。方式の表はコアの `wireskein_core::declared` が動かす（web と同じ。Python の `wireskein._declared` を Rust にしたもの。`WIRESKEIN_TABLES=python` で、比べるために Python の `python -m wireskein.tables --serve` に代わりに動かさせる。WIRESKEIN_PYTHON か python3）。「ディレクトリに書き出す…」で `wireskein --definitions DIR` に渡せる定義のディレクトリに。書けるのは表だけでコードではない: docs/extending.ja.md §2）、メインのウィンドウと最後のタブのウィンドウの位置と大きさ（`--size` を付けなければメインのウィンドウはそこに開く） | P |
| web のアプリ | リリースの `wireskein-web-版.zip`（`web/`。同梱の `tools/serve.mjs` か、静的なサーバで配る）と wheel の中（`wireskein gui` が出す、§2）。ブラウザでドロップか選んだファイルを開く。`?file=URL` で URL から開き、`&ref=URL` で 2 つ目を並べて比べる、`&name=` でタブの名前（タブを新しいウィンドウで開くとき: タブの ⧉ かコマンド「タブを新しいウィンドウで開く」。URL から開いた記録だけ）。取り込みはない。静的なサーバからでは保存はダウンロードで、試験の run（フォルダを読む）はない。解析の設定はブラウザで選んだ定義のディレクトリかデバイスの定義を読む（`devices/` の定義を読み、`protocols/` の表と `markers/` の方言を回す。デスクトップがディレクトリを読むのと同じに。ブラウザの保存領域に残す）。デスクトップと同じに定義をそこで書くこともでき（「ここで書く」、ブラウザの保存領域に残す）、デバイスの定義も方式の表も、デスクトップと同じにコアが読む。ページの中のスクリプトには `window.wireskein`（§7.1） | P（URL の引数: `?file=` は S。`&ref=`、`?run=`、`&name=` は P。`&bench=`、`&report=`、`&synth=`、`&gpu=` は計測用） |
| | `wireskein gui` から開いたとき（ページの応答に `X-WireSkein-Gui` が付く）: 保存は、取ってきたファイルに記録を書き戻す（マーカー、メモ、`view/layout.json`。サーバが一度に書き換える、`PUT /api/file`）。保存していない記録の問いの「保存する」もそこへ。書くのはファイルが取ってきたときのままのときだけ（サーバが ETag を付けて返し、アプリが `If-Match` で送り返す）。ほかのものがその後に変えていたら何も書かず（412）、アプリが「それでも上書きする（`If-Match: *`）/ ダウンロードで保存する / やめる」を聞く（デスクトップのアプリも、開いたときのファイルの大きさと更新時刻から同じことを聞く）。`?run=DIR` で run を開く: run.json のキャプチャ（`GET /api/run`）、サーバが `wireskein verify` のエンジンで作る照合と区間（`GET /api/run/report`）、帯・OK / NG・run のパネル。サーバの API はアプリのためのもの（`wireskein.gui`）で、ほかのプログラム向けではない | P |

どちらも 1 つのコア（crates/wireskein-view）の描く側で、見せるものと受け取るコマンドは同じです。デスクトップのアプリは部品をシステムの読み上げに渡します（AccessKit: Linux は AT-SPI、Windows は UI Automation、macOS は NSAccessibility）: パネルはタブとしてその名前で、どのパネルの操作の部品もすべて名前で（選ぶ箱と入れる箱は横のラベルの名前で。道具のパネルも）。web のアプリはブラウザのページとして。タッチの画面では、波形の上の指 1 本はマウスのボタンと同じ（ドラッグでビューを動かし、タップでクリック）、2 本は開く・閉じるに合わせて真ん中を中心に拡大・縮小し、真ん中の動きでビューも動かします。2 本をそろえて上下に動かすと、線の名前の上のホイールと同じに線をスクロールします（拡大は時間だけ。`Command::ScrollLanes`、スクロールはコアがビューごとに持つ）（1 本目の押しは放したことに: クリックも範囲の選択もしない。2 本置いたら全部離すまでどの指もマウスにならない）。指 1 本を 0.5 秒動かさずに置くとそこで右ボタンを押したのと同じに: そのまま離すと波形のメニュー、続けてドラッグすると押した所からの範囲を選びます（その範囲に拡大はしない）。web のアプリをタッチで使っている間（指を離した後か、主のポインタが指の機器。マウスを動かすと戻る）は、パネルのボタン・入力欄・チェックボックス・タブ・メニュー・マスクの角を指で押せる大きさ（40 px ほど）に、リストの行は高さ 36 px にします。マスクの角に指を止めて置くと、右クリックと同じに角を消します（ページの根の `data-touch`、web/src/touch.ts）。デスクトップのアプリはタッチパッドのピンチをホイールと同じに受け、タッチの画面の 2 本の指は web と同じに 2 本の間を中心に拡大し、真ん中の動きでビューを動かし、上下の動きで線をスクロールします。タッチの画面では波形の上の指をマウスのボタンと同じに受けます（ドラッグでビューが動く）。0.5 秒止めてからドラッグすると押した所から範囲を選び（その範囲には寄せない）、止めたまま（0.8 秒、egui の長押し）だと波形のメニューを出します。試験の合否を持つ記録（`verify/verdicts.json`。`wireskein verify --mark` が書く、[ファイル形式](wireskein-format.ja.md) §5.8）は、run を開かなくても合否を出します: 時間軸の上に run の区間の帯として、run のパネルには区間の確かめの表として（状態・時刻・長さ・区間・確かめ・理由。押すとその区間を、別の区画ならその区画を開いて表示。「NG だけ」で絞る。列の見出しを押すとその列で並べ、もう一度で逆順、もう一度で元の順。run の結果の表も同じ）。どちらも線の CSV（§2、`convert` の形）を開き、チャンネルのパネルの「CSV: 行の間隔」で「線を CSV で保存」が、線の変わる所の代わりにその間隔ごとに 1 行を書きます（`convert --every` と同じ）。値は `convert` とビットまで同じ: 記録のアナログのサンプルは f64 で見せる値に（f32 で持てないものはファイルの形のサンプルも見せるものと別に持つ）、演算の線はそれから同じコードで f64 で計算し直し（描く線は f32）、閾値から作る線もその値からサンプルを書く刻みで作り直します（アプリが描く線は f32 のサンプルから一番近い刻みで作ったもの）。区画が 1 つの記録を全部、記録の時刻の基準で書けば 2 つのファイルは同じです。測定の表はアナログの線をオシロと同じに読みます: 範囲で最小・最大・平均・RMS・AC RMS（平均の周り）・p-p・トップとベース（範囲の上半分と下半分でいちばん多い値。どちらにも留まらなければ最大と最小）とその間の振幅・周波数、周期ごとに（それぞれの最小・最大・平均・σ と）周期・High と Low の幅（レベルの中間で）・デューティ・立ち上がりと立ち下がりの時間・オーバーシュートとアンダーシュート（High ごとのトップを越えた最大、Low ごとのベースを下回った最大。振幅の割合）。どれも合否の限界を持てます。立ち上がりと立ち下がりは 2 つのレベルの間で測ります: 測る範囲の中の振幅（ベースからトップ）の割合（既定は 10 % と 90 %。オーバーシュートで動かない）、レーンが見せている縦の範囲の割合（「表示の縦の %」: 決めた範囲、なければデータの最小と最大）、または値。全部の線のものか、アナログの線ごとのもの（「レベルを決める線」でその線を選ぶ。表のその線の「レベル」の行でも打てる: 範囲の `10..90%`、表示の縦の `10..90% view`、値の `0.2..0.8`、空で全部の線のもの）。合否を持つ記録で run を開くと、run のパネルに区間と確かめごとに run の合否と並べて出す（「記録の合否と比べる」、違うものだけも）。行を押すとその区間を表示します（この記録の上の run の区間、なければ記録の合否）。測定の表に出す項目と合否の限界とレベルも記録に残ります（`view/measures.json`、[ファイル形式](wireskein-format.ja.md) §5.7）。測定のパネルの「自分の項目」で自分の行を足せます（Logic 2 の測定の拡張にあたるもの。`MeasureCmd::Custom`・`RemoveCustom`）: 名前、単位（空なら式から）、式と、範囲で 1 回か、線の周期ごとか（「周期ごと:」: デジタルの線は立ち上がりから立ち上がりまで、アナログの線は範囲の最小と最大の真ん中を上へ横切ってから次に横切るまで（振れ幅の 1/10 のヒステリシス）に 1 つずつ、最小・平均・最大・σ を出し、1 つずつ限界と比べて外れはそれぞれ時刻の上の外れに）。式は数で、アナログの線か演算の線と同じ式の窓の中の `mean`・`min`・`max`・`rms`・`pp`・`sd`・`area`（`mean(A0 * I0)` は平均の電力、`area(I0)` は電荷）、デジタルの線の `edges`・`rises`・`falls`・`high`・`low`・`first_rise`・`first_fall`・`last_rise`・`last_fall`（数と秒。後の 4 つは窓の始まりから: D0 の周期ごとの `first_rise(D1) - first_rise(D0)` は遅れ）、範囲の表の値の `線.項目`（`D0.frequency`、`A0.top`）、名前だけでほかの項目（両方が同じ線の周期ごとならその周期の値、ほかは範囲の値。読み合う順に求め、ほかを通して自分を読む項目は断る）、窓の秒の `span`、数、`+ - * /`、括弧、`abs`・`sqrt`・`log10`。読めないもの・無い線を指すものは断り、記録に残っていて求められないものは行に理由を出します。行の「直す」で定義を入力欄に戻し、× で限界ごと消します。測定の設定と一緒に残ります（`view/measures.json` の `custom`）。デスクトップのアプリでは Python の関数でも求められます（「求め方」の `python`。アプリを `--measures FILE.py`（複数なら繰り返す）か環境の `WIRESKEIN_MEASURES` で起こしたときに出ます）: `関数(線, ...)` は、そのファイルで `@wireskein.measures.measure` を付けた関数を、窓ごとに窓（始まり・終わり・長さ・番号・それまでの表の値）とその中の線（アナログの線は numpy のサンプル、デジタルの線は水準と変化）で呼び、返した数を値にします。アプリは `python -m wireskein.measures FILE... --serve`（WIRESKEIN_PYTHON、無ければ python3）を 1 回起こして動かしたままにし、項目を求めるたびに JSON を 1 行で頼んで 1 行の答えを読みます（`wireskein-measure/1`、サンプルと変化で 400 万まで。src/wireskein/measures.py、crates/wireskein-view/src/custom_process.rs）: ビューを動かしても起こし直さず、ファイルが変われば次に頼む前に読み直し、止まっていれば起こし直し、300 秒答えなければ止めて（項目の行にそう出す）、アプリが終わるときに止めます（標準入力を閉じるので、アプリが強制終了しても終わる）。関数の print は標準エラーへ。web のアプリには Python がないので、その項目の行は求められないと出します。項目を求めるのは provider で（`custom::MeasureProvider`: 式のものが入っていて、ほか（後の Python のもの）は並べて足す。無い provider の項目は残して「計算できない」と出す）。チャンネルのパネルの並べて比べる記録のアナログの線は、主の記録の同じ名前の線と同じに見せます: プローブ・オフセット・単位・縦の範囲。比べる記録の演算の線は、既定では主の記録の式です（同じ式を比べる記録の見せる値で作り、主の記録の式が変われば作り直す。両方で同じ線になる）。比べるパネルの「自分の演算の線」（`Command::SetReferenceMath`）で、その記録のファイルの配置が持つ式に（`view/layout.json` の `math`、ここでの見せる値で）。ほかのアナログの線と同じに比べる記録の線の下に描きます。閾値の線も同じ規則です: 既定は主の記録の閾値で（比べる記録のアナログの線のここでの見せる値で作り、主の記録の閾値・プローブ・オフセットが変われば作り直す）、「自分の閾値の線」（`Command::SetReferenceDerived`）でその記録のファイルの配置が持つもの（`view/layout.json` の `derived`、ここでの見せる値で）に。ほかのデジタルの線と同じに比べる記録の線の下に描き、同じ名前の線として違いを探します。アナログの線の「閾値」は、その線からデジタルの線（`名前_d`）を作ります: 1 つの値か、ヒステリシス付きの `LO..HI`（HI を越えたら高、LO を下回ったら低）、見せている単位で。解析・パターン検索・測定・CSV はほかの線と同じに読み、範囲を記録に書き出すときは入れません。「自動で合わせる」（ビューの帯の ≈、コマンドパレットとデスクトップの表示のメニューの `view.autoset`。`Command::Autoset`）は、オシロの autoset を記録に: 出ている最初のアナログの線の 5 周期をビューに、その真ん中の立ち上がりの交差をビューの真ん中に（周期は、最小と最大の真ん中を立ち上がって越える所のうちビューの真ん中に近いものの間の中央値。振れ幅の 10 分の 1 のヒステリシス、前後 100 万サンプルの中で）。それから出ているアナログの線をすべてそのビューのデータに合わせます。周期のない線（交差が 3 つ未満）では時間はそのまま。アナログの線が出ていなければ、出ている最初のデジタルの線で合わせます: 立ち上がりの間の中央値（ビューの真ん中の前後 16 個まで）を周期に、その 5 つ分をビューに、真ん中に一番近い立ち上がりをビューの真ん中に。立ち上がりが 3 つ未満なら断り、ビューはそのまま。チャンネルのパネルで選んだ線は、まとめて 1 つずつ上下に動かせます（「選んだ線」の横の ▲ ▼）。チャンネルのパネルの行は取っ手（↕）をドラッグしてほかの行に落とせます: 行の上半分ならその前、下半分なら後へ。選んだ線をドラッグすると選んだ線を全部、その順のまま動かします。波形の横の名前も同じにドラッグで動かせ（落とした行の上半分ならその前、下半分なら後。選んだ線は選んだ線を全部連れて）、名前を Ctrl+クリック（⌘+クリック）で線を選ぶ・外す（選んだ名前はアクセントの色）。選んだ線はチャンネルのパネルと波形の横で同じです（`Command::PickChannels`、`Session::picked`、`rows_dropped`）。注記は、波形の上の、線の時刻を矢印で指す文字の箱です（Shift+M、波形のメニューの「ここに注記（矢印付きの箱）を置く」、マーカーのパネルの「注記を置く」: ポインタの所、その下の線に）。線の範囲も指せます（波形のメニューとコマンドパレットの `callout.add_range`「選んだ範囲に注記（帯と箱）を置く」、マーカーのパネルの「選んだ範囲に置く」: 線の上の帯で両端に印、矢印は真ん中を指す）。箱をドラッグで動かし、矢印の先をドラッグで別の時刻・線を指します（箱はそのまま。範囲は長さを保つ）。箱の右下の角をドラッグで箱の大きさを変えます（文字より狭くすると文字をその幅で折り返し、空白で、なければ全角の文字の前後で、なければ語の中で。和文の禁則に従う（句読点・閉じ括弧・小書きの仮名・長音を行の頭に、開き括弧を行の終わりに置かない。前の文字ごと次の行へ）。箱は折り返した文字より低くはならない。マーカーのパネルの ▭ で文字の大きさに戻す）。箱をダブルクリックでその場で文字を直します（Ctrl+Enter かほかを押すと決まり、Escape でやめる）。1 つの注記で複数の線を指せます: マーカーのパネルの ↗ で、選んだ線（名前の Ctrl+クリック）のうちまだ指していないものそれぞれへ、同じ時刻か範囲に箱から矢印を足します（矢印の先はそれぞれドラッグで動かし、注記の下に一覧。矢印ごとに色を選び、◌ で注記の色に戻す、× で消す）。マーカーのパネルに一覧（色を選ぶ、押して飛ぶ時刻か範囲、線、⟷ で選んだ範囲を指す・↓ で 1 つの時刻に戻す、直せる文字、× で消す）。マーカーと一緒に記録に残り（`view/callouts.json`、[ファイル形式](wireskein-format.ja.md) §5.10。変えるとマーカーと同じく未保存）、範囲を切るときはマーカーの点と同じに切ります。開いている記録のファイルが読んだ後にディスクで変わると（ほかの道具が書いた。web のアプリは `wireskein gui` のサーバーのファイルを ETag で）、帯で知らせます: 「読み直す」（未保存のものは先に聞く。区画と表示はそのまま）、「このままにする」（また変わるまで知らせない）、「変わったら読み直す」（以後は変わるたびにすぐ読み直す。コマンドパレットとデスクトップのファイルのメニューの `file.auto_reload`。デスクトップは設定に、web はブラウザに残る）。未保存のマーカーがあるときは自動でも先に聞き、やめるとその変化ではもう聞きません（帯は残る）。チャンネルの下の「演算の線」は、ほかのアナログの線から線を作ります（`M1` など、打った名前でも）: アナログの線の名前・数・`+ - * /`・括弧の式で、見せる値で（差動の組の `P - N`、電力の `A0 * A1`、`A0 * 2.5 + 0.1`）、単位は元の線のものから。パネルのその行で式を直せます（空で消す）。その行のプローブ・オフセット・単位は、ほかのアナログの線と同じにその線に当たります（式で計算してから × プローブ + オフセット）: そのとおりに描き・測り・書き、後の演算の線と閾値もそれを読みます。式で使える関数は、最初に出てくる線のサンプルの上で（間隔 `dt` 秒）: `abs(x)`。`sqrt(x)`（0 より下は数でない。単位 `√U`）。`integ(x)` は最初のサンプルからの台形の積分（そこで 0、以後は前の値に `(x[i-1] + x[i]) / 2 * dt` を足す。数でない値のある区間は足さない。単位 `U·s`: 電流から電荷、電力からエネルギー）。`deriv(x)` は傾き（`(x[i+1] - x[i-1]) / (2 * dt)`、両端は片側、サンプルが 1 つなら数でない。単位 `U/s`）。`avg(x, W)` はその時までの W 秒のサンプルの平均（`max(1, floor(W / dt + 0.5))` 個、始まりは少ない。累積和の差で、数でない値はそれを含む窓を数でなくする）。`lowpass(x, F)` は角が F Hz の一次の低域通過フィルタ（RC のもの: `rc = 1 / (2 * pi * F)`、`a = dt / (rc + dt)`、最初の数のサンプルで `y = x` から `y[i] = y[i-1] + a * (x[i] - y[i-1])`。数でない値は数でないを返し `y` はそのまま）。`highpass(x, F)` は残り、`x - lowpass(x, F)`（一次の高域通過フィルタ）。`median(x, W)` はその時までの W 秒のサンプルの中央値（窓は `avg` と同じ。偶数個なら真ん中の 2 つの平均。中央値が 0 のときは窓の 0 の符号によらず 0.0（-0.0 にしない）。窓が動くたびに並べ直さず 2 つのヒープで順を保つので、広い窓でも狭い窓とほぼ同じ速さ。窓に数でない値があれば数でない: とげを除くフィルタ）。中には式を書けます（`integ(abs(I))`、`avg(P - N, 1e-3)`、`median(lowpass(A0, 1e4), 2e-4)`）。「スペクトル」のパネル（コマンドパレットの `spectrum.show`）はアナログの線（演算の線も）の振幅スペクトルを見せます（オシロの FFT）: 選んだ範囲（選んでいなければ表示中。表示中か区画全体も選べる）の見せる値のサンプルを 1048576 個まで（多ければ最初から）、窓（矩形: なし、既定のハン、ハミング、ブラックマン、フラットトップ）を掛け、2 のべき乗まで 0 で埋めて 64 ビットの浮動小数点で変換し、各ビンの振幅を片側にして窓の和で割ります。振幅 A の正弦波はそのビンで A（ビンの間では小さく、矩形で最大 36 %、ハンで 15 %。フラットトップは正しく読め、山は一番広い）。dB（線の単位での振幅の 20 log10、ボルトなら dBV）かそのままで、0 Hz からサンプルの速さの半分まで。サンプルの数、変換の点の数、ビンの間の Hz、0 Hz より上の一番高いビン、ポインタの所の周波数とレベルも出します。一番高いビンはビンの間も読みます（「ビンの間」: そのビンと両隣の振幅の自然対数を通る放物線の頂点、ビンから半分まで。ハンで正弦波の周波数をビンの 20 分の 1 以内、振幅を 2 % 以内）。「分割」N で範囲を等しい N 個に切り（端の余りは除く）、それぞれを変換して（ビンは N 倍の幅）まとめます: 振幅の二乗平均の平方根（電力の平均: 一定の正弦波は同じに読め、ノイズのばらつきが減る）、または「最大の保持」でビンごとの最大。「時間をまたいで最大を保持」で、続けて出るスペクトル（繰り返しやリングの取り込みが来るたび、ビューを動かしたとき）のビンごとの最大を残します: 残した数を出し、「保持を消す」でやり直し。ビンの違うスペクトル（ほかの線・速さ・窓・分割、長さの違う範囲）になると自分でやり直します。「半分重ねる」で片を Welch の方法のように重ねます: それぞれ `2 len / (N + 1)` サンプル、次の片は片の半分あと（片の数は同じで、それぞれ長く、ビンは細かい）。スペクトルの上にマーカー 2 つ: クリックで 1 つ目、Shift+クリックか右クリックで 2 つ目をその周波数に（「最大へ」でビンの間で読んだ最大の所に、× で消す）。それぞれ一番近いビンのレベルと、2 つ目から 1 つ目を引いた差（Δ 周波数とレベル: dB、またはそのままの振幅の差）を出します。「周波数を対数で」で横軸を対数に（0 Hz の上の最初のビンからサンプルの速さの半分まで、10 のべきごとに線）。「位相」でレベルの代わりに各ビンの位相を度で描きます（-180°〜180°）: 最初の片の、範囲の始めからの位相（変換の `atan2`: 範囲の始めから始まる cos が 0°、sin が -90°。ビンの上の正弦波でちょうど）。最大より 60 dB を超えて低いビンは描きません（位相はノイズのもの）。最大の位相とマーカーそれぞれの位相をレベルの横に出します。この 2 つは描き方だけを変え、計算し直しません。線・サンプル・範囲・窓・分割（と重ね方）が変わったときだけ計算し直します（web のアプリはパネルを出している間だけ）。「XY」のパネル（コマンドパレットの `xy.show`）はアナログの線どうしを描きます（オシロの XY: リサージュ図形、部品の特性の曲線）: 選んだ範囲（選んでいなければ表示中、または全体）で、X のサンプルごとに時刻の一番近い Y のサンプル（表示の値: プローブとオフセット込み。演算の線も）を、それぞれの最小から最大の正方形の上に時刻の順に結びます。4096 点まで（越えると X のサンプルを k 個おき）。X と Y は選ばなければ最初の 2 本のアナログの線（⇄ で入れ替え。選んだ線がなくなれば（演算の線を消したなど）選んでいないのと同じ）。点の数とそれぞれの線の範囲を出し、デスクトップのアプリはポインタに一番近い点を読みます。「時刻で色」で点を最初の点の色から最後の点の色へ（青・青緑・黄・赤。その帯の両端に 2 つの時刻）描き、図形の向きとずれていく所が見えます。正方形をクリックするとカーソル A、右クリック（か Shift とクリック）で B を、一番近い点（正方形の 3 % 以内）か、なければその所に置きます。それぞれの X と Y、両方あれば差とその間の傾き（ΔY/ΔX。Y の単位 / X の単位）を出します。カーソルは X と Y を入れ替えると一緒に入れ替わり、別の線を選ぶと消えます。パターン検索はアナログの線の横切りも取ります（「アナログ」。記録の中で探すアナログのトリガなので、取り込んだ機材がそのトリガを持たなくても使えます）: 線、上へ・下へ・どちらでも（↑ ↓ ↕）、レベル（空なら範囲の線の最小と最大の真ん中）、ヒステリシス（空ならその振れ幅の 1/10。線がレベルからそれだけ両側へ行かないと横切りにならない）、ホールドオフ（前に取った横切りからその間の横切りは数えない）。当たりは横切り（レベルを越えた最初のサンプル）のうち、デジタルの線に求めたレベルが合う所です（線のエッジ・幅・バスとは一緒にしない）。段の検索の段にもでき、デジタルの線のエッジの後、時間内のアナログの横切り、という段のトリガになります。「当たりにマーカー」（コマンドパレットの `pattern.mark_hits`）は当たりごとに T1、T2、… のマーカーを置きます（1,000 まで）。取り込みのソフトウェアのトリガはアナログの線を取りません。「残光」のパネル（コマンドパレットの `persist.show`）はアナログの線の周期を重ねて描きます（オシロの残光を記録で）。選んだ範囲（選んでいなければ表示中、または全体）で、トリガのレベルを越える所（立ち上がりか立ち下がりを選ぶ。レベルは入れなければそこでの線の最小と最大の真ん中、単位は付けても付けなくても。振れ幅の 10 分の 1 のヒステリシス。自動で合わせると同じ見つけ方）のうち、前に回を始めた所から入れた「ホールドオフ」の間にないもの（入れなければすべて。オシロと同じに、縁の間のグリッチやラントをトリガにしない。周期はすべての所から求める）ごとに、そこを真ん中にして 1〜16 周期（決めなければ 2。周期はその間の中央値）を 1 回分として描きます（トリガのように）。範囲に収まらない回は除き、4096 回を越えると k 個おき。どの回のサンプルも（表示の値、結んで）回の時間と、縦は範囲の最小から最大か、選べば線の表示の範囲（外は描かない。画面と同じ）の升（パネルの画素ほどの数、縦横それぞれ 32 の倍数に切り上げ、64 × 32〜2048 × 1024。パネルが大きさを伝えるまでは 256 × 128。升を引き伸ばして段にしない）で数え、升ごとに数の対数を最大のものと比べた明るさで描きます（1 回だけでも見える）。線がよく通る所ほど明るく、まれなグリッチは薄く出ます。選ばなければ最初のアナログの線。重ねた数・周期・線の範囲・トリガ・升の両端と真ん中の時刻を出し、レベルを升の上に横線で描きます（範囲のサンプルが 2^20 を超えるときは始めの分を読み、そう出します）。「マスクの試験」は回ごとに、線が通ってよい帯で試します。帯は回から作るか（列ごとに真ん中の時刻の回の値の中央値: いつもの通り道で、まれなグリッチに引っ張られない。その左右の幅（入れなければ回の 1/128、時間で入れる）の中の最小と最大に、上下の幅（入れなければ振れ幅の 1/20、値で入れる）を足したもの）、良いと分かっている所で作って保ち（「この帯を保つ」）、別の所（範囲や対象を変えて）で試します（長さの違う回で作った帯ならそう出します）。帯の外にサンプルが 1 つでもある回は外れ: 試した回のうち外れた回と外れたサンプルを数え、帯の縁と外れたサンプルを回の上に描き、◀ / ▶ で前 / 次の外れた回を波形の真ん中に（拡大はそのまま）。オシロのマスクのように、線が入ってはいけない所を多角形で手で描けます: 「多角形を描く」で升の上を角ごとにクリックし（回の横の位置と値で持つので、升を大きく描いても縦の範囲を変えても線の時刻と値の所のまま）、「閉じる」（角は 3〜256、多角形は 32 まで）。どれかの中にサンプルがある回は外れで、帯と一緒にも多角形だけでも試せます（「帯で試す」を外すと帯の縁も描きません）。「多角形を消す」、1 つずつはそれぞれのボタンで。角はドラッグで動かし、右クリックで消せます（角が 3 つなら多角形ごと）。辺をクリックするとそこに角を足し（`MaskCmd::InsertCorner`）、多角形の中をドラッグで丸ごと動かし、Ctrl（⌘）を押しながらなら写します（`MovePolygon`・`CopyPolygon`: 横は回の上に収まるところまで、形はそのまま）。ボタンの横の「写す」は回の 1/20 横に写します。多角形・保った帯・帯の幅はマーカーを保存するときに記録に残り（マーカーと同じく未保存になる。`view/mask.json`、[ファイル形式](wireskein-format.ja.md) §5.11。作った線も一緒に）、開くとまた読みます。マスクの編集（多角形や角を描く・動かす・消す、帯を保つ・放す、帯の幅、帯を試すか。試験の入り切りは除く）は「この帯を保つ」の横の「取り消す」で取り消し、「やり直す」でやり直せます（それぞれ数つき。コマンドパレットの `mask.undo`・`mask.redo`、`MaskCmd::Undo`・`Redo`）: 最後の 64 回を持ち、新しい編集で取り消した分は消え、別の記録を開くと全部消えます。取り消しも編集と同じく未保存になります。Ctrl+Z はどの道具の編集でも最後のものを取り消し、Ctrl+Shift+Z でやり直します（コマンドパレットの `edit.undo`・`edit.redo`、`Command::Undo`・`Redo`）: マスク、マーカー（足す・消す・動かす・名前・メモ・色）、吹き出し（足す・消す・動かす・指す所・大きさ・文・色・範囲・矢印）、線の並びと見た目（名前・色・高さ・隠す・アナログの範囲や単位・行の移動・グループ・バス）、算術の線と閾値の線、測定の表（測る線・見せる項目・限界・レベル・自分の項目）、注釈の帯の手の直し（ヒント）、パターン、自動化の規則、手で頼んだ解析（手で足した・外したバス、区間だけの解析。取り消すと読み直す）、足したメモ、キーの割り当てを、マスクの「取り消す」「やり直す」と 1 つの順で。メモは書き換えも消しもしない（記録の日誌）ので、メモの取り消しはそれを取り消すメモを足し（`{"kind": "withdraw", "note": N}`、[ファイル形式](wireskein-format.ja.md) §5）、記録のパネルは取り消し線で出します。やり直しはその取り消しを取り消します。キーの割り当ては規則と同じく、どの記録でも取り消せます。マーカー・吹き出し・アナログの線の縦の目盛りのドラッグは、離すまで 1 つの編集です。最後の 64 回を持ち、別の記録を開くと消えます。デスクトップのアプリでは「編集」のメニューとメニューの列のボタン、web のアプリでは上の列のボタンでも取り消し・やり直しができ、何を戻すかの名前（「取り消す: マーカーを動かす」）が出ます。入れる箱の中では Ctrl+Z・Ctrl+Y はその箱の取り消しです。表示を前に戻す（Backspace）は編集でなく、別のままです。計算はどれも 64 ビットの浮動小数点でここに書いた順に行い、アプリ（描くのは 32 ビットで持つ）と両方のコマンドラインの `convert OUT.csv` で同じです（値は 64 ビットのものを Python の `repr` の形で、数でないものは `nan`）。両方のコマンドラインは同じ文字を書きます。時刻の違う線は最初の線のサンプルの時刻でサンプルの間を読みます（時刻は刻みで: 最初のサンプルの `t0_ticks` と間隔 `tick_hz / rate_hz`、どれも二つの整数の 64 ビットの割り算）。ほかのアナログの線と同じに描き・測り・CSV に書き、閾値でデジタルの線も作れます。線の並びは記録に残ります（`view/layout.json`、[ファイル形式](wireskein-format.ja.md) §5.5。作った線も一緒に）。解析に与えたヒントも残ります（`view/hints.json`、§5.6。`--hint` と同じ形、[分析の形式](analysis-format.ja.md) §4.1）。「選んだ範囲だけ解析する」（解析のパネル、波形のメニュー、コマンドパレット）は区画のその範囲だけを読み（範囲の外の線の変化は除き、レベルは保つ）、「解析し直す」でもそのまま、「区画の全体を解析する」まで続きます。範囲はマーカーを保存するときに記録に残り（`view/analysis.json`、[ファイル形式](wireskein-format.ja.md) §5.9）、区画を開くとまた読みます。どちらからも、見ている区間の解析を `wireskein analyze --mode all` と同じ文書で書き出し、注釈の行を `wireskein annotate --save` と同じにファイルに残せます。「自動化」のパネル（コマンドパレットの `auto.show`）には、アプリが自分でする動作の規則を置きます（オシロの Actions にあたるもの。`Command::Auto`、crates/wireskein-view automation.rs）: 事象（「取り込みが終わった」: 記録が開きジョブが終わってから、数は落ち。「マスクの試験で外れ」: その記録で見た一番多い数を超えた外れた回。「測定の限界を外れた」: その記録で見た一番多い数を超えた外れ。「取り込みでデータ落ち」: 落ちのある取り込みの終わり、終わりの前に。「解析が終わった」: 解析が入った、数は主張の数。「パターンの検索で当たり」: 当たりのある検索の終わり、数は当たり。「run の確かめが NG」: NG の結果のある run の確かめの終わり、数はその結果。規則を入れる前に終わったものは事象にしない）が起き、数が N 以上、その時の測定の表で条件（「条件:」: 表の値の式 2 つを比べる。`D0.frequency > 1e6`・`power < 0.5`。自分の項目の式の言葉で `LINE.QUANTITY`・項目の名前・数、`< <= > >= == !=`。波形を窓で読むものは断る。表が無い・値が無いときは満たさない）、N 回おき・N 回まで（達すると規則は自分で切れる）なら、動作を順に、失敗したらそこまで: コマンドパレットのコマンドを id で（`capture.repeat` で次の取り込み: 取り込みの輪になり、回数で止まる）、「保存:」名前の型（デスクトップのアプリ: メモリーの取り込みをそこに書く。`{date}` は UTC の時刻 20261209T153000Z、`{n}` は規則が動いた回数、`{title}` は記録の名前。アプリの作業ディレクトリから、ディレクトリは作り、在るファイルには書かない）、「その所にマーカー」（新しい外れた回の横切り・限界の外れ・パターンの当たりごとに。同じ所に 2 度付けない、1 回に 100 まで）、「知らせる:」アプリの中に出す文（`{event}`・`{count}`・`{n}`・`{date}`・`{title}`・`{file}` を埋める。web のアプリではパネルの「ブラウザの通知にも出す」を入れると、許可を求めてからブラウザの通知にも出す。デスクトップのアプリではパネルの「OS の通知にも出す」を入れると（設定に残り、どのタブにも効く）、OS の通知にも出す: Linux は `notify-send`、macOS は `osascript`、Windows は Windows PowerShell のトースト。文は引数か環境変数で渡し、シェルは通さない（Windows では音と通知の PowerShell をコンソールの窓なしで起こす）。無ければ知らせと一緒に状態の行で言う）、「音を鳴らす」（デスクトップのアプリはシステムの音、web のアプリは短い音。後ろのタブの知らせと音も前に出さずにすぐ届き、知らせはタブの名前から始まる: 状態の行でも通知でも）、デスクトップのアプリでは「プログラム:」書いた引数（1 行に 1 つ）のままでプログラムを動かす（シェルは通さず、各行がそのまま 1 つの引数。`{file}` は前の動作が保存したファイル、無ければ記録のファイル、ほかは知らせると同じ）。標準入力は空、終わると終了コードと標準エラーの最後の行を規則の記録に、時間（指定が無ければ 60 秒、3600 秒まで）を過ぎたら止める（kill）。規則の前のプログラムが動いている間は起こさない、同時に 8 つまで。プログラムを動かすのはアプリの中で書いた規則だけ: ファイルから読み込んだプログラムの規則は切った状態で入り（記録に理由）、パネルで読んでから入れる。自動化の API（§7.1）からはプログラムの規則を入れる・入れ直すのを断る（403）。web には無い。表に並べます: 入り切り、事象と条件、動作、動いた回数、最後の時刻と最後の記録（20 件まで残す）。「直す」で入力欄に戻して置き換えます。規則はアプリが持ち（デスクトップは設定、web はブラウザ。新しいタブにも渡す）、ファイルに書き出し・読み込みます（`{"wireskein_rules": 1, "rules": [...]}`、同じ名前は置き換え）。動作がその場で変えたもの（足したマーカー、開いた記録）は事象にしません。動作が始めた取り込みの終わりは新しい事象です。自動化の API の事象（§7.1）は外のスクリプトから同じことをする道です。

### 7.1 デスクトップのアプリの自動化の API（P）

同じコンピュータのほかのプログラムや AI のエージェントが、デスクトップのアプリが見せているものを読み、コアのコマンドそのままで操作する口です。127.0.0.1 の HTTP。暫定（P）で、パスと答えは 1.0 の前にも後にも変わりえます（答えの `api` が出している版）。

**開き方。** `wireskein-gui --listen`（`--port N` でポート。既定は空いているどれか）、または ファイル → 「ローカルの API を開く」（gui.json に残る）。始めるたびに新しいトークンを作り、`{"app", "api", "url", "port", "token", "pid"}` を gui.json の隣の `gui-remote.json`（別の場所は `--listen-file PATH` か `WIRESKEIN_GUI_REMOTE`）に書きます。ファイルは利用者だけが読め、止めると消します。どこで開いているかは状態の行に出ます。

**入れるもの。** ソケットは 127.0.0.1 だけで待ちます。要るのは、トークン（`Authorization: Bearer TOKEN` か `X-WireSkein-Token: TOKEN`）、`127.0.0.1:PORT` か `localhost:PORT` の `Host`、そして `Origin` が無く `Sec-Fetch-Site` が `none` 以外でないこと。ブラウザのページは断ります（CORS にも答えない）。ほかの Web サイトが自分の名前を使うなどしてここへ届かないように。本体は 64 MiB まで。答えは JSON で、誤りは `{"ok": false, "error": メッセージ}` と 400（分からない要求）、401（トークンなし）、403（Host、Origin）、404、422（コアが断ったコマンド。その前にしたものは `done`）。

**タブ。** 下のパスはどれも `?tab=I`（`GET /api/tabs` の番号。既定は前のタブ）を取ります。

| 要求 | 答え |
| --- | --- |
| `GET /api/info` | `{"app", "wireskein", "api", "tabs", "front", "lang"}` |
| `GET /api/tabs` | タブごとに `index`、`key`、`title`、`name`、`recording`、`file`、`front`、`busy`、`unsaved`、`window`（タブのウィンドウで開いている）、`window_id`（そのウィンドウのキー。1 つのウィンドウに複数のタブが入る） |
| `POST /api/tab` | `{"new": true}`、`{"switch": I}`（別のウィンドウのタブはメインのウィンドウに戻る）、`{"close": I}`（保存していないものがあれば、アプリの問いがそのタブで待つ）、`{"rename": I, "name": S}`、`{"move": I, "to": J}`、`{"detach": I}`（別のウィンドウに。前のタブなら別のタブが前に、残っていなければ新しい空のタブ。前のタブの後ろのまま、状態の行・パネル・キー・問いはそのタブのもの、そこで選んだこととメニュー・キー・パレットから頼んだことはそのタブに。そこで、またはこの API でそのタブに変えた言語・キー・スナップ・定義（アプリの中で書いたものも）・OS の通知はどのタブにも）、`{"detach": I, "window": W}`（`window_id` が `W` のウィンドウに入れて、そこで見せる）、`{"attach": I}`（メインのウィンドウに戻す）。タブの一覧を返す |
| `POST /api/open` | `{"path": FILE, "wait": true}`: 記録か run をアプリと同じに開く（前のタブが空でなければ新しいタブ）。`wait` なら読み終えて解析し終えてから答える |
| `GET /api/state` | 記録（`title`、`file`、`part`、`parts`、`ticks`、`tick_hz`、`seconds`、`lines`、`analog`）、時刻の基準、表示（`focused` と各ビューの `from` / `to`、範囲の欄の書き方の `text`）、カーソル（`a`、`b`、`delta_s`）、選んだ範囲、マーカー、選んだ項目、検索とパターンの当たり、測定の設定と外れ、解析、ヒント、一覧、仕事、`busy`、`unsaved`、待っている問い（`confirm`）、最後の誤り |
| `GET /api/claims` | 解析の主張: `index`、`title`、`protocol`、`verdict`、`score`、`roles`、`bus`、`params`、`hidden`、`confidence`、`layers`（`index`、`name`、`rows`、`columns`）。`relations` |
| `GET /api/rows?claim=C&layer=L&t0=&t1=&first=&count=` | 層の行のうち刻み [t0, t1)（または時刻の基準の時刻 `from` / `to`: `1ms`）にあるものの `first` から `count`（既定 1000、多くて 100 000）: `row`、`t0`、`t1`、`s0`、`s1`、`label`、`status`、`text`、`fields`。`total` |
| `GET /api/rows?list=ID&first=&count=` | 結果の一覧の行を、一覧の見せ方（絞り込み・並べ替え）のまま: `columns`、`rows`（`cells`、`status`、`hit`、`selected`）、`total` |
| `GET /api/measure?scope=view\|selection\|whole`（または `t0` / `t1`、`from` / `to`。`lines=A,B`） | 範囲の測定をその場で、SI の単位（秒、ヘルツ、0〜1 の割合、チャンネルの単位）で: 線ごとの項目の `values`（`period` などは `n`、`min`、`mean`、`max`、`sd`）、決めた限界の確かめ（`checks`）と外れ（`fails`、刻み付き） |
| `GET /api/periods`、`GET /api/delays?first=&count=`、`GET /api/pattern` | それぞれのパネルが見せているもの: 全周期の統計とヒストグラム、遅れ（行は刻みの `[from, to]`）、パターンとその段と当たり |
| `GET /api/commands` | コマンドの一覧: `id`、`en`、`ja`、`keys` |
| `GET /api/export?table=measures\|limit_fails\|periods\|delays\|pattern\|terminal&format=csv\|json`（端末は `term=ID`） | 道具の表を文字で: `name`、`mime`、`text`（コマンド `ExportTool` と同じ）。CSV の列: 測定は `line`、`kind`、`quantity`、`unit`、`value`、`n`、`min`、`mean`、`max`、`sd`、`limit_min`、`limit_max`、`checked`、`failed`、`verdict`。ほかは時刻を時刻の基準の秒（`_s`）と刻みで |
| `GET /api/screenshot?view=ID&t0=&t1=&width=&height=&scale=&panel=` | 波形のビューを PNG で（`image/png`）: `view`・範囲（刻みの `t0` / `t1` か時刻の `from` / `to`）・ポイントの大きさ（`width` / `height`。既定は今描いている大きさ、無ければ 1200 × 600）・1 ポイントの画素（`scale`、0.5〜4。既定はウィンドウの）を決めなければ、フォーカスのビューを今の見え方で。アプリが自分で描く（egui を CPU で）ので、ウィンドウを隠しても最小化しても、後ろのタブや別のウィンドウのタブでも、そのタブの部品から前に出さずに描ける（「表示を PNG で保存」も同じ。別のウィンドウのタブでも）。ユーザーのビューは変えない。記録が無ければ 409。`panel` があれば代わりにそのタブのパネルを、ウィンドウと同じに `width` × `height` ポイント（既定 800 × 600）・`scale` で描く: `persist`、`xy`、`spectrum`、`stats`（測定の表）、`periods`、`delays`、`pattern`、`measure`、`markers`、`channels`、`claims`、`search`、`jobs`、`info`、`run`、`decode`、`keys`、`capture`、`perf`、`compare`、`analysis`、`terminal-ID`（web のアプリのパネルの名前）。記録が無ければその時の見え方。ほかの名前は 400（名前の一覧を返す） |
| `GET /api/events?since=N&kinds=a,b&timeout=S` | 変わったことを待って返す（長いポーリング、既定 30 秒、多くて 300）: `{"events": [...], "next": N}`（次は `next` から。`since` が無ければ今から）。各事象: `id`、`time`（Unix の秒）、`kind`、タブのものは `tab` / `key`、と種類ごとの欄: `opened`（`recording`、`file`、`ticks`、`tick_hz`、`part`）、`closed`、`analysis`（`claims`、`origin`、`error`）、`jobs`（仕事ごとの `progress`、多くて 0.25 秒に 1 回）、`jobs_done`、`capture`（`state`、`fraction`、`elapsed_s`、`bytes`、`losses`、多くて 0.25 秒に 1 回）、`capture_end`（`state` は done / failed、`lost`、`error`、`saved`）、`marker`（`id`、`name`、`at`、`end`）、`marker_removed`、`view`（フォーカスのビューが動いた: `view`、`from`、`to`、`text`。多くて 0.25 秒に 1 回、止まったら最後の位置）、`confirm`（問いが待つ: `reason`、`title`）、`error`、`tabs`（足した・閉じた・移した・別のウィンドウに・前のタブ: `front`、`tabs`）。最後の 2000 を取っておく。`Accept: text/event-stream`（または `?stream=1`）なら server-sent events で（`id`、`event` = 種類、`data` = JSON。`Last-Event-ID` で続きから。15 秒ごとにコメント）、相手が切るかアプリが止めるまで |
| `GET /api/buses` | パターンや限界が値を読めるバス: `source`（`{"Parallel": 名前}` は線を束ねたバス、`{"Words": {"claim", "layer", "field"}}` は解析の層の値）、`label` |
| `POST /api/command` | コアの JSON のコマンド（`"ZoomIn"`、`{"ShowRange": {"t0": 0, "t1": 1000}}`）、その並び（順に）、または `{"command": C, "wait": true, "timeout": 秒, "save_to": PATH}`。答えは `{"ok": true, "outcomes": [...]}` で、それぞれ `{"kind": "none"}`、`{"kind": "text", "name", "mime", "text"}`（書き出し）、`{"kind": "file", "name", "mime", "size"}`（マーカー入りの記録）、`{"kind": "ui", "action"}`（アプリがする: パネルを前に）。`save_to` なら文字やファイルをそこに書く。`wait` ならそのタブの仕事が終わってから（多くて 600 秒）、仕事が作ったもの（`deliveries`: 書き出した解析の文字）と一緒に答える |

コマンドはアプリのボタンとキーが出すものと同じ（crates/wireskein-view の `Command`、serde の JSON: 欄のない形はその名前、欄のある形は `{"名前": {...}}`、値 1 つは `{"名前": 値}`）。例: `{"OpenPath": {"path": "a.wireskein", "part": 0}}`、`{"ViewTimeText": "1ms..2ms"}`、`{"AddMarker": {"t": 1500, "name": "here"}}`、`{"SetCursor": {"which": "A", "t": 1000}}`、`{"SelectRange": {"t0": 0, "t1": 5000}}`、`{"Analyze": {"hints": {"reject": [{"protocol": "spi", "lines": ["D0", "D1"]}]}}}`、`{"Search": "nack"}`、`{"Measure": {"LimitText": {"line": "clk", "quantity": "period", "min": "", "max": "21us"}}}`、`{"Delays": {"From": {"line": "data", "edge": "Any"}}}`、`{"Pattern": {"BusText": {"stage": null, "source": {"Parallel": "AB"}, "text": "0x10..0x1f"}}}`（パターンにバスの値の条件: 等しい `0x50`、等しくない `!=5`、範囲 `0x10..0x1f`、その外 `!16..31`）、`{"Measure": {"Bus": {"source": {"Words": {"claim": 0, "layer": 1, "field": null}}, "on": true}}}`（バスの値を測定の表の行に。項目 `value` にほかと同じく限界）、`{"ExportTool": {"table": "Measures", "format": "Csv"}}`（`LimitFails`、`Periods`、`Delays`、`PatternHits`、`{"Terminal": ID}`）、`{"SetBands": {"kind": "Pattern", "on": false}}`（目盛りの下の帯: `Limits`、`Pattern`、`Delays`。状態の `bands`）、`"ExportAnalysis"`、`"SaveMarkers"`、`{"Unsaved": "Discard"}`（待っている問いへの答え）。

```sh
F=~/.config/wireskein/gui-remote.json          # Windows は %APPDATA%\wireskein\
URL=$(jq -r .url "$F"); TOKEN=$(jq -r .token "$F")
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/state" | jq .view
curl -s -H "Authorization: Bearer $TOKEN" -d '{"ShowRange": {"t0": 0, "t1": 100000}}' "$URL/api/command"
curl -s -H "Authorization: Bearer $TOKEN" -d '{"command": {"Analyze": {"hints": {}}}, "wait": true}' "$URL/api/command"
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/rows?claim=0&layer=1&from=1ms&to=2ms" | jq '.rows[].text'
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/measure?scope=whole&lines=clk" | jq '.lines[0].values.period'
curl -s -H "Authorization: Bearer $TOKEN" -d '{"command": "ExportAnalysis", "wait": true, "save_to": "/tmp/a.json"}' "$URL/api/command"
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/screenshot?from=1ms&to=2ms&width=1200&height=500" -o view.png
curl -sN -H "Authorization: Bearer $TOKEN" -H "Accept: text/event-stream" "$URL/api/events"
```

Python から（標準ライブラリだけ）: `wireskein.gui_remote`。

```python
from wireskein.gui_remote import connect
app = connect()                      # トークンのファイルの URL とトークン
app.command({"ShowRange": {"t0": 0, "t1": 100000}})
print(app.state()["cursors"])
app.command({"Analyze": {"hints": {}}}, wait=True)
for c in app.claims()["claims"]:
    print(c["title"], c["verdict"])
print(app.measure(scope="whole", lines=["clk"])["lines"][0]["values"]["frequency"])
open("view.png", "wb").write(app.screenshot(start="1ms", end="2ms", width=1200, height=500))
for e in app.watch(kinds=["analysis", "capture_end"]):     # 長いポーリングを続ける（until=秒 でその間だけ）
    print(e["kind"], e["tab"])
```

**web のアプリ**はサーバになれません（ブラウザのページ）が、ページの中のスクリプトに同じ API を `window.wireskein` で出します（暫定、`api` 1）。ブラウザのコンソール、試験の道具（Puppeteer、Playwright）、拡張からそこに届きます。セッションについての要求はタブの worker の中のコアが答えるので、答えはデスクトップと同じです（`/api/state`、`/api/claims`、`/api/rows`、`/api/measure`、`/api/periods`、`/api/delays`、`/api/pattern`、`/api/commands`、`/api/export`、`/api/buses`、`wait` 付きの `POST /api/command`。`save_to` はない: ページにパスはない）。画面が答えるのは `/api/info`（`app` は `wireskein-web`）、`/api/tabs`（`key` と `window` のほかは上と同じ）、`POST /api/tab`（`new`、`switch`、`close`、`rename`、`move`、`detach`: URL から開いた記録を新しいウィンドウで）、`POST /api/open`（`{"url": URL}`: 取ってくる）、`/api/screenshot`（引数は同じ。コアが自分のビューを描き、ページが 2D の canvas に塗る: GPU は要らず、後ろのタブや隠れたページでも描ける。body は PNG の `Blob`。`panel` は同じ名前・同じ 400 で、パネルを画面の外に `width` × `height` の CSS px でもう 1 つマウントし SVG の `foreignObject` を通して写す。画面のパネルはそのまま動く。後ろのタブは描く間だけ前に出し、前にあったタブに戻す。1 枚ずつ）、`/api/events`（種類は同じ、`tabs` は画面の。2000 個まで。SSE はなく、代わりに `on`）。`request(method, path, {query, body, tab})` は `{status, body}` を返します。ほかに `info()`、`tabs()`、`state(tab)`、`claims(tab)`、`rows(query, tab)`、`measure(query, tab)`、`commands()`、`command(c, {wait, timeout, tab})`、`open(url | File)`、`screenshot({tab, view, t0, t1, from, to, width, height, scale})`、`panelShot({panel, tab, width, height, scale})`、`saveScreenshot(ask, name)`（ダウンロード）、`events({since, kinds, timeout})`、`on(kind | "*", f)`（止める関数を返す）は body を返し、誤りは投げます。どの事象も `window` に `wireskein-event`（`detail` が事象）として出します。パネルの「PNG で保存」も同じ描き方です。`wireskein gui` のサーバの API は web のアプリのためのもので、これとは別です（上）。

```js
const st = await wireskein.state();
await wireskein.command({ Analyze: { hints: {} } }, { wait: true });
wireskein.on('marker', (e) => console.log(e.name, e.at.label));
const png = await wireskein.screenshot({ from: '1ms', to: '2ms', width: 1200, height: 500 });
```

### 7.2 MCP のサーバ（P）

`wireskein mcp` は stdio の Model Context Protocol のサーバです（JSON-RPC 2.0、1 行に 1 つ。標準ライブラリだけ）。AI のエージェントのクライアント（Claude Code、Claude Desktop、IDE）がこれを起動し、道具を呼びます。`gui_` の道具は §7.1 の API でデスクトップのアプリと話します。トークンのファイル（`--file PATH`。既定は gui.json の隣の `gui-remote.json`、または `WIRESKEIN_GUI_REMOTE`）から、最初にそれを呼んだときにつなぎます: 先にアプリを `wireskein-gui --listen`（または ファイル → 「ローカルの API を開く」）で起動しておきます。無ければ、そう言う誤りを返します。`analyze_file` と `decode_file` はアプリなしで動きます: `wireskein analyze` / `wireskein decode` を走らせ、その文書（`wireskein-analysis/1`）を、既定では要約して返します。暫定（P）で、道具・入力・答えは変わりえます。

`wireskein mcp [--file PATH] [--timeout S]`（`--timeout`: アプリへの 1 つの要求にかけてよい秒、既定 30。待つコマンドは自分の時間を持つ）。`python -m wireskein.mcp` も同じ（コマンドラインのほかの import をしない）。答えは stdout だけに、知らせは stderr に出します。

| 道具 | すること |
| --- | --- |
| `gui_tabs` | アプリのタブ（index、title、recording、file、front、busy、unsaved）とアプリ |
| `gui_open` | 記録か run をアプリと同じに開く（`path`、`wait`） |
| `gui_tab` | タブを新しく・前に・閉じる・名前・移す・別のウィンドウに・戻す（`action`: `new`、`switch`、`close`、`rename`、`move`、`detach`、`attach`。`index`、`name`、`to`） |
| `gui_state` | タブが見せているもの: 記録、表示、カーソル、選んだ範囲、マーカー…（`fields` でキーを選ぶ） |
| `gui_claims` | 解析の主張とその層 |
| `gui_rows` | 主張の層の範囲の行（`claim`、`layer`、刻みの `t0` / `t1` か時刻の `from` / `to`、`first`、`count`）、または結果の一覧の行（`list_id`） |
| `gui_measure` | 範囲の測定（`scope`、または `t0` / `t1`、`from` / `to`。`lines`）、限界の確かめ付き |
| `gui_set_limit` | 合否の限界を単位付きで（`line`、`quantity`、`min`、`max`。両方空なら無し）、それからその線を測る |
| `gui_periods`、`gui_delays`、`gui_pattern` | 全周期・2 つの線の間の遅れ・パターン検索: そのコマンドを先に（`setup`。`run` で探す）、それからパネルの中身 |
| `gui_command` | コアのコマンドを JSON で、または並び（`command`、`wait`、`timeout`、`save_to`） |
| `gui_commands` | コマンドの一覧（`query` で絞る） |
| `gui_screenshot` | 波形のビューを画像で（MCP の image の content、PNG）: 今の見え方、または `view`、`t0` / `t1` か `from` / `to`、`width` / `height`、`scale`。`panel` で代わりにパネル（`persist`、`xy`、`stats` など）。`save_to` でファイルにも。アプリのウィンドウを隠しても最小化しても動く |
| `gui_wait_event` | アプリの事象（§7.1 の `/api/events`）を `timeout` 秒まで待つ（`kinds`、`since`）: `events`、`next`、`timeout` |
| `gui_analyze` | ヒント（`hints`、`--hint` と同じ形）で区画を読み直し、待つ。主張を返す |
| `gui_marker` | 刻みか時刻にマーカー、`t1` / `end` で範囲。`name`、`note`、`save` |
| `gui_note` | 記録の記録簿にメモを足す |
| `gui_export` | 表を CSV か JSON で（`what`: `measures`、`limit_fails`、`periods`、`delays`、`pattern`、`term` 付きの `terminal`、`list_id` 付きの `list`。または `analysis`）。文字、または `save_to` |
| `analyze_file` | アプリなしでファイルに `wireskein analyze`（`path`、`hints`、`mode`、`part`、`window`、`pins`、`depth`。`detail` は `summary` / `full`、`max_items`、`out`） |
| `decode_file` | 仕様でファイルに `wireskein decode`（`path`、`spec`。ほかは上と同じ） |

`gui_tabs`・`gui_open`・`gui_tab`・`gui_commands`・`gui_wait_event` 以外の `gui_` の道具は `tab`（`gui_tabs` の index。既定は前のタブ）を取ります。時刻は区画の刻み、または区画の先頭からの時刻の文字（`"1.5ms"`）。

サーバは `logging` の capability を示します: クライアントが level を `info` 以下にすると（`logging/setLevel`）、アプリの事象を来たときに `notifications/message`（`logger` は `wireskein.events`、`data` が事象）で送ります（サーバの別のスレッドから）。`info` より上にすると止めます。そうしないクライアントは `gui_wait_event` を使います。

`resources`（`subscribe` と `listChanged` あり）、`completions`、`prompts`（`tools` と同じく `listChanged` あり）の capability も示します。リソースは、エージェントのクライアントが道具を呼ばずに読んだり添えたりできるものです:

| リソース | 中身 |
| --- | --- |
| `wireskein://app/tabs` | アプリのタブとアプリ。`gui_tabs` と同じ（JSON） |
| `wireskein://app/tab/{tab}/state`、`.../claims` | タブの状態と主張。`gui_state` / `gui_claims` と同じ（JSON） |
| `wireskein://app/tab/{tab}/screenshot` | タブの波形を見えているとおりに（PNG、`blob`） |
| `wireskein://file/survey{?path}` | アプリなしでファイルを 1 回読んだ概観: 各線の動き方（`wireskein survey --json`、20 区間、短くしたもの） |
| `wireskein://file/analysis{?path,mode}` | アプリなしでファイルを解析したもの（`mode` は `final` か `all`）。`analyze_file` の要約と同じ。ファイルの大きさと更新時刻が変わらない間は持っておく |

`resources/list` は `wireskein://app/tabs` と、アプリが（3 秒以内に）答える間は各タブの 3 つと、各タブのファイルの survey と analysis を返します。`resources/templates/list` は 5 つを URI テンプレート（RFC 6570。`path` はパーセントエンコード、絶対パスかサーバの作業ディレクトリからの相対）で返します。知らない URI は誤り -32002（`data.uri`）、読めなかったもの（アプリがない、ファイルがない、解析に失敗）は -32603 で理由を付けます。

クライアントはどのリソースも購読できます（`resources/subscribe` / `resources/unsubscribe` に `uri`。知らないものは -32002）。タブのリソースとタブの一覧は、アプリの事象（§7.1。要る間だけサーバが自分のスレッドで追う）で `notifications/resources/updated`（`params.uri`）を送ります: タブの `state` は開いた・閉じた・マーカーを足した・消した・表示が動いた・取り込みの終わり、`claims` はそれに解析を加えたとき、`screenshot` はそのどれでも、`wireskein://app/tabs` はタブを開いた・閉じた・動かしたとき。ファイルの survey と analysis は、ディスクのファイルが変わったとき（時刻と大きさを 2 秒ごとに見る）。クライアントが `notifications/initialized` を送った後は、一覧が変わったこと（タブを開いた・閉じた・動かした）を `notifications/resources/list_changed` で知らせます。道具とプロンプトの一覧はアプリが答えるかで変わります（`tools` と `prompts` を `listChanged` 付きで示す）: アプリの道具（`gui_*`）とそれを使うプロンプト（`find_pattern`、`check_timing`）は答える間だけ、`analyze_file`、`decode_file`、`analyze_recording` はいつも。アプリが答え始めた・答えなくなったことを `notifications/tools/list_changed` と `notifications/prompts/list_changed` で知らせます（事象と同じに追い、答えない間は 5 秒ごとに聞き直す）。一覧にない道具も呼べます（`gui_*` はアプリを始めるように言う）。`completion/complete` は、テンプレートとプロンプトの引数を打ちかけから補います: `tab`（アプリのタブの番号）、`path`（タブのファイル、次にディスクのディレクトリと記録 `.wireskein` / `.sr` / `.vcd`）、`mode`（`final`、`all`）、プロンプトの `quantity` と `lines`（前のタブの線）。多くて 100 個（`total`、`hasMore`）。知らないテンプレートやプロンプト、`argument.name` がないときは -32602。

プロンプト（`prompts/list`、`prompts/get`。引数は文字列）は、上の道具で作業を進める手順を書いた user のメッセージです: `analyze_recording`（`path` か `tab`、`focus`: バスを見つけ、やりとりを読み、おかしな所を探し、見つけた所に印を付ける）、`find_pattern`（`description` は必須。`lines`、`path`、`tab`: レベルとエッジは `gui_pattern`、復号した値は行から、時間の条件。当たりに印）、`check_timing`（`line` は必須。`quantity`、`min`、`max`、`path`、`tab`: 測り、限度を置き、外れを読んで印を付ける）。知らないプロンプトや必須の引数がないときは -32602 です。

クライアントへの登録は、たとえば `mcpServers` の設定（Claude Desktop の `claude_desktop_config.json`、プロジェクトの `.mcp.json`）に:

```json
{"mcpServers": {"wireskein": {"command": "wireskein", "args": ["mcp"]}}}
```

Claude Code なら `claude mcp add wireskein -- wireskein mcp`。`wireskein` が仮想環境の中にあるなら、`command` にそのフルパスを、または `python` と `["-m", "wireskein", "mcp"]` を書きます。
