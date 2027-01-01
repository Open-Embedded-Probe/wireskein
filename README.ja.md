# WireSkein

![WireSkein: オープンソースのロジックアナライザーライブラリー](https://raw.githubusercontent.com/Open-Embedded-Probe/wireskein/main/docs/images/wireskein-top.jpg)

[English README](https://github.com/Open-Embedded-Probe/wireskein/blob/main/README.md)

WireSkein は、ロジックアナライザーの記録を読むツールです。どの線にどのバスが流れているかを自分で見つけ、何が送られたかを示します。読んだ結果は、画面で見ることも、テストで期待値と照らすことも、スクリプトや AI エージェントに渡すこともできます。MIT ライセンスです。

[![UART・I2C・SPI の波形と、その下に読み取った内容](https://raw.githubusercontent.com/Open-Embedded-Probe/wireskein/main/docs/images/reading.svg)](https://open-embedded-probe.github.io/wireskein/)

**インストールなしで、すぐに試せます。** [ブラウザ版](https://open-embedded-probe.github.io/wireskein/)を開いて「デモで試す」を押すと、この絵の記録が出ます。手元の `.wireskein`・`.sr`・`.vcd`・`.csv` をドロップしても開けます（ファイルはブラウザの外に出ません）。プロトコル・ピン・速度は指定していません。自動で見つけたものです。

## できること

- **バスを見つけて読む。** UART、I2C、SPI、CAN、USB、SWD、JTAG、I2S、1-Wire など、40 種類ほどのプロトコルを読みます。I2C と SPI の部品は約 300 種類を名前で示し、UART でつなぐモジュールも読みます。ボタンのばたつき、ロータリーエンコーダー、モーターの PWM など、バスではない線も見分けます。→ [読めるもの一覧](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/supported.ja.md)
- **どのくらい確かかを示す。** バスごとに、確定・有力・あいまいの区別と、その根拠を出します。読めなかった所、データの欠落、レートの不足も隠さずに示します。
- **テストの波形を判定する。** 線がどう動くべきかをコードで書いておくと、`wireskein verify` が測定値付きで OK か NG を答えます。出力はテキスト、JSON、JUnit XML です。→ [取り込みデータを使ったテスト](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/capture-test-guide.ja.md)
- **手元の機材で使える。** OEP プローブ（ESP32-P4 のボードなど）、sigrok-cli が対応する機材、Saleae、PicoScope、Digilent、LAN につないだオシロスコープから取り込めます。それらが保存したファイルも開けます。→ [使える機材](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/tutorial.ja.md#31-使える機材)
- **ロジックと電圧を 1 つのファイルに残す。** 線ごとに本来のレートを保ち、実際に取ったサンプルだけを入れます。電圧の記録でも、デジタルの信号なら、ほかの線と同じように読みます。

## 3 つの使い方

| | 向いていること | はじめに読むもの |
| --- | --- | --- |
| **アプリ**（`wireskein-gui` と[ブラウザ版](https://open-embedded-probe.github.io/wireskein/)） | 波形を見る。取り込み、波形の上に出る読み取り結果、測定、検索、比較 | [はじめてのロジックアナライザー](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/tutorial.ja.md)、次に[アプリの使い方](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/app.ja.md) |
| **コマンドラインと Python**（`wireskein`） | 画面なしで、取り込みから合否まで。スクリプト、pytest、CI | [上級者向けの手引き](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/guide-advanced.ja.md) |
| **AI エージェント**（`wireskein mcp`） | MCP を通して、エージェントに取り込み・解析・判定をさせる | [AI エージェント向けのガイド](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/ai-guide.ja.md) |

回路が動かず、波形ではどう見えるのかを知りたいときは、[解説付きサンプル波形集](https://open-embedded-probe.github.io/wireskein-samples/README.ja.html)があります。応答しないセンサー、化けた文字、リンギングなどを集めました。

## インストール

**アプリ**: [最新のリリース](https://github.com/Open-Embedded-Probe/wireskein/releases/latest)から、インストーラーを選びます（Windows は `.msi`、macOS は `.dmg`、Linux は `.deb` か `.AppImage`）。インストールしないポータブル版もあります。Python は要りません。

**コマンドラインと Python**（Python 3.11 以降）:

```sh
pip install wireskein              # または uv add wireskein
pip install "wireskein[oep]"       # OEP プローブからも取り込むとき
```

ビルド済みの wheel は、Linux（x86_64、arm64）、macOS（arm64）、Windows（x86_64）用です。ほかの環境では pip がビルドするので、Rust が必要です。各リリースにある `wireskein-rs` は、Python なしで動く同じコマンドラインです。

## 1 分で試すコマンドライン

実機は要りません。デモデバイスから取り込み、記録に何が入っているかを尋ねます。

```sh
wireskein capture --source demo:buses -o demo.wireskein
wireskein summary demo.wireskein
```

```text
demo.wireskein: 0.1 s at 10 MS/s, 8 channels, complete
spi   confirmed  clk=SCLK cs=CS miso=MISO mosi=MOSI with SPI NOR flash  20 transfers, 0 errors
i2c   confirmed  scl=SCL sda=SDA  40 transactions, 0 errors
uart  confirmed  data=TX 115150 baud  20 lines, 0 errors
uart  confirmed  data=RX 57598 baud  20 lines, 0 errors
quality: the rate is enough for every clock, no noise, no line stopped
```

`wireskein analyze demo.wireskein` は全部を JSON で出し、`wireskein gui demo.wireskein` は波形をブラウザで表示します。

### テストで使う

線がどうなるべきかを、テストがすることの横に書きます。

```python
from wireskein import sources
from wireskein.runlog import Recorder, i2c, uart

rec = Recorder("run1", target="demo")
with rec.section(1, "boot", expect=[
    uart("TX", 115200, text="Hello, wireskein!\r\n"),
    i2c("SCL", "SDA", [{"addr": 0x50, "rw": "write", "bytes": [0x00]},
                       {"addr": 0x50, "rw": "read", "bytes": [0x12, 0x35]}]),    # わざと間違い: 実際は 0x34
]):
    lines = [("TX", "D0"), ("SCL", "D1"), ("SDA", "D2")]
    rec.capture_from("demo:buses", sources.Request(lines, rate_hz=1_000_000, samples=5_000))
rec.close()
```

`wireskein verify run1` が、合っているものと違うものを示し、終了コード 1 で終わります。

```text
OK  boot  uart  c0001.wireskein  [a bit 8.681 us: 8.68 samples of 1 us]
NG  boot  i2c  c0001.wireskein  transactions differ: #1 want 0x50 read [12 35:NACK], got Sr 0x50 read [12 34:NACK] P  ...
1 ok, 1 ng, 0 unchecked, 0 measured, 1 notice (1 segments, 1 captures)
```

確かめられなかったもの（ピンを取り込んでいないなど）も、指定しなければ不合格です。pytest では、[pytest-embedded-wireskein](https://github.com/Open-Embedded-Probe/pytest-embedded-wireskein) がテストごとに記録して判定します。

## 文書

| したいこと | 読むもの |
| --- | --- |
| ロジアナをはじめて使う | [はじめてのロジックアナライザー](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/tutorial.ja.md) |
| バス、部品、ファイルが読めるかを確かめる | [読めるもの一覧](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/supported.ja.md) |
| うまく読めないバスを読めるようにする | [上手に取り込むには](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/capturing.ja.md) |
| 記録を読む、書く、変換する | [記録ファイルを扱う](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/files.ja.md) |
| 自分のプロトコル、部品、測定器を足す | [独自の解析を追加する](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/extending.ja.md) |
| コマンド、オプション、Python の名前を調べる | [コマンドラインと Python API](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/interface.ja.md) |
| 全部を見る | [文書の一覧](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/README.ja.md) |

## Open Embedded Probe

[Open Embedded Probe（OEP）](https://github.com/Open-Embedded-Probe/oep-spec)は、開発中のチップにつないだ小さなボードと、PC 上のソフトウェアの間の、オープンなプロトコルです。1 台のプローブが、デバッガ、ターゲットのコンソール、テスト治具、ロジックアナライザーを兼ねます。ESP32-P4 をプローブにすると、16 本で 20 MS/s、2 本なら 160 MS/s まで取り込めます。ファームウェアは [oep-probe-arduino](https://github.com/Open-Embedded-Probe/oep-probe-arduino) です。

## 開発の状況

**ベータ版**です。バージョン 1 までは互換性のない変更が入り、古い形式は読めなくなることがあります。それまで、どの形式も番号は 1 のままです。読む側は、知らない番号を拒否し、知らないキーは無視します。何が安定していて何が変わりうるかは[コマンドラインと Python API](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/interface.ja.md)に、変更点は[変更履歴](https://github.com/Open-Embedded-Probe/wireskein/blob/main/CHANGELOG.md)にあります。

ビルド、試験、リリースの手順は [CONTRIBUTING](https://github.com/Open-Embedded-Probe/wireskein/blob/main/CONTRIBUTING.ja.md) にあります。

## ライセンス

MIT
