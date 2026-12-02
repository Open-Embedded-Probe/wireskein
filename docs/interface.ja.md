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
| `convert IN OUT` | キャプチャを別の形式で書く: OUT の拡張子で `.sr` か `.vcd`、ほかは WireSkein | `--from S`、`--to S`、`--pins A,B`、`--part K` | S |
| `info FILE` | ファイルの中身: チャンネル、レート、欠落、meta、添付、メモ | なし | S（コマンド）。P（その文面） |
| `note FILE TEXT` | メモを足し、その番号を出す | `--json`（TEXT が JSON）、`--kind K` | S |
| `attach FILE NAME [SRC]` | ファイルを `attach/NAME` として入れる | `--text TEXT`、`--replace` | S |
| `annotate FILE` | 復号をビューア用の行にする（`decode/annotations.json`） | `--save`、`--hint`、`--threshold` | P |
| `align FILE` | アナログの線をロジックの刻みに、またはファイルを別のファイルに合わせる（`attach/alignment.json`） | `--reference CH`（必須）、`--via CH`（必須）、`--to OTHER`、`--threshold`、`--max-ppm X`、`--max-offset T`、`--apply-to A,B`、`--save` | P |
| `capture` | 機材から取ってファイルにする | `--source KIND:ADDRESS`（必須）、`-o`/`--output OUT`（必須）、`--list`（今ドライバから見える機材を `SOURCE<TAB>LABEL` で。`--source KIND` で絞る。ほかは要らない）、`--threshold VOLTS`（ロジックの閾値。閾値を設定できる機材、Rust のドライバ）、`--channels`、`--analog`、`--rate`、`--samples`、`--analog-rate`、`--analog-samples`、`--trigger`、`--pretrigger`、`--arm pretrigger\|now`、`--mode oneshot\|stream\|repeat`、`--segments K`、`--duration T`、`--on-loss stop\|continue`、`--glitch-filter NS`、`--timeout S`、`--fast RATES`、`--note TEXT` | S（コマンド、`--source`、`-o`、`--channels`、`--rate`、`--samples`、`--trigger`、`--pretrigger`、`--mode`、`--duration`、`--on-loss`、`--note`）。P（ほか。`--list` と `--threshold`、取り込み元の種類とそのアドレス） |
| `gui [PATH]` | web のアプリ（§7）をブラウザで。手元のサーバ（127.0.0.1、起動ごとのトークン）。PATH: 記録（`.wireskein`、`.sr`、`.vcd`）はアプリの `?file=` で開く。run のディレクトリはアプリの `?run=` で開く（サーバが照合した run）。ほかのディレクトリは、その下の記録と run の一覧のページ（2 つ選ぶと比べる、`&ref=`）。アプリはこのサーバを通して記録を元のファイルに保存する（§7） | `--port N`、`--no-browser` | P（GUI は作り直し中） |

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
| 1 | コマンドが失敗した: 誤りを標準エラーに `PROG CMD: MESSAGE` と出す（ファイルが無い、読めない、断った）。`verify` で落ちる結果がある（`ng`、または `--allow-unchecked` なしの `unchecked`）。`capture` でデータが落ちた（ファイルは残し、欠落を標準エラーに出す）。`segments` でマーカーの流れが無い |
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
| `WIRESKEIN_CAPTURE_FLOW`（古い名前 `WIRESKEIN_OEP_FLOW`） | Rust の取り込み | ストリームの流れの形。例 `budget=MIB`（[取り込み機材](devices.ja.md)） | P |
| `WIRESKEIN_FIRMWARE_<KIND>`、`WIRESKEIN_FIRMWARE_DIR` | Rust の取り込み | 機材のファームウェアのファイルを探す場所（[取り込み機材](devices.ja.md)） | P |
| `WIRESKEIN_I2CDB` | `wireskein`（Python のエンジン） | アドレスだけのデバイスの候補に使う I2CDeviceDB の `chips/` | P |
| `WIRESKEIN_WEB_DIR` | `wireskein gui` | ビューアの別のビルド | P |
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

## 6. 二つのコマンドラインの違い

`wireskein-rs` にまだ無いものと、その文言が短いところです。§3 の決まり（終了コード、標準出力と標準エラー、`-` で標準出力）は両方で同じです。

