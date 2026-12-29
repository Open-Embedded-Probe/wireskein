# WireSkein

![WireSkein: オープンソースのロジックアナライザーライブラリ](https://raw.githubusercontent.com/Open-Embedded-Probe/wireskein/main/docs/images/wireskein-top.jpg)

[English README](https://github.com/Open-Embedded-Probe/wireskein/blob/main/README.md)

WireSkein は、ロジックアナライザーの取り込みデータを**テストと解析**に使うためのツールです（MIT ライセンス）。人が波形を眺めて終わりにするのではなく、信号線が期待どおりに動いたかをコードでチェックし、信号線上に何があったかを、スクリプトや AI が読める形で渡します。

- **記録した実機のテスト実行をチェックする。** テストは、送ったコマンド、取り込みデータ、各ステップで信号線がどうなっているべきか（1 kHz の方形波、0x42 への I2C 書き込み、F_CPU / BRR の UART、3.3 V ± 0.1 V の電源など）を記録します。`wireskein verify` はすべての取り込みデータをこれらの期待値と照合し、測定値付きの OK / NG をテキスト、JSON、JUnit XML で報告します。pytest からは [pytest-embedded-wireskein](https://github.com/Open-Embedded-Probe/pytest-embedded-wireskein) を使います。
- **中身の分からない取り込みデータをデコードする。** `wireskein analyze` は、どのピンが I2C、I3C、SPI（とシリアルフラッシュの dual・quad のコマンド）、UART（パルスで送る IrDA と KNX も）、RVSWD / SWIO、SWD、JTAG（と cJTAG）、MDIO、I2S（と TDM）、CAN（と CAN FD）、LIN、DMX512、USB（Low / Full Speed）、USB Power Delivery、PS/2、Wiegand、SWIM（STM8）、HDMI CEC、S/PDIF、DALI、DCC、SENT、SAE J1850 VPW、SD（SD モードの CMD 線）、RGB LED（WS2812）、1-Wire、DHT11 / DHT22、HX711（ロードセル）、Sensirion の SHT1x（湿度センサー）、アブソリュートエンコーダー（SSI、BiSS C）、デジタルノギス（24 ビット、Digimatic）、93C46 系の EEPROM（Microwire）、HD44780（文字液晶）、8 本のデータ線につないだカラー液晶（8080）、並列バス（8 本以上）、DShot（モータードライバー）、NINTENDO 64 とゲームキューブのコントローラー、LED マトリクスのパネル（HUB75）、433 MHz リモコンの符号（OOK）、IR（NEC、実験的）を運んでいるかを見つけ、デコードします。その上の層（NMEA、Modbus、MIDI、ラジコン受信機の SBUS・iBUS・CRSF、UART でつなぐモジュール（タグリーダー、粒子・CO2・距離のセンサー、GPS の独自フレーム、サーボ、ブートローダーなど）、CAN に載る車の診断（OBD-II）、DMX512 に載る RDM、既知の I2C / SPI デバイス、SPI モードの SD カード）も試します。
- **バスではない線も読む。** ボタンのばたつき、ロータリーエンコーダー、超音波距離センサー、サーボと PWM、ステッピングモーターの 4 相や STEP / DIR、ブラシレスモーターのホールセンサー、ハーフブリッジとデッドタイム、キーパッド、桁を順番に点灯する 7 セグメント表示、シフトレジスターのラッチ、RS-485 の送信の許可（DE）、フロー制御（RTS / CTS）、調光器、カウンターの各ビット、ブザーのメロディ、PDM マイク、電波時計などを、線の動きから見分けます（[一覧](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/analysis-format.ja.md#43-バスに入らない線other_lines)）。
- **取り込み、保存、表示。** `wireskein capture` でプローブから取り込み、`.wireskein` として保存し、`wireskein gui` でブラウザに表示します。

[![UART・I2C・SPI の波形と、その下に読み取った内容](https://raw.githubusercontent.com/Open-Embedded-Probe/wireskein/main/docs/images/reading.svg)](https://open-embedded-probe.github.io/wireskein/)

**インストールなしで、すぐに試せます。** [ブラウザ版](https://open-embedded-probe.github.io/wireskein/)を開いて「デモで試す」を押すと、この絵の記録が出ます。手元の `.wireskein`・`.sr`・`.vcd`・`.csv` をドロップしても開けます（ファイルはブラウザの外に出ません）。プロトコル・ピン・速度は指定していません。自動で見つけたものです。おかしい波形の見え方は、[解説付きサンプル波形集](https://open-embedded-probe.github.io/wireskein-samples/README.ja.html)にあります。

| はじめに読むもの | 向いている人 |
| --- | --- |
| [はじめてのロジックアナライザー](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/tutorial.ja.md) | ロジアナを使ったことがない。デモで 1 周してから、機材を選び、自分の回路を取り込む |
| [解説付きサンプル波形集](https://open-embedded-probe.github.io/wireskein-samples/README.ja.html) | センサーが答えない、文字が化けるなど、困っている症状がある |
| [アプリの使い方](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/app.ja.md) | 画面の操作を調べたい |
| [上級者向けの手引き](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/guide-advanced.ja.md) | コマンドラインと CI で、取り込みから合否まで自動で回したい |
| [AI エージェント向けのガイド](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/ai-guide.ja.md) | AI に取り込みと解析をさせたい（MCP） |

ステータス: **ベータ版**です。バージョン 1 までは互換性のない変更が入ります。[安定性](#安定性)を参照してください。

## なぜ WireSkein か

組み込み開発にロジックアナライザーは欠かせませんが、一般的なツールは人が画面を見ることを前提に作られています。そのため、次のような問題が残ります。

| 問題 | WireSkein での解決 |
| --- | --- |
| **取り込みデータがテストにならない。** 波形を見て「たぶん合っている」と判断するだけ。取り込みデータを期待値と照合して OK / NG を出し、CI で動かす手段がない | テストが期待値をコードで書き（`square`、`uart`、`i2c`、`voltage` など）、`wireskein verify` が測定値付きでチェックする。JUnit XML と pytest プラグインで、そのまま CI に組み込める |
| **ハードウェアに縛られる。** 使いやすいアプリほど自社製のロジックアナライザーが前提で、安価なロジックアナライザーや自作のプローブは使えない。ライセンスが組み込みや改変を認めないこともある | 入力元を選ばない。sigrok の `.sr` と VCD ファイルをそのまま読め、sigrok 対応デバイスや、ESP32 などのボードで作った OEP のプローブから直接取り込める。MIT ライセンス |
| **間引いたチャンネルや遅いチャンネルが偽のサンプルで埋められる。** 既存の形式は全チャンネルで 1 つのサンプリングレートなので、低いレートで取ったチャンネルが、実際には取っていないサンプルで埋められる | `.wireskein` は各チャンネルをそれぞれのレートのまま持ち、取り込んだサンプルだけを保存する。ビューアは実際のサンプルと、各エッジの不確かさを表示する |
| **ロジックとアナログが別々。** 別々の記録を別々のツールで見て、時刻を手作業で合わせる | ロジックとアナログを 1 つのファイルに持つ。`wireskein align` が両方に現れる信号のエッジから時刻のオフセットと時間の倍率を求める。アナログチャンネルにもロジックのチェック（`threshold=`）と電圧のチェックをかけられる |
| **データが多すぎる。** すべての波形とイベントを人や AI に読ませるのは負担が大きく、かといって要約すると大事なものが抜け落ちることがある（途中で速くなった通信をノイズと見なすなど） | 必要な層だけを構造化して出力する（コマンドの一覧、区間、または詳細まで）。デコードできなかった区間、候補ごとの根拠、取り込みの品質は隠さない |
| **出力を使うたびにつなぎのコードが必要。** 表示用の文字列を解析し直したり、ツールごとに変換スクリプトを書いたりする | 出力は構造が安定した JSON。時刻は tick 単位の整数で、元の取り込みデータに戻れる |

### AI フレンドリー

- **CLI と JSON が基本。** すべての機能を画面なしで使えます。AI エージェントがコマンドを実行し、結果を読んで次の手を決められます。
- **必要な分だけ。** `analyze --select`（層）、`--window`（時間範囲）、`--segment`（マーカー区間）で、問いに必要な部分だけを渡してトークンを節約できます。
- **答えごとの根拠。** デコードの候補、その適合度、合わない箇所、デコードできなかった区間を返すので、AI は読めたものと読めなかったものを区別できます。
- **チェックには測定値が付く。** NG には理由と測定値（周波数、デューティ比、ボーレートの誤差、電圧など）が付くので、原因の見当を付けやすくなります。
- **調べた結果が取り込みデータと一緒に残る。** メモ、添付ファイル、マーカー、デコードの注釈を同じファイルに入れられるので、次の人や次の AI が、どう調べたのかを知ることができます。

### テストフレンドリー

- **期待値はコード。** `wireskein.runlog` は標準ライブラリだけを使うので、どんなテストスクリプトにも組み込めます。
- **テストの構造を記録する。** 見出し（`#` がテスト、`##` がステップ）が区間の木構造を作り、各取り込みデータはどれか 1 つの区間に属するので、NG ではどのステップのどの期待値かが分かります。
- **ピンと役割を指定する。** チェックは自動検出に頼らないので、結果が安定します。取り込みの時間窓と許容幅の決め方: [docs/capture-test-guide.ja.md](docs/capture-test-guide.ja.md)。
- **そのまま CI へ。** JUnit XML を出力でき、[pytest-embedded-wireskein](https://github.com/Open-Embedded-Probe/pytest-embedded-wireskein) を使えば pytest のテストごとに記録してチェックします。NG になった取り込みデータはファイルとして残るので、後からビューアで開けます。

### 入力元: 既存の形式と OEP のプローブ

- **既存の形式をそのまま使える。** sigrok / PulseView の `.sr` と VCD（GTKWave、Saleae、DSView、シミュレータなど）を、ファイル名ではなく内容で判別して読み込み、書き出すこともできます。計測器が保存したファイル（オシロスコープの CSV、Tektronix の `.isf`、LeCroy の `.trc`、Keysight・RIGOL・Siglent の `.bin`、Logic 2 のバイナリ書き出し）も開けます。sigrok 対応デバイスからは `wireskein capture --source sigrok:<driver>` で直接取り込めます。
- **[Open Embedded Probe（OEP）](https://github.com/Open-Embedded-Probe/oep-spec)** は、開発中のチップに配線した小さなボード（プローブ）と、PC 上のソフトウェアの間のオープンなプロトコルです。1 台のプローブが、デバッガ（WCH の CH32 向けの RVSWD / SWIO、ARM 向けの SWD）、ターゲットのコンソール、テスト治具（GPIO、UART、SPI / I2C デバイス、ロジックとアナログの取り込み）を兼ねます。ファームウェアは [oep-probe-arduino](https://github.com/Open-Embedded-Probe/oep-probe-arduino)、ホスト側は [oep-client-python](https://github.com/Open-Embedded-Probe/oep-client-python) です。
  - **ESP32-P4** をプローブにすると、ロジックを **16 チャンネルで 20 Msps から、2 チャンネルで 160 Msps まで**取り込めます（8 チャンネルなら 40 Msps）。取り込むピンはテストごとに選べ、配線やファームウェアを変える必要はありません。
  - 無印の ESP32 などのボードでも、速度は落ちますが使えます。プローブが自身の能力を宣言し、WireSkein はその範囲で使います。ADC チャンネルがあれば、アナログも同時に取り込めます。

## インストール

```sh
pip install wireskein              # または uv add wireskein
```

Python 3.11 以降が必要です。依存パッケージは numpy だけです。wheel には Rust で書いた WireSkein のエンジンが組み込まれています（Linux の x86_64 と arm64、macOS の arm64、Windows の x86_64）。それ以外のプラットフォームでは pip が sdist からビルドするので、Rust が必要です。`WIRESKEIN_ENGINE=python` を指定すると、代わりに Python の実装で動きます。

Rust だけで動くコマンドラインツール `wireskein-rs`（Python 不要）とデスクトップアプリ `wireskein-gui` も、同じプラットフォーム向けに GitHub の各リリースに添付しています。インストーラー（`wireskein-版-対象.msi`、`.dmg`、`.deb`、`.AppImage`。`.wireskein` を開く。`.sr`・`.vcd` は既定のプログラムを変えず、候補に入るだけ）と、ポータブル版のアーカイブ（`wireskein-版-対象-portable`。設定は隣の `wireskein-config` フォルダ）です。docs/tutorial.ja.md §3.1。

OEP のプローブからの取り込みは、Linux、macOS、Windows で同じように動きます（`wireskein-rs capture` でも wheel でも）。使える接続は、USB のベンダー固有の bulk、unit id で探すプローブの USB シリアルポート、名前で指定するシリアルポート（`/dev/ttyACM0`、`/dev/cu.usbmodem...`、`COM3`）、TCP、DNS-SD です。取り込みデータに記録するホストの時刻は、各 OS で Python の `time.monotonic_ns()` と同じ時計を使うので、テスト実行のログと取り込みデータの時刻が揃います。HID は Linux でのみ読めます。macOS と Windows では OS の HID ドライバーがそのインターフェースを占有しているので、オープン時にその旨を示し、`usb` はシリアルポートに進みます。Windows でベンダー固有の bulk を使うには、そのインターフェースに WinUSB ドライバーが必要です。

## テスト実行のチェック

テストは `wireskein.runlog` でテスト実行を記録します。このモジュールは標準ライブラリだけを使います。

```python
from wireskein.runlog import Recorder, square, level, only_moving

rec = Recorder("out/run1", target="x035")
with rec.section(1, "test_pwm"):
    for duty in (64, 128, 0):
        want = [square("PA1", 1000, duty / 255), only_moving(["PA1"])] if duty else [level("PA1", 0)]
        with rec.section(2, f"duty={duty}", expect=want):
            rec.command(f"PWM {duty}")          # ホストが送ったもの
            rec.reply(reply_line)               # デバイスの応答
            t = rec.armed()                     # 取り込みをアームした直後の time.monotonic_ns()
            data = read_capture()               # プローブのサンプル: 1 サンプル 1 バイト、ビット k がピン k
            rec.capture(t, rate, interleaved=data, names=["PA1", "PA0"], start_ns=seg.start_ns, start_uncertainty_ns=seg.start_uncertainty_ns)
rec.close()
```

次のコマンドでチェックします。

```sh
wireskein verify out/run1 --junit out/run1/report.xml --json out/run1/report.json
```

```text
OK  test_pwm/duty=64  square  c0001.wireskein
OK  test_pwm/duty=64  only_moving  c0001.wireskein
NG  test_pwm/duty=128  square  c0002.wireskein  duty 0.6999 vs 0.5020
OK  test_pwm/duty=128  only_moving  c0002.wireskein
OK  test_pwm/duty=0  level  c0003.wireskein
4 ok, 1 ng, 0 unchecked, 0 measured (4 segments, 3 captures)
```

取り込みデータは `.wireskein` ファイル（後述）として保存されます。チェックが失敗すると終了コードは 1 になります。チェックできなかったもの（そのピンが取り込みデータにないなど）は **unchecked**（`--`）で、**既定ではテスト実行を不合格にします**。たいていはテストや配線の誤りだからです（`--allow-unchecked` で合格扱いにできます）。測定だけを求めたチェック（`uart(baud=None)` など）は **measured**（`ME`）で、不合格にはなりません。テスト実行の形式と結果の状態: [docs/run-format.ja.md](docs/run-format.ja.md)。

### 見出しと区間

見出しはテスト実行を区間の木構造に分けます。`#` がテスト、`##` がステップで、名前のない見出し（`##`）はそのレベルを閉じます。`Recorder.section()` は見出しを開き、`with` ブロックの終わりで閉じます。取り込みデータは、記録した時点で開いていた区間に属します（そのパスが一緒に保存されます）。期待値は区間のパス（例: `test_pwm/duty=64`）の下に保存されます。同じ親の下で名前が繰り返された場合、最初のものはそのままの名前で、繰り返しには番号が付き（`duty=64`、`duty=64[1]`、`duty=64[2]`）、それぞれが自身の期待値を持ちます。後から繰り返しを追加しても、それより前の名前は変わりません。レベルの飛びなど構造の崩れは、必ず NG として報告します。

### チェック

| ヘルパー | チェック内容 |
| --- | --- |
| `square(pin, freq_hz, duty, freq_rel, duty_abs, jitter_max, outliers_max)` | 安定した方形波を全周期で: 周波数（相対許容幅）、デューティ比（絶対値）、周期のばらつき |
| `becomes(pin, level=v)` / `becomes(pin, freq_hz=, duty=, ...)` | 区間の終わりにピンがあるレベルか波形になっていて、それより前の状態から 1 回の変化でそこに至ったこと（変化の箇所の不規則なパルスは `irregular_max` 個まで）。変化の時刻を測定する |
| `trim(check, head_s, tail_s, head_periods=, tail_periods=)` | 任意のチェックを、区間の両端を除いて行う |
| `level(pin, value)` | ピンが変化しない |
| `starts({pin: v})` / `ends({pin: v})` | 最初 / 最後のサンプルでのレベル |
| `only_moving([pins])` | 取り込んだほかのピンが変化しない |
| `pulses(pin, count, period_s, period_rel)` | 立ち上がりエッジの数とその周期（`period_rel` は相対値） |
| `i2c(scl, sda, transactions, freq_hz, freq_rel, released)` | トランザクション（アドレス、方向、バイト、アドレスと各バイトの後の ACK、`complete`）、SCL の周波数、終了時にバスが解放されていること |
| `spi(clk, mosi, miso, cs, mode, mosi_bytes, miso_bytes, freq_hz)` | モード、両方の信号線のバイト、SCK の周波数、終了時に CS が High であること |
| `uart(pin, baud, data, baud_rel, idle, bits, parity, stop, errors)` | エッジから測ったビットレート、データ、アイドルレベル、フレーミング / パリティエラー。`baud=None` は測定だけ |
| `voltage(pin, level_v, level_abs_v, level_min_v, level_max_v, ripple_max_v)` | アナログチャンネル: 平均が `level_v` ± `level_abs_v` 以内、すべてのサンプルが `level_min_v`..`level_max_v` 以内、ピークツーピークが `ripple_max_v` 以下。指定したものだけをチェックする |

ロジックのチェック（`square`、`level`、`starts` / `ends`、`pulses`、`i2c`、`spi`、`uart`）は、`threshold=` を指定するとアナログチャンネルにも使えます。電圧を 1 つ、またはヒステリシスとして `(low, high)` を指定します（後者なら、ノイズのある遅いエッジも 1 つのエッジになります）。エッジは、2 つのサンプルを結ぶ直線がしきい値を横切る位置に置きます。分解能は ADC の 1 サンプルで、これを許容幅に加えます。`threshold=` を指定しないと、ロジックのチェックに渡したアナログチャンネルは unchecked になり、理由にその旨が示されます。

ピンと役割を指定するので、これらのチェックは検証であり、推定ではありません。取り込みの時間窓と許容幅の決め方は、実際のテスト実行の例とともに [docs/capture-test-guide.ja.md](docs/capture-test-guide.ja.md) で説明しています（ここに挙げたものだけでなく、すべてのチェックについて）。

取り込みデータの meta に `time_base_slipped: true` がある場合（いくつかのサンプルを遅れて取ったことをプローブが把握している場合）、合否は変わりませんが、不合格の理由にその旨が示されます。

### Python API

```python
from wireskein.verify import verify, junit, dumps, lines, summary_line

report = verify("out/run1")          # dict: results（測定値付き）、summary、log
xml = junit(report)                  # JUnit XML
text = dumps(report)                 # JSON
print(*lines(report, ok=True), summary_line(report), sep="\n")   # CLI と同じ表示（ok=True なしでは OK 以外の行だけ）
```

pytest では、[pytest-embedded-wireskein](https://github.com/Open-Embedded-Probe/pytest-embedded-wireskein) が各テストに記録用の `ws_run` を渡し、テストの後に `verify` を実行します。

## 取り込み

`wireskein capture` は、デバイスからデジタルチャンネルを取り込み、`.wireskein` として保存します。

```sh
wireskein capture --source demo:buses -o demo.wireskein     # 機材なし: デモデバイス。線とレートは自動
pip install "wireskein[oep]"      # OEP のプローブ用（oep-client-python）。sigrok には PATH 上の sigrok-cli が必要
wireskein capture --source oep:oep://30eda0123456 --channels SDA=GPIO47,SCL=x035.scl --rate 20M --samples 200k -o i2c.wireskein
wireskein capture --source sigrok:fx2lafw --channels SDA=D0,SCL=D1 --rate 12M --samples 1M \
                  --trigger SCL:fall --pretrigger 1k --note "リフローの後" -o i2c.wireskein
```

| ソース | デバイス | チャンネル |
| --- | --- | --- |
| `oep:<address>` | oep-client-python（その `acquire`）経由の OEP のプローブ。`<address>` は OEP のアドレス `oep://<unit_id>` で、経路を指定することもできる（`?via=usb`、`cdc`、`net`、`tcp:HOST:PORT`、`tty:PATH`）。または短い形式: シリアルポート、`tcp://HOST:PORT` | プローブのチャンネル名（`GPIO47`）か、そのポートの信号線のラベル（`x035.scl`）。番号はその起動の間だけ有効 |
| `sigrok:<driver>[?cli=NAME]` | sigrok が対応する任意のデバイス。`sigrok-cli`（`fx2lafw`、`dreamsourcelab-dslogic`、`demo` など）か、フルパスで追加したそのフォーク（アプリの設定、`WIRESKEIN_SIGROK_CLI`: [デバイス](docs/devices.ja.md) §5）を使う | sigrok のチャンネル名（`D0` など） |

- `--channels` は各デジタルチャンネルに名前を付けます（`NAME=ID`）。
- 取り込み形式 1 を持つ OEP のプローブでは、すべてのサンプルを必要としないチャンネルを D サンプルごとに間引けます。ID の後ろに `MODE:D` と書きます（[ファイル形式](docs/wireskein-format.ja.md) §4.5）。
  - `CLK=6/sample:4`: 4 サンプルごとに 1 サンプル（ファイルでは step 4 の `bits`）。
  - `CS=5/any_low:8`: 8 サンプルの中に 0 があれば 0（`any_low`。`any_high` はその逆）。
  - `EN=7/change_latch:64`: 64 サンプルごとに、最後のレベルと変化したかどうか（`change_latch`）。
  - チェックは、間引いても確かなことだけに答えます（パルスの数は下限として扱い、間引いたレベルで読むレベルは unchecked）。
- `--glitch-filter NS` を指定すると、プローブがすべてのデジタルチャンネルで NS より短いパルスを除去し、読み取りを安定させます。使った幅は記録され（`meta.probe.glitch_filter_ns`）、それより短いスパイクは判定しません（[capture-test-guide](docs/capture-test-guide.ja.md) §4.11）。
- `capture` は、プローブが送ったバイト数と、設定から計算される値を並べて表示し（`data:`、`meta.probe.data` に記録）、ストリーミングでは 1 秒あたりのバイト数も表示します（`data rate:`、`meta.probe.data_rate`）。
- `--mode stream --duration 2s` は、プローブのメモリーより長くデジタルチャンネルをストリーミングします。
  - プローブがデータを落とした場合、`--on-loss stop`（既定）はそこで停止し、`--on-loss continue` は続行します。
  - どちらの場合も、取り込めた部分は保存されますが、取り込みは失敗になります（`INCOMPLETE`、終了コード 1。ファイルには `complete: false`）。
- `--analog` を付けると、ストリーミングでアナログチャンネルも取り込みます（両方のトラックを 1 つのグループで開始。アナログだけでも可）。各区画には、その時間のアナログのサンプルが入ります。
- `--mode repeat --segments 20` は、`--samples` の取り込みを 20 回行って 1 つのファイルに入れます（OEP の repeat）。各回は終わるたびに読み出して解放するので、プローブのメモリーに入る量より多く取り込めます。
  - `--trigger` を付けると、各回がそれぞれのトリガーで始まり（再アーム）、ファイルは `layout: segments` になります。各区画がそれぞれのトリガーと時刻を持ちます（ビューアではタブで切り替えます）。
  - トリガーを付けなければ、各回は 1 本の時間軸として続きます。
- `--analog NAME=ID[@FRONTEND],...` でアナログチャンネルを追加します（`--analog-rate`、`--analog-samples`。既定ではロジックの取り込みと同じ長さ）。
  - OEP のプローブでは、ロジックとアナログを同時に開始します（capture-group）。各アナログチャンネルは、それぞれのサンプリングレートと開始時刻（プローブによる推定値とその不確かさ）、生の値、入力範囲、基準電圧、プローブの出荷時キャリブレーションを持ちます。
  - `--trigger` を付けると、すべてのトラックを 1 つのイベントで切り出し（OEP capture §4.4 のトリガーソース）、各トラックはそれぞれのプリトリガーを持ちます。
  - アナログチャンネルもトリガーにできます。`--trigger VDD:fall:2.9`（2.9 V を下向きに横切る）、`VDD:low:2.9`（2.9 V を下回っている）。イベントの時刻と不確かさは `meta.probe` に記録されます。
  - sigrok では、アナログの ID はデバイスの単一のサンプリングレートで取り込みます。

ファイルには、デバイスが実際に使ったサンプリングレートと、ソースが知っている情報を記録します。プローブの `start_ns` と `start_uncertainty_ns`（最初のサンプルのプローブ時刻）、`time_base_slipped` の印（バッファーの上限などで、いくつかのサンプルを遅れて取ったことをプローブが把握しており、その付近の時刻が伸びている可能性がある。`wireskein info` がその旨を表示し、不合格のチェックはそれを理由に挙げる）、tick で表したトリガーの位置（`trigger_tick`）です。

- UART のプローブ（無印 ESP32 の治具など）では、取り込みデータを読み出すためにリンクを高いボーレートに上げます。通るボーレートを試して選び、ポートとプローブごとに覚えておきます（oep-client-python の機能）。`--fast 0` は起動時のボーレートのまま、`--fast 921600`（またはそのリスト）はそれらだけを試します。
- USB を持つプローブ（ESP32-P4）は、USB で開くのが最適です（`oep:oep://<unit_id>` か `?via=usb`）。ベンダー固有の bulk インターフェースなら毎秒数 MB で欠落なく読み出せます。一方、USB シリアルポート（CDC）は遅く、負荷が高いと応答を落とすことがあります。`capture` はリンクの状況（ボーレート、試行、読み出し時間）を表示し、`meta.probe.link` にも記録します。
- Python からは `wireskein.sources.capture(source, Request(...), out)` を使います。
- バスの上に乗る独自のプロトコルは表で宣言します（`wireskein --definitions DIR`、[docs/protocols.ja.md](docs/protocols.ja.md)）。どの方法が何に合うかは [docs/extending.ja.md](docs/extending.ja.md) で説明しています。

## ブラウザで取り込みデータを見る

```sh
wireskein gui capture.wireskein    # その記録をブラウザで開く（.wireskein、.sr、.vcd）
wireskein gui runs/run1/           # 記録したテスト実行: 区間、OK / NG、テスト実行パネル
wireskein gui runs/                # runs/ 以下の記録とテスト実行の一覧ページ
```

後述の [web アプリ](#web-アプリweb開発中)（wheel に同梱）をローカルサーバーで配信し、そこで記録を開きます（`?file=`）。サーバーは 127.0.0.1 だけで待ち受け、1 回限りのトークン付きの URL を表示します。トークンのない要求や、別のホスト名への要求は拒否します。ベンチのマシンで使う場合は、ポートを転送し（`ssh -L PORT:127.0.0.1:PORT bench`）、表示された URL を開いてください。配信するのは、web アプリと、指定したディレクトリ以下の記録だけです。この方法で配信すると、静的ホストから開いた場合より多くのことができます。

- **保存すると元のファイルに書き戻す。** マーカー、メモ、チャンネルのレイアウトを、開いたファイルに書き込みます（サーバーが隣に一時ファイルを書き、古いファイルを置き換える形で名前を変えます）。それ以外の方法で開いた場合、保存はダウンロードになります。
- **テスト実行。** テスト実行のディレクトリはテスト実行として開きます。その取り込みデータ、検証（サーバーが `wireskein verify` のエンジンでバックグラウンドで実行します。デスクトップアプリと同じく、テスト実行パネルに区間ごとの進捗が表示されます）、時間軸上の OK / NG 付きの区間の帯、テスト実行パネル（結果、次の NG、取り込みデータ）が使えます。
- **2 つの記録の比較。** 一覧ページで 2 つの記録にチェックを入れて *Compare* を押すと、2 つ目が比較対象として 1 つ目の横に開きます（`?file=…&ref=…`）。

取り込みは、デモデバイスと、USB につないだ OEP プローブ（Chrome か Edge で。後述）からできます。ほかの機材からはデスクトップアプリで取り込みます。

ソースからチェックアウトした場合（ビルドしたアプリは git に含まれません）は、web アプリを一度ビルドすれば、`wireskein gui` が `web/dist` を配信します。

```sh
sh web/build.sh          # wasm-bindgen CLI と Node.js が必要: 後述の「web アプリ」を参照
uv run wireskein gui capture.wireskein
```

手元でビルドする wheel に含めるには、先に `web/dist` を `src/wireskein/web/` にコピーします（Build ワークフローと同じ）。

## デスクトップアプリ（wireskein-gui、開発中）

```sh
wireskein-gui capture.wireskein        # 記録（.wireskein、.sr、.vcd）。テスト実行のフォルダか run.json ならテスト実行を開く
wireskein-gui --synth 1e8              # 10^8 個のエッジを持つ合成の記録で試す
wireskein-gui --synth 1e8 --bench out.txt   # そのベンチ: ズームと掃引を行い、数値を out.txt に出力
```

「GUI bench」ワークフローは、このベンチと、web アプリのベンチ、GUI コアのベンチを、GitHub の Linux と Windows のランナーで実行します（手動で起動します。数値は CPU 側のもので、ランナーに GPU はありません）。レポートと summary.json は artifact `gui-bench-<run id>` に入ります。展開した 2 つを `python bench/gui_compare.py OLD_DIR NEW_DIR` で比較できます。

ネイティブアプリ（egui、wgpu）は、各リリースのインストーラーとポータブル版のアーカイブに `wireskein-rs` と並べて入っています（アプリはユーザーごとに 1 つ: 開いている間に開いたファイルは、そのアプリのタブで開きます）。GUI コア `crates/wireskein-view` のフロントエンドの 1 つで、記録の読み込み完了を待たずに開き（まず要約を表示し、解析はバックグラウンドで実行）、次のものを表示・提供します。検出したバスとその確からしさ、波形とは別の結果一覧（いくつでも、それぞれ別のウィンドウにも）、エラー・データ欠落・ギャップ・区画とテスト実行の NG を示す全体表示、時間軸に沿ったテスト実行の区間、カーソルとその測定値、名前・メモ・色を持ちファイルに保存されるマーカー、チャンネルの名前・色・順序・グループ・バス、コアのプロトコル一覧から追加する手動デコード、デコードした項目の文字列検索、エクスポート（表を CSV / JSON、選択範囲を記録、表示を PNG、波形だけをカラーか印刷用のモノクロの SVG）、すべてのコマンドを呼び出せるパレット（英語名でも日本語名でも）と独自のキー割り当て、英語と日本語の表示です。テスト実行の検証はバックグラウンドで実行され、区間ごとに進捗が進み（判定済みの区間を数えます）、その間も取り込みデータを開けます。見分けられないほど狭いデコード項目をまとめた表示（と全体表示）では、その中のエラー・要確認・未解読の割合を、それぞれの色で割合に応じた高さに表示するので、多数の中のわずかなエラーは細い線のままです。

2 つ目の記録と比較できます（「比較」パネル）。そのチャンネルが、この記録のチャンネルの下に同じ時間軸で描かれます。位置合わせには、どちらかのファイルが持つ位置合わせ情報、両方にあればプローブ時刻か実時刻を使い、なければそれぞれのマーカーか手動で合わせます。カーソルは両方にまたがって測定できます（一方のエッジから他方のエッジまで）。比較対象のマーカーも描かれ（読み取り専用、専用の色）、この記録と同じように解析されます（独自のバックグラウンド処理）。注釈はそのチャンネルの下に、主張は「結果」にその記録の名前の下に表示され、すべてこの記録の時間軸で示されます。全体表示にも比較対象と 2 つの差分が表示されます。差分とは、この記録のチャンネルと対応する比較対象のチャンネル（既定は同名のチャンネル。「比較」パネルで別のチャンネルと対応付けられます）のレベルが、指定した許容幅（既定は粗いほうのサンプリングレートの 3 サンプル）より長く食い違っている箇所で、両方の記録のエッジから求め、「比較」パネルに一覧表示し、順に移動できます（`Alt+D`、`Alt+Shift+D`）。開いているファイルを別のツールが書き換えると、すぐにバーで知らせます（アプリは 1 秒ごとにファイルのサイズと時刻を確認します）。再読み込み（未保存のものは先に確認します）か、このままにするかを選べます。

波形のツール:

- 測定テーブル（「測定テーブル」パネル）: 選んだチャンネルごとに、表示範囲・選択範囲・区画全体について、デジタルチャンネルはエッジ数・周波数・周期・デューティ比・High 幅と Low 幅の最小 / 平均 / 最大 / σ を、アナログチャンネルは最小・最大・平均・RMS・ピークツーピークと、指定した 2 つのレベル（既定は範囲の 10〜90 %）間での周波数と立ち上がり / 立ち下がり時間を表示します。表示範囲を動かすと追従し、長い範囲はバックグラウンドで計算します。
- チャンネルの全周期（「全周期」パネル）: 1 周期を 1 行で表示し、クリックするとその周期を表示してカーソルをそのエッジに置きます。ジッタを σ とピークツーピークで示し、周期・High 幅・Low 幅のヒストグラムで外れ値に印を付け、順に移動できます。
- チャンネルそのものに対するパターン検索（「パターン検索」パネル）: チャンネルごとのレベル 0 / 1 / X とエッジ（立ち上がり / 立ち下がり / 両方）、チャンネルのパルスやその前の間隔の幅の条件を指定します。一致した数を数え、全体表示に印を付け、`F4` / `Shift+F4` で順に移動できます。
- 表示範囲の数値入力: バーに範囲を入力します（`1ms..2ms`、`1ms+500us`、`10us`。選んだ時刻の基準で。`Ctrl+G`）。

複数の記録をタブで開けます。開いた記録はそれぞれのタブに入り、タブごとに表示範囲、マーカー、比較対象、設定を持ち、そのバックグラウンド処理も裏で進みます。キー割り当て、テーマ、言語は共通です。未保存のものがあるタブを閉じるときは確認します（`Alt+T`、`Alt+W`、`Alt+PageDown` / `Alt+PageUp`。ダブルクリックでタブの名前を変更し、バーに沿ってドラッグすると移動します）。

測定テーブルでは、チャンネルごとに表示する量を選び、その単位で合否のリミットを入力できます（`20us`、`45 %`、`50 kHz`、`3.3 V`）。周期、パルス幅、デューティ比、アナログの立ち上がり / 立ち下がりは範囲外の 1 つずつを、それ以外は範囲全体で 1 回を不合格として数えます。各行にリミットと ✓ / ×、不合格の数を表示し、不合格は全体表示に印を付けて順に移動でき（`Alt+L` / `Alt+Shift+L`）、リミットは記録に保存されます（`view/measures.json`）。「チャンネル間の遅延」パネルは、あるチャンネルの各エッジから別のチャンネルの次のエッジまで（立ち上がり、立ち下がり、または両方）を、統計とヒストグラム付きで表にします。リミットを設定すれば、セットアップ / ホールドのチェックになります。パターン検索は複数段階にできます。あるパターンの後、指定時間以内に（または後ならいつでも）別のパターン、というように続けます。各段階にはバスの値の条件も指定できます（チャンネルを束ねたパラレルバス、または解析の層の値: `0x50`、`!=5`、`0x10..0x1f`）。バスの値を、独自のリミットを持つ測定テーブルの行にすることもできます。各ツールの表（合否付きの測定値、リミットの不合格、全周期、遅延、パターンの一致、ターミナルの行）は CSV か JSON で保存でき、リミットの不合格、パターンの一致、外れた遅延は、ルーラーの下に帯として描かれます（クリックするとその箇所を表示。種類ごとに「表示」メニューで表示を切り替えます）。タブの名前は記録と一緒に保存されます。タブは別のウィンドウに表示できます（タブのメニュー、または「タブを新しいウィンドウで開く」。ウィンドウを閉じると元に戻ります）。そのタブのバックグラウンド処理や取り込みは、そのウィンドウで続きます。web アプリでは、同じ操作で、URL から開いた記録を新しいブラウザウィンドウで開きます。

デスクトップアプリは、127.0.0.1 で自動化 API を提供できます（`wireskein-gui --listen`、または「設定」→「連携」。暫定）。ほかのプログラムや AI エージェントが状態（記録、表示範囲、カーソル、マーカー、主張、一覧の指定範囲の行、範囲の測定値）を読み、コアのコマンドを JSON で送れます。ユーザー本人だけが読めるファイルにあるトークンが必要です（[interface](docs/interface.ja.md) §7.1。Python からは `wireskein.gui_remote`）。`wireskein mcp`（Python なしなら `wireskein-rs mcp`）は stdio 上の MCP サーバーで、同じ機能を AI エージェントにツールとして提供します（表示範囲とカーソル、主張、行、リミット付きの測定値、周期、遅延、パターン、コマンド、マーカーとメモ、エクスポート）。アプリなしでファイルを解析することや、機材から取り込むこともできます（[interface](docs/interface.ja.md) §7.2。`{"command": "wireskein", "args": ["mcp"]}` として登録します）。どちらも波形の画像（PNG。アプリ自身が描画するので、ウィンドウは隠れていても最小化されていてもかまいません）を返し、変化（解析の完了、取り込みの終了、マーカー、表示範囲の移動: `GET /api/events`、`gui_wait_event`）を知らせます。

自動の読みは修正できます。主張の上で（その詳細、結果一覧の行のメニュー、波形の帯のメニュー）、「このバスではない」はその読みを除いて区画を読み直し、「設定を直す…」はその主張を手動デコードのフォームに入れて、プロトコル・チャンネル・ボーレートをヒントとして指定できるようにし、「1 つのバス」はそのチャンネルの組の内と外にまたがる読みをさせません（「チャンネル」パネルで印を付けたチャンネルも同様）。ヒントはチップとして表示され（× で外せます）、記録に保存されます（`view/hints.json`、`--hint` と同じ形式）。「ターミナル」パネルは、バス上で読み取ったテキストを時刻付きの行で表示します（UART、または SCPI のペアのコマンドと応答を時刻順に。テキストでないバイトは 16 進で、無通信の区切りで改行）。行をクリックすると波形上に表示します。表示範囲に追従するかどうかを選べ、絞り込みやコピーもできます。表示中の区画の解析結果は `wireskein analyze --mode all` と同じ形式でエクスポートでき、その注釈の行は `annotate --save` と同じ形でファイルに保存できます（「道具」→「解析する範囲」、または「ファイル」→「書き出す」）。定義ディレクトリは設定の「解析」で指定します。そのデバイス定義（`devices/`）は解析が読み込みます。プロトコルの表とマーカー書式は、Python の `wireskein` と同じく、どちらのアプリでも Rust のコアが実行します（docs/extending.ja.md、markers.ja.md §5）。

ファイルはウィンドウにドロップしても開けます。チャンネルのレイアウトは、マーカーを保存するときに記録そのものにも保存されます（`view/layout.json`。ファイルを開いた人には誰でも同じように見えます）。ユーザーごとに保存するもの（言語、テーマ、最近使ったファイル、パネルの配置、キー割り当て、独自のレイアウトを持たない記録ごとのチャンネルのレイアウト）は、OS の設定ディレクトリにある小さなファイル（`wireskein/gui.json`）です。ビルドには Rust 1.95 が必要です（eframe 0.38）。

画面は、同じ役のものがいつも同じ場所にあります。左の帯（取り込み、結果、チャンネル、探す、測る。一番下に設定）で選んだものが隣に 1 枚出て、中央に波形、その下に結果一覧・文字・開いた道具、それに選んだものの詳細が並びます。よく変える取り込みの設定（デバイス、チャンネル、レート、長さ、トリガー）と「取り込む」は上の帯にあります。パネルは動かないように固定してあり、「表示」→「画面の配置」→「配置を固定」を外すと、自由にドラッグして並べたり別ウィンドウに出したりでき、名前を付けて残せます。

「結果」は、分かったことを上から順にまとめます。記録を開いたとき・取り込んだときに前に出て、解析が終わると中身が埋まります。まず見るべきことを一言で示し、続いて: 記録（長さ、サンプリングレート、チャンネル数、データ欠落があればその場所と量）、検出したバス（プロトコル、チャンネル、確定 / 有力 / あいまい、件数、エラー、未解読）、読みの質（サンプリングレートが足りないバスと必要なレート、ノイズの多いチャンネル、止まった・発振しているチャンネル）、合否（テスト実行の結果、測定のリミット、プロトコル表のチェック）。行をクリックするとその場所を表示します（バスなら波形と結果一覧をその最初の項目へ）。レートが足りない行の「このレートで取り直す」は、そのレートを取り込みの設定に入れます。同じ要約は `GET /api/summary` で取れます（`wireskein-summary/1`、[ai-guide](docs/ai-guide.ja.md) §2.1）。「保存」（`Ctrl+S`、「ファイル」→「保存」）は、マーカー、メモ、ヒント、チャンネルの並びを記録のファイルに書き込みます。メモリーにある取り込みデータは、はじめての保存で保存先を聞きます。

取り込み（左の「取り込み」、または上の帯。チャンネルを選んで取り込むだけで、バスや名前の指定は要りません。チャンネルはデバイスの名前のまま記録し、バスは解析が見つけます。`F5` で開始、`Shift+F5` で停止、`Ctrl+F5` で同じ取り込みをもう一度）: ドライバーが認識しているデバイス（デモデバイスと OEP のプローブ。探索できなかった種類はその理由を表示）、開いたデバイスの情報と能力、そこから作るフォーム（デバイスごとの画面は作りません）を表示します。フォームの項目は、チャンネル（ID と記録する名前）、選んだチャンネルでデバイスが対応するサンプリングレート、サンプル数または秒数、ワンショット・繰り返し（セグメント）・ストリーミング、デバイスにあればトリガーとプリトリガーのサンプル数、デバイスが設定できればしきい値、間引くチャンネル、データ欠落時に停止するか続けるか、書き出し先です。さらに、デバイスにあればアナログチャンネルとその電圧によるトリガー、そしてデバイスがそれ以外に宣言する設定（アーム、トリガーのタイムアウト、グリッチフィルター、ヒステリシス、UART リンクの速度、アナログのサンプリングレート。いずれも型・範囲・既定値・説明から作ります。`Caps::options`）も並びます。デバイスが受け付けない設定は、何かを送る前に、該当する項目の所に表示します。実行中は、受信したバイト数、書き出し待ちの未処理の量（上限に対する割合）、データ欠落を、数値とバーで表示します。結果は記録として開き（データ欠落があれば失敗として示し、届いた分は残します）、`.wireskein` として保存するまでメモリー上に置くか、終了時に書き出します。フォームは名前を付けてプリセットとして保存できます。デバイスを占有するのは取り込み中だけです（OEP のプローブのリースも含みます）。取り込み中も波形を表示します。ハードウェアなしで試すには `demo:counter`、読めるバス（UART・I2C・SPI）なら `demo:buses`、データ欠落を試すには `demo:counter?drop=3` を使います。

## web アプリ（web/、開発中）

最新のリリースのものは GitHub Pages にあり、インストールなしで使えます: <https://open-embedded-probe.github.io/wireskein/>（記録はページの中で開き、ブラウザの外には送りません）。試すための記録が 2 つあります: [I2C と SPI](https://open-embedded-probe.github.io/wireskein/?file=examples/mixed-1.wireskein)、[別の組み合わせ](https://open-embedded-probe.github.io/wireskein/?file=examples/mixed-0.wireskein)（生成したもの。`tests/data/examples`）。正常なバスと、よくある不具合の波形を解説付きで集めたものもあります: [解説付きサンプル波形集](https://open-embedded-probe.github.io/wireskein-samples/README.ja.html)。サイトはリリースのとき（ベータを除く）と、「Build」ワークフローを `pages` にチェックを入れて手動で起動したとき（ビルドをブラウザで確かめる用。サイトがそのビルドに置き換わります）に配信されます。

各リリースには、ビルド済みのものが `wireskein-web-VERSION.zip`（と `.sha256`）としてアプリのアーカイブと並べて置かれています。展開して配信してください（展開したフォルダで `node tools/serve.mjs` を実行し（Node.js 22.12 以降）、http://127.0.0.1:8080/ を開きます。または `dist/` を任意の静的 web サーバーに置きます。ページは http(s) で開く必要があり、ディスク上のファイルとしては開けません）。ソースからビルドするには次のようにします。

```sh
cargo install --locked wasm-bindgen-cli --version 0.2.130   # 最初に一度。rustup target add wasm32-unknown-unknown も
web/build.sh                                  # コアを wasm32 向けに、JS のグルーコード、npm ci、vite -> web/dist
cd web && node tools/serve.mjs --files ../tests/data          # http://127.0.0.1:8080/
# http://127.0.0.1:8080/?file=files/examples/mixed-1.wireskein  または  ?synth=1e8（&bench=1&report=1 でベンチ）
```

デスクトップアプリと同じ GUI コアをブラウザで動かします。`crates/wireskein-view-wasm` がコアを wasm-bindgen で包み、そのセッションは Web Worker で動きます（バックグラウンド処理はフレームの合間に少しずつ進め、フレームを優先します。合成チャンネルの要約は専用の worker で、analyze と decode は別の worker で実行します）。ページ（Solid、dockview、WebGPU または WebGL2）は、コアが作るフレームを描画し、コアにコマンドを送るだけです。画面の構成はデスクトップアプリと同じです（リボン、結果の 1 行、波形の下の一覧、最上段、メニュー、設定。スマートフォンの幅では、リボンの組がボタンになり、押すと下からシートが開きます）。ブラウザで可能な範囲で、同じ要素を備えています。チャンネルのレイアウト、マーカー、時刻の基準、カーソルと測定値、手動デコード、結果一覧、検出したバスとその確からしさ、この記録の下に並べる比較対象、測定テーブル、ヒストグラム付きの全周期、パターン検索、表示範囲のバーへの数値入力、タブでの複数の記録（タブごとにコアの worker）、主張の修正とヒントによる再解析、バス上で読み取ったテキストのターミナル、解析結果のエクスポート（JSON）と注釈のファイルへの保存、コマンドパレットとキー割り当て、英語と日本語です。エクスポートはダウンロードになります（一覧を CSV / JSON、選択範囲をマーカー付きの .wireskein、表示を PNG）。記録はファイル選択、ウィンドウへのドロップ、URL から開き、パスを直接読むことはありません。`wireskein gui` から配信すると、記録を元のファイルに保存でき、テスト実行も開けます（前述）。静的ホストからでは、保存はダウンロードになり、テスト実行はデスクトップアプリで扱います。USB につないだ OEP プローブからは、WebUSB を使えるブラウザ（パソコンの Chrome か Edge）で取り込めます。「USB のプローブを追加…」で 1 回選ぶと、次からはデバイスの一覧に出ます。ページは HTTPS か、そのパソコン自身（localhost）から配信されている必要があります。プローブの USB シリアルポート、TCP、sigrok の機材からの取り込みはデスクトップアプリで行います。ページの中で作るデモデバイスは、どのブラウザでも使えます。`node tools/webusb.mjs` は、この経路を実機なしにヘッドレスの Chrome で確認します（ブラウザの USB の代わりに、oep-client-python の仮想ベンチをつなぎます）。`node tools/smoke.mjs` で、ビルドしたアプリをヘッドレスの Chrome で確認します。`node tools/shake.mjs` は、画面にあるものを順不同に押し、ドラッグし、文字を入れて、失敗したときはそれに必要な操作だけに絞って表示します。`node tools/shots.mjs OUT` は、画面の各状態を 3 つの幅で画面写真に撮り（`--stretch 50` ですべての文言を 5 割長くする）、枠からはみ出したものを一覧します。GitHub では「Web smoke」ワークフロー（`.github/workflows/web-smoke.yml`）がアプリをビルドし、ランナーの Chrome でこれらを実行して、画面写真をアーティファクトに残します（web アプリかそのコアに触れる main への push、または手動で起動）。ビルドしたファイルは git に含めません。

## WireSkein ファイル（.wireskein）と変換

WireSkein ファイル（`.wireskein`、中身は zip）は、取り込みデータと、それに付随するもの（添付ファイル、メモ、マーカー、デコードの注釈）を持ちます。ツールはファイル名ではなく内容で判別します。取り込みデータは各チャンネルをそれぞれのサンプリングレートのまま持ちます。リンクの帯域に収めるために一部のチャンネルを間引くプローブ（たとえば 32 サンプルに 1 つ）は、取り込んだサンプルだけを `step=32` として保存します。ギャップを埋めるための繰り返しはしないので、ビューアは実在するサンプルだけを正確に表示できます。`wireskein.capture` モジュールは標準ライブラリだけで読み書きします（numpy はチャンネルをエッジに変換するときだけ使います）。

```python
from fractions import Fraction
from wireskein import capture as wc

part = wc.Part(n, [
    wc.Channel("PA5", wc.pack(pa5_samples), n),                 # samples: 1 サンプル 1 バイト、0 か 1
    wc.Channel("PB0", wc.pack(pb0_samples), n // 32, step=32),  # 1/32 のレートで保持するチャンネル
], {"start_ns": seg.start_ns, "start_uncertainty_ns": seg.start_uncertainty_ns})
wc.write("c.wireskein", wc.Capture(100_000_000, [part]))
channels = wc.from_interleaved(data, ["PA5", "PA7"], width=8)    # プローブのストリーム: 1 サンプル width ビット、ビット k がチャンネル k

cap = wc.read("c.wireskein")                                     # すべての区画と、欠落したもの（cap.lost）
initial, edges = cap.parts[0].channel("PA5").changes()           # 区画の tick 0 からの tick
```

アナログチャンネルも同じファイルに入れられます。各チャンネルはそれぞれのサンプリングレートと開始時刻（`t0_ticks`）を持つので、実際のレートがロジックの tick の整数倍にならない ADC でも、正しいタイミングを保てます。ADC の値は線形変換の係数（`zero`、`scale_nv`）と一緒に生のまま保存し、取り込み方（ピン、減衰量、基準電圧、プローブの出荷時キャリブレーション値）も、解析で使うかどうかにかかわらず保存します。

```python
wc.write("m.wireskein", wc.Capture(20_000_000, [wc.Part(n, [
    wc.Channel("CLK", wc.pack(clk_samples), n),
    wc.analog_raw("VBUS", raw_values, Fraction(80_000_000, 1667), width=16, value_bits=12, zero=0, scale_nv=805_860,
                   pin=22, attenuation_db=12, reference={"source": "vdd", "mv": 3300}),
    wc.analog_volts("SINE", volts, 1_000_000),                     # 電圧値（sigrok や Saleae からなど）
])], meta={"probe": {"chip": "ESP32-P4", "calibration": {"scheme": "curve-fitting-v1", "raw": "..."}}}))
```

テスト実行の記録では、同じチャンネルを `rec.capture(t, tick_hz, channels=[...])` に渡します。

`wireskein capture --source sigrok:<driver>` はアナログチャンネルも取り込めます（`--channels CLK=D0,VBUS=A0`）。解析はデジタルチャンネルと、アナログチャンネルのうちデジタルの信号であるもの（サンプルから見つけたしきい値で。`--threshold` で変えられます）を読み、チェックはアナログチャンネルも読みます（`voltage()` と、ロジックのチェックの `threshold=`）。形式の仕様は `docs/wireskein-format.ja.md` にあります。

プローブが返すアナログの開始時刻は推定値です（ADC は数百 µs ずれて始まったり、わずかに速く・遅く動いたりします）。同じ信号をデジタルチャンネルとアナログチャンネルの両方で取り込んでいれば（同じネットを両方に配線する、または目印のパルス）、`wireskein align` がそのエッジから時刻のオフセットと時間の倍率を求め、`attach/alignment.json` に保存します。サンプルと保存済みの時刻は変更しません。

```sh
wireskein align m.wireskein --reference SYNC --via SYNC_A --threshold 1.0,2.3 --save
# SYNC_A against SYNC: start +197.890 us, scale +1490.7 ppm, 166/166 edges matched, residual 5.665 us
```

ほかのツールは、結果を `attach/alignment.json`（wireskein-format §5.1）から読みます。開始時刻のずれが周期より大きくなりうる場合、周期的な信号では位置合わせが一意に決まりません。`--max-offset` を指定するか、不規則な目印のパルスで位置合わせしてください。

2 台のプローブで同時に取り込んだデータも、両方が観測した信号（それぞれのピンに配線したもの）から同じ方法で位置合わせできます。

```sh
wireskein align B.wireskein --to A.wireskein --reference SYNC --via SYNC --save
# B.wireskein onto A.wireskein: tick 0 at +3699.999 us, clock -79.98 +- 0.02 ppm, 264/264 edges matched, residual 0.031 us
```

結果は B の `alignment.json` に（A の識別情報とともに）入り、どちらのファイルのサンプルも変わりません。ビューアの比較対象（「比較対象:」の「開く…」）で開くと、ファイルの位置合わせ情報で揃えて、B のチャンネルを A のチャンネルの下に A の時間軸で描画します（Python では `align.between()`）。

WireSkein ファイルには、取り込みデータに関するそれ以外の情報も入れられます。取り込みの設定、配線のメモ、解析結果などです。添付ファイルは名前付きのファイル（テキスト、JSON、バイト列）で、置き換えられます。メモは追記専用のログで、呼び出し 1 回につき 1 件が時刻付きで追加されます。どちらも、チャンネルを書き直さずに既存のファイルに追加できます。

```python
wc.attach("c.wireskein", "probe.json", {"fw": "1.2", "plan": plan})   # dict / list -> JSON、str -> テキスト、bytes はそのまま
wc.note("c.wireskein", "PA5 がうるさい。次は線を短く")
wc.note("c.wireskein", {"i2c": transactions}, kind="analysis")
wc.attachments("c.wireskein"), wc.notes("c.wireskein")
```

```sh
wireskein info c.wireskein                                  # チャンネルとレート、メタデータ、添付ファイル、メモ
wireskein states c.wireskein --pin PB6                      # 各チャンネルをレベル、波形、その間の不規則なパルスとして表示
wireskein note c.wireskein "リフローの後に取り直し"
wireskein attach c.wireskein setup.txt --text "SDA/SCL に 10k のプルアップ"
wireskein attach c.wireskein scope.png scope.png            # 任意のファイル
```

`rec.capture(..., attachments={...})` は、記録したテスト実行の取り込みデータと一緒に添付ファイルを保存します。添付ファイルとメモは、取り込みデータを `.sr` に変換して戻しても引き継がれます。

形式の変換はコマンドラインで行います（形式は拡張子で決まります）。

```sh
wireskein convert c0001.wireskein c0001.sr     # PulseView 用: 1 つのレート、遅いチャンネルは繰り返しで埋める
wireskein convert c0001.sr c0001.wireskein     # 元に戻す: 各チャンネルが本来のレートに戻る
wireskein convert c0001.wireskein c0001.vcd    # GTKWave など: エッジだけ、各チャンネルはそれぞれのレートのまま
wireskein convert saleae.vcd s.wireskein       # 他所の VCD: tick はその時刻の公約数
wireskein convert long.sr part.wireskein --from 0.1 --to 0.5   # 抜粋。先頭からの秒数（meta.excerpt）
```

`.sr` は全チャンネルで 1 つのサンプリングレートなので、遅いチャンネルは最も速いレートに合わせて繰り返しで埋めます。各チャンネルの本来のレートは、`.sr` の中の `wireskein.json` に保存します。sigrok はこのファイルを無視し、WireSkein はそれを読み戻します。PulseView では、繰り返したサンプルも実際のサンプルと同じに見えます。

ロジックの `.sr` は、サンプルのブロック単位で直接 WireSkein ファイルに変換します。どんな長さの取り込みデータ（高いレートでの長時間のストリーミング、数 GB）でも、ブロック 1 つ分のメモリーで済みます。`--from` / `--to` を指定すると、その一部だけを書き出します。

## 取り込みデータのデコード

```sh
wireskein analyze capture.wireskein          # WireSkein ファイル、sigrok の .sr、VCD、CSV（オシロスコープのものも）
wireskein analyze capture.sr --hint '{"protocols": ["i2c"]}'
wireskein analyze m.wireskein --threshold TX=1.0,2.3        # アナログチャンネルをこの電圧でロジックとして読む（指定しなければ、サンプルからしきい値を見つける）
wireskein analyze capture.sr --mode all --out result.json
wireskein segments capture.sr --results                   # UART にマーカー行がある取り込みデータ
```

`--hint` は試す範囲を絞ります。プロトコルを指定したり、ピンとその役割、ボーレートを指定したりできます。その場合でも、結果はデコーダー自身のチェックで採点されます。

配線が分かっている場合（バス経由で部品を動かしたテスト実行など）は、`wireskein decode` が spec で指定したバスを、短いケースで見えるものがどれだけ少なくても、指定どおりの役割でデコードします。取り込みデータの区画ごとに、解読できなかった部分と欠落した部分も併せて出力します（[docs/analysis-format.ja.md](docs/analysis-format.ja.md)）。

```sh
wireskein decode c0001.wireskein --spec '{"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}}]}' --out analysis.json
```

```python
from wireskein import capture
from wireskein.decode import analyze, export

cap = capture.read("capture.wireskein")                             # または .sr / .vcd / 追加した形式
res = analyze(cap, {"protocols": ["spi"]})                          # 区画が複数ある取り込みデータ: cap.parts[k]
doc = export(res, cap)
capture.write("capture.vcd", cap)                                   # 拡張子で決まる: .sr、.vcd、それ以外は WireSkein
```

`decode` と `analyze` は、バスごとに解読の状況を stderr に表示します。読めたフレームと正常なフレームの数、解読できなかった範囲、クロックの速度、そしてうまく読めなかった場合は、クロックに対してサンプリングレートが低すぎるのか（取り込むべきレートを、最低限と最適の 2 つで示します）、信号線にノイズが乗っているのか（グリッチ、リンギング）です。解読できるように取り込む方法と、それぞれの対策: [docs/capturing.ja.md](docs/capturing.ja.md)。

長い取り込みデータ（数 GB）はブロック単位で読み、チャンクに分けて解析するので、長さにかかわらずメモリー使用量は一定の範囲に収まります（[docs/long-captures.ja.md](docs/long-captures.ja.md)）。

```sh
wireskein survey long.sr                                   # 各チャンネルが全体を通してどう変化するか。1 回だけ読む
wireskein decode long.sr --spec spec.json --split workers=4 --items items.ndjson --out analysis.json
wireskein analyze long.sr --pins SWCLK,SWDIO --split max_edges=500000
```

## 安定性

バージョン 1 までは互換性のない変更を認め、後方互換性は保ちません。

- どの形式も、バージョン 1 までは番号 1 のままです（`wireskein/1`、`wireskein-run/1`、`wireskein-analysis/1`、ファイル内の各部分）。互換性のない変更でも上げません。バージョン 1 以降は、互換性のない変更で番号を上げ、追加では上げません。読む側は、知らない番号を分かりやすいエラーで拒否し、知らないキーは無視します。古い番号は読みません。
- 追加（新しいキー、新しい引数）は、既定で現在の意味を保ちます。
- `wireskein._engine` は内部用です。

## リポジトリの構成

```text
src/wireskein/          パッケージ（capture、runlog、verify、decode、sources、cli、_engine、decl/ のデータ）
tests/                  pytest（tests/data: 実機の取り込みデータと例）
eval/                   analyze の推定の測定: 正解付きのコーパスとスクリプト（パッケージには含めない）
docs/                   仕様と設計上の決定（英語と日本語）
tools/                  ビューアの取得、リリース用スクリプト
packaging/              デスクトップアプリのインストーラーとポータブル版（package.py、cargo-packager）、アイコン、ファイルの種類
```

推定を測定するには、`uv sync` の後に `cd eval && uv run python evaluate.py --set heldout` を実行します。[eval/README.ja.md](eval/README.ja.md) を参照してください。

## 開発

uv に加えて Rust（stable。`rust-version` は Cargo.toml を参照）が必要です。`uv sync` は Rust のコアを `src/wireskein/` にビルドし（git では無視されます）、Rust のコードが変わると再ビルドします。

```sh
uv sync                          # Rust のコア（wireskein._core）をビルド
uv run pytest                    # 既定: すべての部分で Rust のコアを使う
WIRESKEIN_RUST=none uv run pytest   # Python の実装の部分
cargo test --workspace --exclude wireskein-py
uv build                         # sdist と、このマシン向けの wheel
```

## リリース

リリースには、pytest-embedded-arduino-cli と同じく GitHub Actions を使います。

1. `CHANGELOG.md` の `## Unreleased` の節を更新します。
2. `Release` ワークフローを手動で実行し、バージョン（`X.Y.Z`）を入力します。
3. 残りはワークフローが行います。
   - `pyproject.toml`、`src/wireskein/__init__.py`、Rust のクレートのバージョンを更新する
   - 変更履歴の項目を新しいバージョンの下に移す
   - テストを実行し、コミットして `v<version>` のタグを付ける
   - タグからビルドする（`build.yml`: 5 つのプラットフォーム向けの wheel と sdist、アプリのインストーラーとポータブル版のアーカイブ。packaging/package.py が cargo-packager で作り、中身を確かめる）
   - それらを添付した GitHub Release を作成し、wheel と sdist を PyPI に公開する
   - ビルドしたものは git に含めない

PyPI への公開には Trusted Publishing を使います。

## ライセンス

MIT
