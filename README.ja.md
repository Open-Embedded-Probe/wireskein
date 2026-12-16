# WireSkein

![WireSkein: オープンソースのロジックアナライザのライブラリ](https://raw.githubusercontent.com/Open-Embedded-Probe/wireskein/main/docs/images/wireskein-top.jpg)

[English README](https://github.com/Open-Embedded-Probe/wireskein/blob/main/README.md)

WireSkein は、ロジックアナライザのキャプチャを**テストと分析に使うため**のツールです（MIT ライセンス）。波形を人が眺めて終わりにせず、「期待どおりか」をコードで照合し、「何が流れたか」を後工程のスクリプトや AI が読める形で取り出します。

- **実機のテストの記録を照合する。** テストは、送ったコマンド、キャプチャ、各ステップの線の上であるべき姿（1 kHz の方形波、0x42 への I2C の書き込み、F_CPU / BRR の UART、3.3 V ± 0.1 V の電源など）を記録します。`wireskein verify` は、その期待とキャプチャを照らし合わせます。結果は、測定値付きの OK / NG として、テキスト、JSON、JUnit XML で出します。pytest からは [pytest-embedded-wireskein](https://github.com/Open-Embedded-Probe/pytest-embedded-wireskein) で使えます。
- **中身の分からないキャプチャを復号する。** `wireskein analyze` は、どのピンが I2C、SPI、UART、RVSWD / SWIO、SWD、JTAG（と cJTAG）、MDIO、I2S（と TDM）、CAN（CAN FD も）、LIN、DMX512、USB（Low / Full Speed）、USB Power Delivery、PS/2、Wiegand、SWIM（STM8）、HDMI CEC、S/PDIF、DALI、DCC、SENT、SAE J1850 VPW、SD（SD モードの CMD 線）、RGB LED（WS2812）、1-Wire、DHT11 / DHT22、IR（NEC、実験的）かを見つけて復号します。その上の層（NMEA、Modbus、既知の I2C / SPI デバイス、SPI のモードの SD カード）も試します。
- **取って、保存して、見る。** `wireskein capture` でプローブから取り、`.wireskein` に保存し、`wireskein gui` でブラウザに表示します。

状態: **β 版**です。版 1 までは、互換のない変更が入ります（[安定性](#安定性)を参照）。

## なぜ WireSkein か

組み込みの開発で、ロジックアナライザは欠かせません。けれども、今までの道具は「人が画面で波形を見る」ことが中心で、次のことが難しくなります。

| 困ること | WireSkein での解決 |
| --- | --- |
| **テストにならない。** 波形を見て「たぶん合っている」で終わる。キャプチャを期待と照らし合わせて OK / NG を出し、CI に載せる口がない | テストの中で期待をコードとして書き（`square`、`uart`、`i2c`、`voltage` など）、`wireskein verify` が測定値付きで照合する。JUnit XML と pytest のプラグインで、そのまま CI に載る |
| **機材に縛られる。** 使いやすいアプリほど専用の機材が前提で、手元の安いロジアナや自作のプローブと組み合わせにくい。ライセンスが組み込みや改変に合わないこともある | 取得元を選ばない。sigrok の `.sr` や VCD をそのまま読み、sigrok 対応の機器や、ESP32 などで作る OEP のプローブから直接取れる。MIT ライセンス |
| **間引いた・遅いチャンネルが偽のサンプルで埋まる。** 既存の形式は全チャンネルが 1 つのレートなので、帯域のために一部を間引くと、取っていないサンプルが水増しされる | `.wireskein` は各チャンネルを自分のレートのまま持ち、取ったサンプルだけを保存する。ビューアも、実際のサンプルとエッジの不確かさの幅を示す |
| **ロジックとアナログが別々。** 別の記録を別の道具で見て、時刻を手で合わせる | ロジックとアナログを 1 つのファイルに持ち、`wireskein align` が同じ信号のエッジから時刻のずれと倍率を求める。アナログにもロジックの検査（`threshold=`）と電圧の検査をかけられる |
| **情報が多すぎる。** 全波形や全イベントを人や AI が毎回読むのは重い。一方で、要約の途中で大事な信号を落とすこともある（途中で速くなった通信を、ノイズと見なしてしまうなど） | 必要な層だけを構造化して出す（コマンド列だけ、区間だけ、詳細まで）。未解釈の区間、候補ごとの根拠、取得の品質は隠さずに残す |
| **出力を使うたびに加工が要る。** 表示用の文字列を読み直したり、ツールごとに変換スクリプトを書いたりする | 出力は安定した構造の JSON。時刻は刻みの整数で、元のキャプチャへ戻れる |

### AI フレンドリー

- **CLI と JSON が基本です。** 画面がなくても、すべての機能を使えます。AI のエージェントがコマンドを実行し、結果を読んで次の手を決められます。
- **必要な分だけ出せます。** `analyze --select`（層の選択）、`--window`（時間の範囲）、`--segment`（マーカーの区間）で、問いに要る部分だけを渡し、トークンを節約できます。
- **判断の材料を返します。** 復号の候補、一致の度合い、合わない位置、未解釈の区間を返すので、AI は「読めたこと」と「読めていないこと」を区別できます。
- **検査は測定値付きです。** NG の理由と実際の値（周波数、デューティ、ボーレートのずれ、電圧など）が出るので、原因の見当を付けやすくなります。
- **ファイルに所見を残せます。** メモ、添付、マーカー、復号の注釈を、キャプチャと同じファイルに入れられます。調べた経緯を、次の人や次の AI に渡せます。

### テストフレンドリー

- **期待はコードです。** `wireskein.runlog` は標準ライブラリだけで動くので、試験のスクリプトにそのまま入れられます。
- **試験の構造をそのまま記録します。** 見出し（`#` がテスト、`##` がステップ）で区間の木を作り、キャプチャを区間に割り当てます。どのステップのどの期待が NG かが分かります。
- **ピンと役割を渡して照合します。** 自動判定に頼らないので、結果が安定します。窓の取り方や許容誤差の決め方は、[docs/capture-test-guide.ja.md](docs/capture-test-guide.ja.md) にあります。
- **CI にそのまま載ります。** JUnit XML で出し、pytest からは [pytest-embedded-wireskein](https://github.com/Open-Embedded-Probe/pytest-embedded-wireskein) で、試験ごとに記録して照合します。NG のキャプチャはファイルとして残るので、あとからビューアで調べられます。

### 取得元: 既存の形式も、OEP のプローブも

- **既存の形式をそのまま使えます。** sigrok / PulseView の `.sr`、VCD（GTKWave、Saleae、DSView、シミュレーターなど）を、名前ではなく中身で見分けて読みます。書き出しもできます。sigrok 対応の機器からは、`wireskein capture --source sigrok:<ドライバ>` で直接取れます。
- **[Open Embedded Probe（OEP）](https://github.com/Open-Embedded-Probe/oep-spec)** は、開発中のチップにつなぐ小さなボード（プローブ）と、PC のソフトの間のオープンなプロトコルです。1 つのプローブが、デバッガ（WCH の CH32 の RVSWD / SWIO、ARM の SWD）、ターゲットのコンソール、試験の治具（GPIO、UART、SPI / I2C のデバイス、ロジックとアナログの取得）を兼ねます。ファームウェアは [oep-probe-arduino](https://github.com/Open-Embedded-Probe/oep-probe-arduino)、PC 側は [oep-client-python](https://github.com/Open-Embedded-Probe/oep-client-python) です。
  - **ESP32-P4** をプローブにすると、ロジックを **16 ch で 20 Msps から、2 ch で 160 Msps まで**取れます（8 ch なら 40 Msps）。どのピンを取るかは試験ごとに選べ、配線もファームウェアも変えずに済みます。
  - classic ESP32 などでも、速さは落ちますが取れます。プローブが自分の能力を宣言するので、WireSkein はその範囲で使います。ADC のチャンネルがあれば、アナログも一緒に取れます。

## 入れ方

```sh
pip install wireskein              # または uv add wireskein
```

Python 3.11 以上が要ります。依存は numpy だけです。wheel には Rust で書いた WireSkein のエンジンが入っています（Linux の x86_64・arm64、macOS の arm64・x86_64、Windows の x86_64）。ほかの環境では、pip が sdist からビルドするので Rust が要ります。`WIRESKEIN_ENGINE=python` で Python の実装で動きます。

Rust だけで動くコマンド `wireskein-rs`（Python 不要）を、同じ環境ぶん GitHub のリリースに付けています。

OEP のプローブからの取り込みは、Linux・macOS・Windows で同じに動きます（`wireskein-rs capture` でも wheel でも）。USB の vendor bulk、unit id で見つけるプローブの USB シリアルの口、名前で指すシリアルポート（`/dev/ttyACM0`、`/dev/cu.usbmodem...`、`COM3`）、TCP、DNS-SD が使えます。取り込みに残す host の時刻は、どの OS でも Python の `time.monotonic_ns()` と同じ時計なので、テストの記録と取り込みの時刻が揃います。HID を読むのは Linux だけです。macOS と Windows では OS の HID ドライバがそのインターフェースを持っているので、開くときにそう言い、`usb` はシリアルの口に進みます。Windows の vendor bulk には、そのインターフェースに WinUSB ドライバが要ります。

## テストの記録を照合する

テストは、`wireskein.runlog` で記録します。このモジュールは、標準ライブラリだけで動きます。

```python
from wireskein.runlog import Recorder, square, level, only_moving

rec = Recorder("out/run1", target="x035")
with rec.section(1, "test_pwm"):
    for duty in (64, 128, 0):
        want = [square("PA1", 1000, duty / 255), only_moving(["PA1"])] if duty else [level("PA1", 0)]
        with rec.section(2, f"duty={duty}", expect=want):
            rec.command(f"PWM {duty}")          # PC が送ったもの
            rec.reply(reply_line)               # デバイスの応答
            t = rec.armed()                     # キャプチャを開始した直後の time.monotonic_ns()
            data = read_capture()               # プローブのサンプル。1 サンプル 1 バイト、ビット k がピン k
            rec.capture(t, rate, interleaved=data, names=["PA1", "PA0"], start_ns=seg.start_ns, start_uncertainty_ns=seg.start_uncertainty_ns)
rec.close()
```

照合は次のコマンドで行います。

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

キャプチャは `.wireskein`（後述）で保存されます。NG があれば、終了コードは 1 です。検査に使うピンがキャプチャにないなど、検査できなかったものは未検査（`--`）で、**既定で失敗**にします（多くは試験の書き間違いか配線の抜けだからです。`--allow-unchecked` で失敗にしません）。測るだけと頼んだもの（`uart(baud=None)` など）は measured（`ME`）で、失敗にしません。記録の形式と結果の意味は [docs/run-format.ja.md](docs/run-format.ja.md) にあります。

### 見出しと区間

見出しで、実行を区間の木に分けます。`#` がテスト、`##` がステップで、名前のない見出し（`##`）がその段を閉じます。`Recorder.section()` は見出しを開き、`with` の終わりで閉じます。キャプチャは、記録したときに開いていた区間のものになります（そのパスを一緒に記録します）。期待は、区間のパス（例 `test_pwm/duty=64`）に付けます。同じ親の下で名前が重なると、最初のものは名前のまま、2 回目から番号を付け（`duty=64`、`duty=64[1]`、`duty=64[2]`）、それぞれが自分の期待を持ちます。あとから同じ名前を足しても、前の名前は変わりません。段を飛ばすなど、壊れた構造は必ず NG と報告します。

### 検査

| 関数 | 検査すること |
| --- | --- |
| `square(pin, freq_hz, duty, freq_rel, duty_abs, jitter_max, outliers_max)` | 安定した矩形波を周期ごとに: 周波数（相対の許容）、デューティ（絶対）、周期のばらつき |
| `becomes(pin, level=v)` / `becomes(pin, freq_hz=, duty=, ...)` | 区間の終わりにレベルか波形になっていて、区間の前の状態から 1 度の変化でそこへ移ったこと（変化のところの半端なパルスは `irregular_max` 個まで）。変化の時刻を測る |
| `trim(検査, head_s, tail_s, head_periods=, tail_periods=)` | どの検査も、区間の両端を除いて判定する |
| `level(pin, value)` | ピンが動かない |
| `starts({pin: v})` / `ends({pin: v})` | 最初 / 最後のサンプルでのレベル |
| `only_moving([pins])` | 取ったほかのピンが動かない |
| `pulses(pin, count, period_s, period_rel)` | 立ち上がりの数と周期（`period_rel` は相対） |
| `i2c(scl, sda, transactions, freq_hz, freq_rel, released)` | 取引（アドレス、向き、バイト、アドレスと各バイトの後の ACK、`complete`）、SCL の速さ、終わりにバスが離されていること |
| `spi(clk, mosi, miso, cs, mode, mosi_bytes, miso_bytes, freq_hz)` | モード、両方の線のバイト、SCK の速さ、終わりに CS が High |
| `uart(pin, baud, data, baud_rel, idle, bits, parity, stop, errors)` | エッジから測ったビットレート、データ、アイドルのレベル、フレーミング / パリティの誤り。`baud=None` は測るだけ |
| `voltage(pin, level_v, level_abs_v, level_min_v, level_max_v, ripple_max_v)` | アナログのチャンネル: 平均が `level_v` ± `level_abs_v`、すべてのサンプルが `level_min_v`..`level_max_v`、ピークトゥピークが `ripple_max_v` 以下。与えたものだけを検査する |

ロジックの検査（`square`、`level`、`starts` / `ends`、`pulses`、`i2c`、`spi`、`uart`）は、`threshold=` を与えるとアナログのチャンネルでも動きます。電圧 1 つか、ヒステリシスの `(low, high)` です（ノイズのある遅いエッジが 1 つのエッジになります）。エッジは、2 つのサンプルを結ぶ線がしきい値を横切る所に置きます。分解能は ADC の 1 サンプルで、許容に足します。`threshold=` が無ければ、ロジックの検査の中のアナログのチャンネルは未検査で、理由にそう書きます。

ピンと役割は与えるので、これらの検査は照合で、推定ではありません。キャプチャの窓と許容誤差の決め方は、実機の例とともに [docs/capture-test-guide.ja.md](docs/capture-test-guide.ja.md) にあります（ここに挙げたものだけでなく、すべての検査も）。

キャプチャの meta に `time_base_slipped: true`（プローブが、いくつかのサンプルを遅れて取ったと知っている）があっても判定は変わりませんが、失敗の理由にそう書きます。

### Python API

```python
from wireskein.verify import verify, junit, dumps, lines, summary_line

report = verify("out/run1")          # dict: results（測った値つき）、summary、log
xml = junit(report)                  # JUnit XML
text = dumps(report)                 # JSON
print(*lines(report, ok=True), summary_line(report), sep="\n")   # CLI が出すのと同じ（ok=True が無ければ OK 以外の行だけ）
```

pytest からは、[pytest-embedded-wireskein](https://github.com/Open-Embedded-Probe/pytest-embedded-wireskein) を使います。test ごとに記録器 `ws_run` を渡し、test の後に照合します。

## キャプチャを取る

`wireskein capture` で、機器からロジックのチャンネルを取り、`.wireskein` に保存します。

```sh
pip install "wireskein[oep]"      # OEP のプローブを使うとき（oep-client-python）。sigrok は sigrok-cli が PATH に要る
wireskein capture --source oep:oep://30eda0ea068b --channels SDA=GPIO47,SCL=x035.scl --rate 20M --samples 200k -o i2c.wireskein
wireskein capture --source sigrok:fx2lafw --channels SDA=D0,SCL=D1 --rate 12M --samples 1M \
                  --trigger SCL:fall --pretrigger 1k --note "リフローの後" -o i2c.wireskein
```

| 取得元 | 機器 | チャンネルの指定 |
| --- | --- | --- |
| `oep:<アドレス>` | oep-client-python（その `acquire`）を使う OEP のプローブ。アドレスは OEP のアドレス `oep://<unit_id>`（経路を選ぶなら `?via=usb`、`cdc`、`net`、`tcp:HOST:PORT`、`tty:PATH`）、または短い形（シリアルポート、`tcp://HOST:PORT`） | プローブのチャンネルの名前（`GPIO47`）か、口の線の label（`x035.scl`）。番号は 1 回の起動の間しか通らない |
| `sigrok:<ドライバ>[?cli=名前]` | sigrok が対応する機器（`fx2lafw`、`dreamsourcelab-dslogic`、`demo` など）。`sigrok-cli` か、フルパスで足したそのフォークを使う（アプリのキャプチャのパネル、`WIRESKEIN_SIGROK_CLI`: [取り込み機材](docs/devices.ja.md) §5） | sigrok のチャンネル名（`D0` など） |

- `--channels` は、ロジックの各チャンネルに名前を付けます（`名前=番号`）。
- キャプチャの形式 1 を持つ OEP のプローブでは、すべてのサンプルまでは要らない線を、D サンプルの区切りごとに縮めて取れます。番号の後ろに `モード:D` で書きます（[ファイル形式](docs/wireskein-format.ja.md) §4.5）。
  - `CLK=6/sample:4`: 4 サンプルごとに 1 つ（ファイルでは `bits` の step 4）。
  - `CS=5/any_low:8`: 8 サンプルごとに、0 があれば 0（`any_low`。`any_high` はその逆）。
  - `EN=7/change_latch:64`: 64 サンプルごとに、最後のレベルと、変わったかどうか（`change_latch`）。
  - 照合は、縮めても確かなことだけを答えます（パルスの数は下限、縮めたレベルで読めたレベルは未検査）。
  - `--glitch-filter NS` で、プローブがすべてのロジックの線から NS より短いパルスを除き、読みを安定させます。使った幅は残し（`meta.probe.glitch_filter_ns`）、それより短いひげは判定しません（[capture-test-guide](docs/capture-test-guide.ja.md) §4.11）。
  - `capture` は、プローブが送ったバイト数と、設定から決まる値を示します（`data:`、`meta.probe.data`）。ストリームでは 1 秒あたりのバイト数も示します（`data rate:`、`meta.probe.data_rate`）。
- `--mode stream --duration 2s` で、ロジックのチャンネルを、プローブのメモリより長く取りながら送ります。
  - プローブがデータを落としたら、`--on-loss stop`（既定）はそこで止め、`--on-loss continue` は最後まで取ります。
  - どちらでも、取れたところは保存しますが、取得は失敗です（`INCOMPLETE` を出し、終了コード 1。ファイルは `complete: false`）。
- `--mode stream` に `--analog` を足すと、アナログも一緒にストリームで取ります（組で両方のトラックを始める。アナログだけでもよい）。各区間には、その時間のアナログのサンプルが入ります。
- `--mode repeat --segments 20` で、`--samples` の取得を 20 回、1 つのファイルに取ります（OEP の repeat）。終わった区画から読んで返すので、プローブが持てる数より多く取れます。
  - `--trigger` を付けると、取得ごとにトリガをかけ直し（rearm）、ファイルは `layout: segments` になります。区間ごとに、自分のトリガの位置と時刻を持ちます。ビューアはタブで切り替えます。
  - トリガが無ければ、区画は隙間なく続き、`timeline` の区間として並びます。
- `--analog 名前=番号[@入力範囲],...` で、アナログのチャンネルを足します（`--analog-rate`、`--analog-samples`。サンプル数の既定は、ロジックと同じ時間）。
  - OEP のプローブでは、ロジックとアナログを組（capture-group）で一緒に始めます。`--trigger` を付けると、組の出来事の元（OEP capture §4.4）で、すべてのトラックを 1 つの出来事で切ります。プリトリガは、各トラックが自分のサンプル数で持ちます。
  - アナログの線もトリガにできます: `--trigger VDD:fall:2.9`（2.9 V を下向きに横切った）、`VDD:low:2.9`（2.9 V より下にいる）。出来事の時刻と不確かさは `meta.probe` に残ります。
  - アナログの各チャンネルは、自分のレートと開始時刻（プローブの推定値と不確かさ）、生の値、入力範囲、基準電圧、プローブの出荷時の較正を持ちます。
  - sigrok では、アナログはデバイスの 1 つのレートで取ります。
- ファイルには、機器が実際に使ったレートを入れます。取得元が知っている情報（プローブの時計での最初のサンプルの時刻 `start_ns` とその不確かさ `start_uncertainty_ns`、`time_base_slipped` の印（プローブが、サンプルを取るのが遅れたと知っている。バッファの上限などで起きる。その辺りの時刻が伸びている可能性がある。`wireskein info` がそう説明し、NG の検査は理由にそれを添える）、トリガの位置を刻みで表した `trigger_tick`）も入れます。
- UART のプローブ（classic ESP32 の治具など）では、キャプチャの読み出しのためにリンクを速い速度に上げます。通る速度を試して選び、口とプローブごとに結果を覚えます（oep-client-python の機能）。
  - `--fast 0` で起動時の速度のまま、`--fast 921600`（並べることもできる）でその速度だけを試します。
- USB のあるプローブ（ESP32-P4 など）は、USB で開くのがよいです（`oep:oep://<unit_id>` か `?via=usb`）。vendor bulk のインターフェースで、毎秒数 MB を落とさずに読み出せます。USB シリアル（CDC）の口は遅く、負荷が高いと応答を落とすことがあります。
  - `capture` は、リンクがどうなったか（速度、試した結果、読み出しの時間）を表示し、`meta.probe.link` に残します。
- Python からは `wireskein.sources.capture(取得元, Request(...), 出力先)` です。
- バスに乗る自分のプロトコルは、表で宣言します（`wireskein --definitions DIR`、[docs/protocols.ja.md](docs/protocols.ja.md)）。何にどの方法が合うかは [docs/extending.ja.md](docs/extending.ja.md) にあります。

## ブラウザでキャプチャを見る

```sh
wireskein gui capture.wireskein    # その記録をブラウザで開く（.wireskein、.sr、.vcd）
wireskein gui runs/run1/           # 記録した run: 区間、OK / NG、run のパネル
wireskein gui runs/                # runs/ の下の記録と run の一覧のページ
```

下の「web のアプリ」（wheel に同梱）をローカルのサーバーで出し、記録をそこで開きます（`?file=`）。

- サーバーは 127.0.0.1 にだけ開き、起動ごとのトークン付きの URL を表示します。トークンのない要求や、別のホスト名への要求は断ります。
- ベンチのマシンで動かすときは、ポートを転送し（`ssh -L ポート:127.0.0.1:ポート ベンチ`）、表示された URL を開きます。
- 返すのは、web のアプリと、指定したディレクトリの下の記録のファイルだけです。

こうして開くと、静的なサーバから開いたときより多くのことができます。

- **保存は元のファイルへ。** マーカー・メモ・チャンネルの並びを、開いたファイルに書き戻します（サーバが隣に一時ファイルを書いて、元のファイルに名前を付け替える）。ほかのところから開いたときの保存はダウンロードです。
- **run。** run のディレクトリは run として開きます。キャプチャ、照合（サーバが `wireskein verify` のエンジンで裏で作る。run のパネルにデスクトップのアプリと同じく区間ごとの進みが出る）、時間軸の区間の帯と OK / NG、run のパネル（結果、次の NG、キャプチャ）。
- **2 つの記録を比べる。** 一覧のページで記録を 2 つ選んで *Compare* を押すと、2 つ目が比べる相手として 1 つ目の下に並びます（`?file=…&ref=…`）。

取り込みはデスクトップのアプリで。

ソースのチェックアウトでは（ビルドしたアプリは git に入れない）、web のアプリを一度ビルドすれば `wireskein gui` が `web/dist` を出します。

```sh
sh web/build.sh          # wasm-bindgen CLI と Node.js が要る: 下の「web のアプリ」
uv run wireskein gui capture.wireskein
```

手元で作る wheel に入れるには、先に `web/dist` を `src/wireskein/web/` に写します（Build のワークフローと同じ）。

## デスクトップのアプリ（wireskein-gui、作成中）

```sh
wireskein-gui capture.wireskein        # 記録（.wireskein・.sr・.vcd）。run のフォルダか run.json なら試験の run を開く
wireskein-gui --synth 1e8              # 10^8 の変化の合成の記録で試す
wireskein-gui --synth 1e8 --bench out.txt   # ベンチ: 拡大と掃引、数字を out.txt に
```

ワークフロー「GUI bench」が、このベンチと web のアプリ・GUI のコアのベンチを GitHub の Linux と Windows のランナーで流す（GUI に
触れる main への push か手で。GPU がないので CPU の側の数字）。報告と summary.json は artifact の `gui-bench-<run id>` に入り、
展開した 2 つを `python bench/gui_compare.py OLD_DIR NEW_DIR` で比べる。

ネイティブのアプリ（egui、wgpu）。リリースごとの `wireskein-rs` のアーカイブに `wireskein-rs` と並べて入れる。GUI のコア
`crates/wireskein-view` の描く側で、記録を読み終わるのを待たずに開き（要約から描き、解析は裏で）、見つけたバスとその確からしさ、
波形から独立した結果の一覧（いくつでも、別の窓にも）、誤り・データ落ち・隙間・区画と試験の NG を載せた全体の地図、試験の区間の
帯、カーソルと測定、名前・メモ・色を持ちファイルに残るマーカー、線の名前・色・順・グループ・バス、コアの方式の一覧から作る手で
足す解析、言葉で探す検索、書き出し（表を CSV / JSON、選んだ範囲を記録に、表示を PNG に）、すべてのコマンドのパレット（英語でも
日本語でも）と好きなキー、英語と日本語の表示を持つ。試験の run の確かめは裏で走り、区間ごとに進みを出す（確かめた区間を数える。その間も run の記録を開ける）。
見分けられないほど細かい注釈をまとめた所（と全体の地図）は、その中の誤り・疑わしい・読めないの割合を、それぞれの色で割合の
高さに出す（多くの中の少しの誤りは細い線のまま）。2 つ目の記録と比べられる（「比べる」のパネル）: その線が同じ時刻でこの下に
出る。両方にあればファイルの合わせ込み・プローブの時計・壁時計で、なければそれぞれのマーカーか手で合わせ、カーソルで両方を
またいで測れる（片方のエッジからもう片方のエッジまで）。そのマーカーも描き（動かせない。色は別）、主の記録と同じく解析もする
（別の仕事）: 注釈をその線の下に、見つけたバスを「バス」のパネルにその記録の名前で並べる。どれも主の記録の時刻で。全体の地図にも
出し、2 つの違いも出す: こちらの線と組にした比べる記録の線（既定は同じ名前の線。「比べる」のパネルで別の線と組にできる）の
レベルが、決めた長さ（既定は粗い方の速さの 3 サンプル）より長く違う所を両方の記録のエッジから探し、「比べる」のパネルに並べ、
順に見ていける（`Alt+D`、`Alt+Shift+D`）。開いているファイルをほかの道具が書き換えると、すぐにバーで知らせる（1 秒ごとにファイルの
大きさと時刻を見る）: 読み直す（保存していないものは先に聞く）か、このままにする。
波形の道具: 測定の表（「測定の表」のパネル: 選んだ線ごとに、表示中・選んだ範囲・区画全体で、デジタルの線はエッジ・周波数・周期・
デューティ・High と Low の幅の最小 / 平均 / 最大 / σ、アナログの線は最小・最大・平均・RMS・p-p と、決めた 2 つのレベル（既定は
範囲の 10〜90 %）の間の立ち上がり・立ち下がり時間と周波数。表示を動かすとついてくる。長い範囲は裏で）、線の全周期（「全周期」の
パネル: 1 周期を 1 行に、クリックでその周期を波形に出してカーソルを両端に、ジッタを σ と p-p で、周期・High・Low の幅の
ヒストグラム、外れ値の印と前後へ）、線そのものからのパターン検索（「パターン検索」のパネル: 線ごとにレベル 0 / 1 / X とエッジ
立ち上がり / 立ち下がり / どちらでも、線のパルスかその前の間隔の幅の条件。当たりの数、全体の地図の印、`F4` / `Shift+F4` で
前後へ）、表示を数値で決める（波形の上の欄に `1ms..2ms`、`1ms+500us`、`10us`。選んだ時刻の基準で。`Ctrl+G`）。複数の記録を
タブで開ける（開いた記録は自分のタブに。タブごとにビュー・マーカー・比べる記録・設定を持ち、裏でも仕事が進む。キー・テーマ・言語は
共通。保存していないもののあるタブは閉じる前に聞く。`Alt+T`、`Alt+W`、`Alt+PageDown` / `Alt+PageUp`。ダブルクリックでタブの
名前を変え、バーに沿ってドラッグで並べ替える）。
測定の表は線ごとに出す項目を選べ、合否の限界をその単位で打てる（`20us`、`45 %`、`50 kHz`、`3.3 V`）: 周期・パルスの幅・
デューティ・アナログの立ち上がりと立ち下がりは外れた 1 つずつ、ほかは範囲で 1 回が外れ。行に限界と ✓ / × と外れの数、全体の地図に
外れの印、順に見ていける（`Alt+L` / `Alt+Shift+L`）。限界は記録に残す（`view/measures.json`）。「線の間の遅れ」のパネルは、ある線の
各エッジから別の線の次のエッジまで（立ち上がり・立ち下がり・どちらでも）を表にし、統計とヒストグラムを出す。限界を決めればセット
アップ / ホールドの確かめになる。パターン検索は段にできる: あるパターンの後、決めた時間以内（または後ならいつでも）に別のパターン、と
続ける。段にはバスの値の条件も付けられる（線を束ねたバス、または解析の層の値: `0x50`、`!=5`、`0x10..0x1f`）。バスの値を測定の表の
行にして限界を決めることもできる。道具の表（判定付きの測定・限界の外れ・全周期・遅れ・パターンの当たり・端末の行）は CSV か JSON
で保存でき、限界の外れ・パターンの当たり・外れた遅れは目盛りの下に帯で出す（クリックでそこを出す。種類ごとに表示メニューで出す・
出さない）。タブの名前は記録ごとに覚える。タブは別のウィンドウに出せる（タブのメニュー、または「タブを新しいウィンドウで開く」。
ウィンドウを閉じると戻る）。そこでも仕事と取り込みは続く。web のアプリでは同じ操作で、URL から開いた記録を新しいブラウザの
ウィンドウで開く。
デスクトップのアプリは 127.0.0.1 に自動化の API を開ける（`wireskein-gui --listen`、または ファイル → ローカルの API を開く。
暫定）: ほかのプログラムや AI のエージェントが状態（記録・表示・カーソル・マーカー・主張・範囲の一覧の行・範囲の測定）を読み、コアの
コマンドを JSON で送る。あなただけが読めるファイルのトークンが要る（[インターフェース](docs/interface.ja.md) §7.1。Python からは
`wireskein.gui_remote`）。`wireskein mcp` は stdio の MCP のサーバで、同じことを AI のエージェントに道具として渡す（表示と
カーソル・主張・行・限界付きの測定・全周期・遅れ・パターン・コマンド・マーカーとメモ・書き出し）。アプリなしでファイルを解析する
道具もある（[インターフェース](docs/interface.ja.md) §7.2。登録は `{"command": "wireskein", "args": ["mcp"]}`）。どちらも
波形の画像（PNG。アプリが自分で描くので、ウィンドウを隠しても最小化してもよい）を返し、変わったこと（解析の終わり・取り込みの
終わり・マーカー・表示の移動: `GET /api/events`、`gui_wait_event`）を知らせる。
自動の読みを直せる: 主張の上で（見つけたバスのパネル、結果の一覧の行のメニュー、波形の帯のメニュー）「違う」はその読みを外して区画を
読み直し、「これは…」は手で解析を足すフォームに主張を入れて、方式・線・ボーレートをヒントとして指定し、「1 つのバス」はその線の外に
またがる読みを外す（線のパネルの印の線からも）。ヒントは × で外せるチップで出し、記録に残す（`view/hints.json`、`--hint` と同じ形）。
「端末」のパネルはバスで読んだ文字を時刻つきの行で出す（UART、または SCPI の組のコマンドと応答を時刻順に。文字でないバイトは 16 進で
間で切る）。行をクリックすると波形に出す。ビューに連動するかどうか、絞り込み、写す。見ている区間の解析を
`wireskein analyze --mode all` と同じ文書で書き出し、注釈の行を `annotate --save` と同じにファイルに残す（「解析の設定」のパネルか
パレット）。このパネルで定義のディレクトリも選ぶ: そのデバイスの定義（`devices/`）を解析が読む。方式とマーカーの方言は Python の
`wireskein` だけが読み、パネルにそう出す。
窓にファイルを落としても開ける。線の並びは、マーカーを残すときに記録そのものにも残す（`view/layout.json`。ファイルを開いた人に
同じに見える）。利用者ごとに残すもの（言語、テーマ、最近のファイル、パネルの並べ方、キー、自分の並びを持たない記録ごとの線の
並び）は OS の設定のディレクトリの小さなファイル（`wireskein/gui.json`）。ビルドには Rust 1.95 が要る（eframe 0.38）。

取り込み（「取り込み」のパネル、`F5` で始める、`Shift+F5` で止める、`Ctrl+F5` で前回と同じに）: ドライバから見える機材（デモの
機材と OEP のプローブ。探せなかった種類は理由を出す）、開いた機材の素性と、できること、そこから作る設定の欄（機材ごとの画面は
作らない）: 線（機材の id と記録する名前）、選んだ線の数で機材が取れる速さ、サンプル数か秒、1 回・繰り返し（区切って）・流し、
機材が持てばトリガとその前のサンプル数、機材が設定できれば閾値、間引く線、データ落ちで止めるか続けるか、書き出し先。機材が
持てばアナログの線とその電圧のトリガ、機材が出すほかの設定（すぐ構える、トリガを待つ長さ、グリッチの除去、ヒステリシス、UART の
リンクの速さ、アナログの速さ。どれも型・範囲・既定・説明から欄を作る: `Caps::options`）。機材が断る
ものは、何も送る前に、その欄の所に理由を出す。取り込み中は、受けた量、書き出し待ち（予算に対して）、データ落ちを数字と棒で出す。
結果は記録として開く（データ落ちがあれば失敗と出し、取れた所は残す）。保存するまではメモリに置き、`.wireskein` で保存するか、
終わったときに書き出す。設定は名前を付けて残せる。機材を押さえるのは取り込んでいる間だけ（OEP のプローブの lease も）。取りながら
波形を見るのは次の段。機材なしで試すには `demo:counter`、データ落ちを見るなら `demo:counter?drop=3`。

## web のアプリ（web/、作成中）

リリースごとに、ビルドしたものを `wireskein-web-版.zip`（と `.sha256`）としてアプリのアーカイブと並べて置く。展開して配る
（展開したフォルダで `node tools/serve.mjs`、Node.js 22.12 以降、http://127.0.0.1:8080/ を開く。または `dist/` をどの静的な
web サーバーに置いてもよい。ページは http(s) で開く。ディスクのファイルとしては開けない）。ソースからビルドするには:

```sh
cargo install --locked wasm-bindgen-cli --version 0.2.130   # 初めに一度。rustup target add wasm32-unknown-unknown も
web/build.sh                                  # コアを wasm32 に、JS の糊、npm ci、vite → web/dist
cd web && node tools/serve.mjs --files ../tests/data          # http://127.0.0.1:8080/
# http://127.0.0.1:8080/?file=files/examples/mixed-1.wireskein  か  ?synth=1e8（&bench=1&report=1 でベンチ）
```

同じ GUI のコアをブラウザで。`crates/wireskein-view-wasm` がコアを wasm-bindgen で包み、セッションは Web Worker で動く（仕事は
フレームの合間に、フレームを先に。作り物の線の要約は専用の worker で、analyze と decode はもう 1 つの worker で）。ページ（Solid・dockview・WebGPU か WebGL2）はコアの作るフレームを
描き、コマンドを送るだけ。ブラウザでできる所はデスクトップのアプリと同じ要素: 線の並び、マーカー、時刻の基準、カーソルと測定、
手で足す解析、結果の一覧、見つけたバスと確からしさ、この下に並べて比べる 2 つ目の記録、測定の表、線の全周期とヒストグラム、
パターン検索、波形の上の欄で数値の表示範囲、タブで複数の記録（タブごとにコアの worker）、主張を直してヒントで読み直す、
バスで読んだ文字の端末、解析の書き出し（JSON）と注釈をファイルに残す、コマンドパレットとキー、英語と日本語。
書き出しはダウンロード（一覧を
CSV / JSON、選んだ範囲をマーカーごと .wireskein に、表示を PNG に）。記録はファイルの選択・窓へのドロップ・URL から開き、パスは
読まない。`wireskein gui` から開くと、記録を元のファイルに保存し、試験の run も開く（上）。静的なサーバからでは保存はダウンロードで、run は
デスクトップのアプリで。取り込みはデスクトップのアプリで。`node tools/smoke.mjs` でビルドしたものをヘッドレスの Chrome で確かめる。
ビルドしたものは git に入れない。

## WireSkein のファイル（.wireskein）と変換

WireSkein のファイル（`.wireskein`、中身は zip）は、キャプチャと、それに付くもの（添付、メモ、マーカー、復号の注釈）を 1 つに持ちます。道具は、名前ではなく中身で見分けます。キャプチャは、各チャンネルを自分のサンプルレートのまま持ちます。帯域に収めるために一部のチャンネルを間引くプローブ（例: 32 サンプルに 1 つ）は、取ったサンプルだけを `step=32` で保存します。間を埋める水増しはしないので、ビューアは実際にあるサンプルだけを見せられます。読み書きは、標準ライブラリだけで動く `wireskein.capture` で行います（numpy は、線を変化にするときだけ使います）。

```python
from fractions import Fraction
from wireskein import capture as wc

part = wc.Part(n, [
    wc.Channel("PA5", wc.pack(pa5_samples), n),                 # samples: 1 サンプル 1 バイト（0 か 1）
    wc.Channel("PB0", wc.pack(pb0_samples), n // 32, step=32),  # 1/32 のレートで取ったチャンネル
], {"start_ns": seg.start_ns, "start_uncertainty_ns": seg.start_uncertainty_ns})
wc.write("c.wireskein", wc.Capture(100_000_000, [part]))
channels = wc.from_interleaved(data, ["PA5", "PA7"], width=8)    # プローブの並び: 1 サンプル width ビット、ビット k がチャンネル k

cap = wc.read("c.wireskein")                                     # すべての区間と、落ちたもの（cap.lost）
initial, edges = cap.parts[0].channel("PA5").changes()           # 区間の刻み 0 からの刻み
```

アナログのチャンネルも、同じファイルに入れられます。

- 各チャンネルが、自分のレートと最初のサンプルの時刻（`t0_ticks`）を持ちます。ADC の実際のレートがロジックの刻みの整数倍でなくても、本当の時刻のまま持てます。
- ADC の値は、生のまま、1 次式の換算（`zero`、`scale_nv`）と一緒に保存します。
- 取ったときの情報（ピン、減衰、基準電圧、プローブの出荷時の補正値）も、分析で使うかにかかわらず保存します。

```python
wc.write("m.wireskein", wc.Capture(20_000_000, [wc.Part(n, [
    wc.Channel("CLK", wc.pack(clk_samples), n),
    wc.analog_raw("VBUS", raw_values, Fraction(80_000_000, 1667), width=16, value_bits=12, zero=0, scale_nv=805_860,
                   pin=22, attenuation_db=12, reference={"source": "vdd", "mv": 3300}),
    wc.analog_volts("SINE", volts, 1_000_000),                     # 電圧（sigrok や Saleae から）
])], meta={"probe": {"chip": "ESP32-P4", "calibration": {"scheme": "curve-fitting-v1", "raw": "..."}}}))
```

テストの記録では、同じチャンネルを `rec.capture(t, tick_hz, channels=[...])` に渡します。

`wireskein capture --source sigrok:<ドライバ>` で、アナログのチャンネルも取れます（`--channels CLK=D0,VBUS=A0`）。解析は、ロジックのチャンネルを読みます。照合は、アナログのチャンネルも読みます（`voltage()` と、ロジックの検査の `threshold=`）。形式の仕様は `docs/wireskein-format.ja.md` にあります。

プローブが返すアナログの開始時刻は、推定値です（ADC は数百 µs ずれて始まったり、少し速く・遅く動いたりします）。同じ信号をロジックとアナログの両方で取っておけば（同じネットを両方につなぐ、または目印のパルス）、`wireskein align` がそのエッジからオフセットと時間の倍率を求め、`attach/alignment.json` に入れます。サンプルと記録した時刻は変えません。

```sh
wireskein align m.wireskein --reference SYNC --via SYNC_A --threshold 1.0,2.3 --save
# SYNC_A against SYNC: start +197.890 us, scale +1490.7 ppm, 166/166 edges matched, residual 5.665 us
```

ほかの道具は、結果を `attach/alignment.json`（wireskein-format §5.1）から読みます。周期的な信号は、開始のずれがその周期より大きくなりうると、答えが 1 つに決まりません。`--max-offset` を与えるか、不規則な目印のパルスで合わせます。

2 つのプローブで同時に取ったキャプチャも、同じ方法で合わせられます。両方が見た信号（それぞれのピンにつなぐ）を使います。

```sh
wireskein align B.wireskein --to A.wireskein --reference SYNC --via SYNC --save
# B.wireskein onto A.wireskein: tick 0 at +3699.999 us, clock -79.98 +- 0.02 ppm, 264/264 edges matched, residual 0.031 us
```

結果は、B の `alignment.json` に（A を見分ける情報と一緒に）入ります。どちらのファイルのサンプルも変えません。ビューアの「Add another probe's file」で、B のチャンネルを A の時間軸に並べて表示できます（Python からは `align.between()`）。

WireSkein のファイルには、キャプチャについてのほかの情報も入れられます（取得の設定、配線のメモ、分析の結果など）。

- **添付**: 名前付きのファイルです（テキスト、JSON、bytes）。後から差し替えられます。
- **メモ**: 追記専用の記録です。1 回の呼び出しで 1 件、時刻付きで足します。

どちらも、既存のファイルに、チャンネルのデータを書き直さずに足せます。

```python
wc.attach("c.wireskein", "probe.json", {"fw": "1.2", "plan": plan})   # dict / list は JSON、str はテキスト、bytes はそのまま
wc.note("c.wireskein", "PA5 がうるさい。次は線を短く")
wc.note("c.wireskein", {"i2c": transactions}, kind="analysis")
wc.attachments("c.wireskein"), wc.notes("c.wireskein")
```

```sh
wireskein info c.wireskein                                  # チャンネルとレート、メタ情報、添付、メモ
wireskein states c.wireskein --pin PB6                      # 線ごとに、レベル、波形、そのあいだの半端なパルス
wireskein note c.wireskein "リフローの後に取り直し"
wireskein attach c.wireskein setup.txt --text "SDA/SCL に 10k のプルアップ"
wireskein attach c.wireskein scope.png scope.png            # どんなファイルでも
```

テストの記録では、`rec.capture(..., attachments={...})` でキャプチャと一緒に添付を保存します。添付とメモは、`.sr` への変換と、`.sr` からの戻しでも持ち運ばれます。

形式の変換は、コマンドで行います（形式は拡張子で決まります）。

```sh
wireskein convert c0001.wireskein c0001.sr     # PulseView 用: 1 つのレート、遅いチャンネルは水増し
wireskein convert c0001.sr c0001.wireskein     # 戻す: チャンネルは本当のレートに戻る
wireskein convert c0001.wireskein c0001.vcd    # GTKWave など: 変化点だけ。各チャンネルは自分のレートのまま
wireskein convert saleae.vcd s.wireskein       # ほかの道具の VCD: 刻みは変化の時刻の最大公約数
wireskein convert long.sr part.wireskein --from 0.1 --to 0.5   # 一部を切り出す。初めからの秒（meta.excerpt）
```

`.sr` は全チャンネルで 1 つのレートなので、遅いチャンネルは最も速いレートに水増しします。各チャンネルの本当のレートは、`.sr` の中の `wireskein.json` に残します。sigrok はこのファイルを無視し、WireSkein は読み戻します。PulseView では、水増しした値も取った値と同じに見えます。

ロジックの `.sr` は、サンプルのブロックごとに、そのまま WireSkein のファイルへ変換します。どんな長さの記録（高いレートの長いストリーム、数 GB）も、ブロックの分のメモリで済みます。`--from` / `--to` で、その一部だけを書きます。

## キャプチャを復号する

```sh
wireskein analyze capture.wireskein          # WireSkein のファイル、sigrok の .sr、VCD
wireskein analyze capture.sr --hint '{"protocols": ["i2c"]}'
wireskein analyze m.wireskein --threshold TX=1.0,2.3        # アナログのチャンネルも、ロジックとして読んで復号する
wireskein analyze capture.sr --mode all --out result.json
wireskein segments capture.sr --results                   # UART にマーカーの行を流したキャプチャ
```

`--hint` は、試すものを絞ります。プロトコルの名前や、ピンとその役割、ボーレートを渡せます。結果は、それでもデコーダー自身の検査で採点します。

配線が分かっているとき（部品をバスで動かした記録など）は、`wireskein decode` が、指定したバスをその役割のとおりに復号します。短いケースで証拠が少なくても出します。キャプチャの区間ごとに、読めなかった所と落ちた所も一緒に出します（[docs/analysis-format.ja.md](docs/analysis-format.ja.md)）:

```sh
wireskein decode c0001.wireskein --spec '{"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}}]}' --out analysis.json
```

```python
from wireskein import capture
from wireskein.decode import analyze, export

cap = capture.read("capture.wireskein")                             # .sr、.vcd、足した形式も
res = analyze(cap, {"protocols": ["spi"]})                          # パートが複数なら cap.parts[k]
doc = export(res, cap)
capture.write("capture.vcd", cap)                                   # 名前で: .sr、.vcd、ほかは WireSkein
```

`decode` と `analyze` は、バスごとに、どう読めたかを stderr に出します。読めたフレームとそのうち検査の合ったもの、
読めなかった所、クロックの速さ、うまく読めないときは、クロックに対してサンプリングが遅いのか（取り直す速さを、少なくとも
とベストの 2 つで）、線にノイズが乗っているのか（ひげ、揺れ）。読めるように取るには、それぞれに何をするか:
[docs/capturing.ja.md](docs/capturing.ja.md)。

長いキャプチャ（数 GB）は、ブロックごとに読み、区切って分析します。長さによらず、メモリは決まった量で済みます
（[docs/long-captures.ja.md](docs/long-captures.ja.md)）:

```sh
wireskein survey long.sr                                   # それぞれの線が全体でどう動くか。1 回読む
wireskein decode long.sr --spec spec.json --split workers=4 --items items.ndjson --out analysis.json
wireskein analyze long.sr --pins SWCLK,SWDIO --split max_edges=500000
```

## 安定性

版 1 までは、互換のない変更をしてよいものとし、後方互換は保ちません。

- どの形式も、版 1 までは番号 1 です（`wireskein/1`、`wireskein-run/1`、`wireskein-analysis/1`、ファイルの中の部分）。互換のない変更でも上げません。版 1 からは、互換のない変更で番号を上げ、足す変更では上げません。読み手は、知らない番号ははっきりしたエラーで断り、知らないキーは無視します。古い番号を読み続ける口は作りません。
- 足す変更（新しいキー、新しい引数）は、既定で今の意味を保つ形で入れます。
- `wireskein._engine` は内部です。

## リポジトリの構成

```text
src/wireskein/          package（capture、runlog、verify、decode、sources、cli、_engine、decl/ のデータ）
tests/                  pytest（tests/data: 実機のキャプチャと例）
eval/                   analyze の推定を測る: 正解付きのコーパスとスクリプト（package に入れない）
docs/                   仕様と設計の決定（英語と日本語）
tools/                  ビューアの取得とリリースのスクリプト
```

推定を測るには、`uv sync` の後、`cd eval && uv run python evaluate.py --set heldout` です。[eval/README.ja.md](eval/README.ja.md) を参照。

## 開発

uv のほかに Rust（stable。`rust-version` は Cargo.toml）が要ります。`uv sync` が Rust のコアを `src/wireskein/` にビルドします（git では無視）。Rust を変えたときはビルドし直します。

```sh
uv sync                          # Rust のコア（wireskein._core）をビルド
uv run pytest                    # 既定: 全部の部分を Rust のコアで
WIRESKEIN_RUST=none uv run pytest   # Python の実装で
cargo test --workspace --exclude wireskein-py
uv build                         # sdist と、この機械の wheel
```

## リリース

pytest-embedded-arduino-cli と同じく、GitHub Actions で出します。

1. `CHANGELOG.md` の `## Unreleased` を更新します。
2. `Release` の workflow を手で実行し、版（`X.Y.Z`）を入れます。
3. 残りは workflow が行います。
   - `pyproject.toml` と `src/wireskein/__init__.py` の版を書き換える
   - 変更履歴を新しい版の見出しの下へ移す
   - Rust の crate の版も書き換える
   - テストを行い、コミットして `v<版>` のタグを付ける
   - タグからビルドする（`build.yml`: 5 つの環境の wheel と sdist、`wireskein-rs` の圧縮ファイル）
   - GitHub Release を作って圧縮ファイルを付け、wheel と sdist を PyPI に出す
   - ビルドしたものは git に入れない

PyPI への公開は Trusted Publishing で行います。

## ライセンス

MIT