| どこ | `wireskein` | `wireskein-rs` |
| --- | --- | --- |
| `gui` | ビューア | 終了コード 2: 「gui is not in the Rust command line yet: use `wireskein gui`」 |
| 宣言したプロトコル（`protocols/*.toml`）やマーカーの方言（`markers/*.toml`）を持つ `--definitions DIR` | 読む | 終了コード 2（「read by Python's wireskein only」）。`devices/` だけ読む |
| `capture` の取り込み元 | `oep:`（できれば Rust のクライアント、ほかは oep-client-python: ブローカー、ポートなしの `tcp://HOST` など）、`sigrok:`、`demo:` | `oep:`（USB bulk、HID、CDC、TCP、DNS-SD、シリアルポート）と `demo:`。ほかは `wireskein capture` を指して断る |
| 使い方の誤りの 1 行目 | argparse の全部の使い方 | `usage: wireskein-rs CMD ... (see wireskein-rs --help)`（誤りの行は同じ形） |
| `CMD -h` | 各オプションとその意味 | 受け取るオプションと、`wireskein CMD -h` とこの文書への案内 |
| エンジン | 既定は Rust。`WIRESKEIN_ENGINE=python` や `WIRESKEIN_RUST` で Python | 常に Rust |

## 7. アプリ

| アプリ | 何か | 状態 |
| --- | --- | --- |
| `wireskein-gui [FILE \| RUN_DIR]` | デスクトップのアプリ（crates/wireskein-gui、egui）。リリースのアプリのアーカイブに `wireskein-rs` と並んで入る。記録（`.wireskein`、`.sr`、`.vcd`）か試験の run を開く。`--part K`、`--lang en\|ja`、`--light` / `--dark`、`--version`、`-h` | S（コマンド、FILE、`--part`、`--lang`、`--version`）。P（画面、ほか） |
| | 計測と開発のためのオプション: `--synth N`、`--lines L`、`--bench FILE`、`--shot FILE`、`--size WxH`、`--backend`、`--present`、`--latency`、`--layout`、`--no-config` | P（計測用。報告の行は変わりうる） |
| | 設定: OS の設定のディレクトリの `gui.json`（`$XDG_CONFIG_HOME/wireskein/` か `~/.config/wireskein/`、`%APPDATA%\wireskein\`、`~/Library/Application Support/wireskein/`）。言語、テーマ、最近のファイル、並べ方、キー、解析が読む定義のディレクトリ（その `devices/`。設定が無いときは `WIRESKEIN_DEFINITIONS`。宣言した方式とマーカーの方言は §6 のとおり Python だけが読み、設定の画面でそう示す） | P |
| web のアプリ | リリースの `wireskein-web-版.zip`（`web/`。同梱の `tools/serve.mjs` か、静的なサーバで配る）と wheel の中（`wireskein gui` が出す、§2）。ブラウザでドロップか選んだファイルを開く。`?file=URL` で URL から開き、`&ref=URL` で 2 つ目を並べて比べる。取り込みはない。静的なサーバからでは保存はダウンロードで、試験の run（フォルダを読む）はない | P（URL の引数: `?file=` は S。`&ref=`、`?run=` は P。`&bench=`、`&report=`、`&synth=`、`&gpu=` は計測用） |
| | `wireskein gui` から開いたとき（ページの応答に `X-WireSkein-Gui` が付く）: 保存は、取ってきたファイルに記録を書き戻す（マーカー、メモ、`view/layout.json`。サーバが一度に書き換える、`PUT /api/file`）。保存していない記録の問いの「保存する」もそこへ。書くのはファイルが取ってきたときのままのときだけ（サーバが ETag を付けて返し、アプリが `If-Match` で送り返す）。ほかのものがその後に変えていたら何も書かず（412）、アプリが「それでも上書きする（`If-Match: *`）/ ダウンロードで保存する / やめる」を聞く（デスクトップのアプリも、開いたときのファイルの大きさと更新時刻から同じことを聞く）。`?run=DIR` で run を開く: run.json のキャプチャ（`GET /api/run`）、サーバが `wireskein verify` のエンジンで作る照合と区間（`GET /api/run/report`）、帯・OK / NG・run のパネル。サーバの API はアプリのためのもの（`wireskein.gui`）で、ほかのプログラム向けではない | P |

どちらも 1 つのコア（crates/wireskein-view）の描く側で、見せるものと受け取るコマンドは同じです。線の並びは記録に残ります（`view/layout.json`、[ファイル形式](wireskein-format.ja.md) §5.5）。解析に与えたヒントも残ります（`view/hints.json`、§5.6。`--hint` と同じ形、[分析の形式](analysis-format.ja.md) §4.1）。どちらからも、見ている区間の解析を `wireskein analyze --mode all` と同じ文書で書き出し、注釈の行を `wireskein annotate --save` と同じにファイルに残せます。
