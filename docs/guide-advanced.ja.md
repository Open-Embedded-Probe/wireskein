# 上級者向けの手引き: 波形を見ずに取り込み・解析・合否判定を回す

[English](guide-advanced.md)

GUI は入口です。取り込みデータに何が入っているかを見せてくれますし、知らない信号を最初に調べるのも GUI です。しかし、解析がバスを正しく読み、各ステップで信号線がどうなるべきかをチェックに書けたら、日々の作業に波形の画面はもう要りません。コマンドで取り込み、コマンドで解析し、コマンドが OK か NG かを返し、その終了コードで次の動きを決めます。シェルスクリプトでも、pytest でも、CI でも、AI エージェントに任せても同じです。

この手引きは、チュートリアルを終え、この流れを組みたい組み込み開発者・テスト技術者のためのものです。急ぐ人は、まず §2.1 をそのまま動かしてください。どちらのコマンドラインを使うか（§1）、流れの全体（§2）、各段階として取り込み（§3）、解析（§4）、出力の読み方（§5）、合否判定（§6）を説明し、続いて Python（§7）、CI（§8）、流れの例 3 つ（§9）、AI エージェント（§10）、GUI に戻る場面（§11）を扱います。

例はすべて、実機なしでデモデバイス `demo:buses` で動きます。D0 に UART 115200（`Hello, wireskein!`）、D1 SCL / D2 SDA に I2C 100 kHz（0x50 への書き込みと 2 バイトの読み出し）、D3 SCLK / D4 MOSI / D5 MISO / D6 CS に SPI モード 0（フラッシュの JEDEC ID）、D7 に UART 57600（`ok 42`）が出ており、5 ms の場面を繰り返します（[デバイス](devices.ja.md) §2）。実機のプローブでは `--source` と `--channels` だけが変わります。

オプションの完全な一覧は [コマンドラインと Python API](interface.ja.md) にあります。この手引きでは、流れに必要なものを選んで説明します。

## 1. 2 つのコマンドライン

| | `wireskein` | `wireskein-rs` |
| --- | --- | --- |
| 何か | Python パッケージのコマンド（`pip install wireskein`。`python -m wireskein` でも可） | Rust だけで書いた 1 つの実行ファイル。Python は不要（GitHub の各リリースにプラットフォームごとのアーカイブ `wireskein-VERSION-TARGET-portable.tar.gz`、Windows は `.zip`。`wireskein-gui` も同梱） |
| エンジン | wheel に組み込んだ同じ Rust コア（`WIRESKEIN_ENGINE=python` で Python 版） | Rust コア |
| 出力 | 両方にあるサブコマンドでは、標準出力・標準エラー出力・終了コードが同じです（tests/test_rust_cli.py で比べています） | |
| こちらだけ | `gui`（ブラウザで開く Web アプリ）、Python API、oep-client-python 経由の `oep:`（ブローカーなど） | ファイル 1 つで済み、ほかに入れるものがない |

動かす場所で選びます。

- **Python のテストの中**（pytest、自作のスクリプト）なら `wireskein`。どのみち API（§7）が必要で、コマンドも付いてきます。
- **Python のない CI ランナーやベンチ機、シェルスクリプト**なら `wireskein-rs`。ファイルを 1 つ置くだけで、ほかに更新するものがありません。
- 両者は同じファイルを読み書きするので、一方で取り込んだテスト実行をもう一方で検証できます。

```sh
pip install wireskein                 # または uv add wireskein
pip install "wireskein[oep]"          # oep-client-python 付き。それでしか届かない OEP プローブ用
wireskein --version                   # wireskein 0.1.5
wireskein-rs --version                # wireskein-rs 0.1.5
```

以下の例は `wireskein` で書きますが、`wireskein-rs` も同じ引数で動きます。

## 2. 流れの全体

```
capture ──> FILE.wireskein ──> analyze / decode ──> wireskein-analysis/1 (JSON) ──> jq、自分のコード
                       └─────> verify（チェック付き） ──> OK / NG、レポートの JSON、JUnit XML
                                                       └─> 終了コード 0 / 1
```

- **capture** はデバイスから記録を取り込みます。データ欠落があれば失敗（終了コード 1）とし、取れた分は残します。
- **analyze** はバスを自分で見つけてデコードします。**decode** は指定したバスを、指定した役割どおりにデコードします。どちらも JSON の文書を出力します。
- **verify** は取り込みデータを各ステップのあるべき姿（チェック）と比べ、測定値付きで OK か NG かを返します。
- **measure** は記録に保存した測定項目を計算し、リミットを確かめます。

合否はどれで決めるか。テストがピンとそこに流れるべき内容を知っているなら **verify** です。自動解析が何を見つけるかに左右されません。**analyze** は「この線に何が載っているか」を調べるときと、「I2C バスが見つかること」のような関門に使います。

### 2.1 まず 1 周

実機がなくても、デモデバイスで取り込みから判定までを 1 周できます。まず 5 ms を取り込み、何が載っているかを見ます。

```sh
wireskein capture --source 'demo:buses?lines=8' --rate 1M --samples 5k -o boot.wireskein \
    --channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7
wireskein summary boot.wireskein
```

```text
boot.wireskein: 0.005 s at 1 MS/s, 8 channels, complete
spi   likely     clk=SCLK cs=CS miso=MISO mosi=MOSI with SPI NOR flash  1 transfer, 0 errors
i2c   confirmed  scl=SCL sda=SDA  2 transactions, 0 errors
uart  confirmed  data=TX 114948 baud  1 line, 0 errors
uart  likely     data=RX 57732 baud  1 line, 0 errors
quality: the rate is enough for every clock, no noise, no line stopped
```

次に、あるべき姿をチェックに書いて判定します。UART には `Hello, wireskein!` と改行（`\r\n`）が出ることを期待しています（文字でないバイト列なら、`text` の代わりに `"data": "9f0001"` のように 16 進で書きます）。I2C は、0x50（10 進で 80）への 1 バイトの書き込みと、2 バイトの読み出しを期待しています。

```sh
cat > checks.json <<'EOF'
[{"kind": "uart", "pin": "TX", "baud": 115200, "text": "Hello, wireskein!\r\n"},
 {"kind": "i2c", "scl": "SCL", "sda": "SDA",
  "transactions": [{"addr": 80, "rw": "write", "bytes": [0]}, {"addr": 80, "rw": "read", "bytes": [18, 52]}]}]
EOF
wireskein verify boot.wireskein --checks checks.json; echo "exit $?"
```

```text
OK  boot  uart  boot.wireskein  [a bit 8.681 us: 8.68 samples of 1 us]
OK  boot  i2c  boot.wireskein  [SCL's shorter half 5 us: 5 samples of 1 us]  [1 notice]
2 ok, 0 ng, 0 unchecked, 0 measured, 1 notice (1 segments, 1 captures)
exit 0
```

NG がどう見えるかも、先に確かめておきます。`checks.json` の `Hello` を `Jello` に変えて、もう一度 `verify` を動かしてください。

```text
NG  boot  uart  boot.wireskein  data differs from byte 0: want "Jello, wireskein"..., got "Hello, wireskein"...  [a bit 8.681 us: 8.68 samples of 1 us]
OK  boot  i2c  boot.wireskein  [SCL's shorter half 5 us: 5 samples of 1 us]  [1 notice]
1 ok, 1 ng, 0 unchecked, 0 measured, 1 notice (1 segments, 1 captures)
exit 1
```

どこが、どう違うかが行に出て、終了コードは 1 になります。スクリプトも CI も、この終了コードだけを見ていれば止まれます。自分の基板では `--source` と `--channels` を実機のものに変え、チェックを自分の信号に合わせます。

## 3. 取り込み

### 3.1 ソース

`--source KIND:ADDRESS` でデバイスを指定します。

| ソース | デバイス | チャンネル（`--channels NAME=ID`） |
| --- | --- | --- |
| `oep:oep://UNIT_ID`（`?via=usb`、`cdc`、`net`、`tcp:HOST:PORT`、`tty:PATH` も可。シリアルポート、`tcp://HOST:PORT` でも可） | OEP プローブ | プローブのチャンネル名（`GPIO47`）か、ポートの線のラベル（`x035.scl`） |
| `sigrok:DRIVER`（`fx2lafw`、`dreamsourcelab-dslogic` など） | sigrok-cli が扱えるデバイス | sigrok の名前（`D0`、`A0`。アナログのチャンネルは `--channels` に入れても `--analog` でもよい） |
| `saleae:`、`saleae:シリアル番号` | Saleae の Logic 8、Pro 8、Pro 16（自動化サーバーを有効にした Logic 2 を通す）と Logic MSO（画面のない公式サーバーを通す）。[使い方](devices.ja.md#7-saleae公式の自動化サーバー経由) | `D0`〜。`--analog` で `A0`〜 |
| `scope:ホスト`、`scope:usb`、`scope:ホスト?read=held` | LAN か USB につないだオシロスコープ。8 社に対応（[使い方](devices.ja.md#8-lan-や-usb-につないだオシロスコープ)） | `--analog` で `CH1`〜。`D0`〜 |
| `picoscope:`、`picoscope:シリアル番号?A=2` | PicoScope。PicoSDK を通して使う（[使い方](devices.ja.md#9-picoscopepicosdk-を通して)） | `--analog` で `A`〜。MSO では `D0`〜 |
| `digilent:`、`digilent:シリアル番号?CH1=2.5` | Digilent の Analog Discovery、Digital Discovery、ADP。WaveForms を通して使う（[使い方](devices.ja.md#10-digilentwaveforms-を通して)） | `D0`〜。`--analog` で `CH1`〜 |
| `ikalogic:`、`ikalogic:シリアル番号?at=ホスト:ポート` | Ikalogic の SP209、SP259、SP1000G、SQ。ScanaStudio 6 を通して使う（[使い方](devices.ja.md#11-ikalogicscanastudio-を通して)） | `CH1`〜 |
| `ppk2:`、`ppk2:シリアル番号` | Nordic の Power Profiler Kit II。ボードの消費電流を測る（[使い方](devices.ja.md#12-power-profiler-kit-ii)） | `I`（`--analog`）、`D0`〜`D7` |
| `meter:定義@ポート` | シリアルポートのマルチメーター、安定化電源、電子負荷（[使い方](devices.ja.md#13-測定器マルチメーター電源電子負荷)） | `Voltage`、`Current` など（`--analog`） |
| `readings:tcp:ホスト:ポート`、`readings:-` | 自分のプログラムが JSON の行で送る値（[使い方](extending.ja.md#7-自分のプログラムから値を渡す)） | プログラムが知らせた線（`--analog`） |
| `demo:buses`、`demo:counter`（`?lines=8` など） | デモデバイス（実機なし） | `D0` … |
| `demo:analog` | デモデバイスの電圧（実機なし） | `A0` … `A3`（`--analog` で指定） |

デモデバイスは名前だけで取り込めます。`wireskein capture --source demo:buses -o first.wireskein` は、流れている信号の名前（`TX`、`SCL` など）を付けた線を 10 MS/s で 0.1 秒取り、そう決めたことを表示します。`--channels`・`--rate`・`--samples` を書けば、そのとおりに取ります。実機では 3 つとも指定します。

`capture --list` は、いまドライバーから見えるものを 1 行に 1 つ `SOURCE<TAB>LABEL` で出すので、スクリプトからプローブを選べます。

```sh
$ wireskein-rs capture --list --source demo
demo:counter	the demo device (a counter, no hardware)
demo:buses	the demo device (UART, I2C and SPI, no hardware)
demo:analog	the demo device (voltages: UART, I2C and a sine, no hardware)
```

### 3.2 1 回の取り込み

```sh
wireskein capture --source 'demo:buses?lines=8' \
    --channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7 \
    --rate 1M --samples 100k -o buses.wireskein
```

```text
buses.wireskein: 8 logic channels, 100000 ticks at 1 MS/s (0.1 s)
link: opened in 0.00 s, read 100.0 KB in 0.10 s (961.5 KB/s)
```

チャンネルにはターゲットのピン名（`TX`、`SCL`）を付けてください。この後のヒント、スペック、チェック、jq はすべてこの名前を使うので、配線を書くのはここ 1 か所で済みます。

| オプション | 働き |
| --- | --- |
| `--rate`、`--samples` または `--duration T` | 1 秒あたりのサンプル数と、取るサンプル数（`1M`、`100k`）または長さ（`500ms`、`10m`、`1h`）。バスに対してレートが足りないときは、解析がそう伝え、取り込むべきレートを示します（§5.2） |
| `--trigger NAME:rise\|fall\|both\|high\|low`、`--pretrigger N` | デバイス自身のトリガーと、その前に残すサンプル数。電圧のチャンネルでは電圧も書きます（`A:rise:1.5`）。`EXT:rise:1.5` は、デバイスのトリガー専用の入力です（ある機種だけ。[デバイス](devices.ja.md)） |
| `--mode oneshot\|stream\|repeat`、`--segments K` | デバイスのメモリーに 1 回取る、`--duration` の間取りながら送る、`--samples`（または `--duration`）を `K` 回取る（トリガーがあれば、そのたびに 1 回。PicoScope と `demo:analog` では電圧も） |
| `--soft-trigger SPEC --post N\|T` | ストリーミングをホストで判定するトリガー。パターン、幅、段階、UART のバイト、I2C のアドレス、SPI のワード（[上手に取り込むには](capturing.ja.md) §5） |
| `--on-loss stop\|continue` | ストリーミングを最初の欠落で止める（既定）か、最後まで続けるか。どちらでも取り込みは失敗です |
| `--keep all\|losses` | ストリーミングのサンプルを残す（既定）か、届いた量と欠落の集計だけを JSON で残すか（§3.3） |
| `--note TEXT` | ファイルに残すメモ（どのビルドか、どの基板か） |

デコードした値でトリガーを掛けると、必要な時間窓だけを残せます。時間窓はそれぞれ記録の区画になります。

```sh
wireskein capture --source 'demo:buses?lines=8' \
    --channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7 --rate 1M \
    --soft-trigger 'i2c(SCL,SDA)=0x50/r' --pretrigger 200us --post 1ms --segments 3 --duration 5s -o trig.wireskein
```

```text
trig.wireskein: 8 logic channels, 3 parts, 3600 ticks taken at 1 MS/s (0.0036 s)
...
soft trigger: i2c(SCL,SDA)=0x50/r: 3 windows kept, 65536 samples evaluated (13 matches)
```

### 3.3 データ欠落は取り込みの失敗

サンプルを落としたストリーミング（リンクが追いつかなかった）は、取れた分を残し、欠落を標準エラー出力に書き、終了コード 1 で終わります。

```text
$ wireskein capture --source 'demo:?lines=8&drop=3' --channels A=D0 --rate 1M --mode stream --duration 1s \
      --on-loss continue -o lost.wireskein > /dev/null; echo $?
INCOMPLETE: 1 loss, 65536 ticks lost against 983040 taken (6.2 %)
  after part 0: the probe dropped a segment (no room to send) (65536 ticks)
lost.wireskein: kept what was taken; the capture failed
1
```

欠落した所に理由が出ます: `the probe dropped a segment`（プローブに送る余裕がなかった: レートを下げるかチャンネルを減らす）、`the host dropped N bytes`（ホストのディスクの書き込みがストリーミングより遅かった: 受け取りは続け、ディスクが受けきれない分をホストで捨てた。速いディスク、別のドライブへの出力、低いレートで）、`the stream failed: ...`（途中でリンクが切れた: それまでに届いた分を残し、失敗を最後の欠落にする）。出力の横に置くストリーミングのファイルは、何が起きても消します。Ctrl-C はストリーミングを止めて、届いた分を書きます。

データを残さずに、長いストリーミングでデバイスとリンクを確かめるには、`--keep losses` で届いた量と欠落だけを数え、記録の代わりに JSON の集計を書きます（流している間はディスクに何も書きません。[コマンドラインと Python API](interface.ja.md) §3）。

```sh
wireskein capture --source 'demo:?lines=8&drop=3,7' --channels A=D0 --rate 1M --mode stream --duration 1s \
    --on-loss continue --keep losses -o check.json; echo $?
jq -c '.lost[] | {at_tick, ticks, reason}' check.json
```

```text
{"at_tick":196608,"ticks":65536,"reason":"the probe dropped a segment (no room to send)"}
{"at_tick":458752,"ticks":65536,"reason":"the probe dropped a segment (no room to send)"}
```

スクリプトはそこで止まるか、調べるためにファイルを残します。穴のある取り込みデータを、穴のないもののように判定することはありません。後の段階も同じように伝えます。`analyze` と `decode` はそのファイルで終了コード 1 を返し（§5.3）、`verify` は `capture` の NG にします。

長いストリーミングは、ディスクやメモリーが足りなくなる前に自分で止まります。`--duration` に届かなかったときは、これも失敗（終了コード 1）です。長さを決めていなければ、理由を 1 行書いて成功で終わります。

### 3.4 長時間の取り込み

数分のストリーミングは数ギガバイトになります。WireSkein はブロック単位で読み、使うメモリーには上限があります（[長時間の取り込み](long-captures.ja.md)）。

```sh
wireskein survey long.wireskein                       # 全体で各チャンネルがどう動くかを 1 回の読み込みで
wireskein convert long.wireskein part.wireskein --from 0.1 --to 0.5 --pins SCL,SDA   # 必要な所だけ残す
wireskein analyze long.wireskein --split workers=2 --items items.ndjson --out analysis.json
```

`--items` は、デコードした項目を読んだそばから 1 行 1 つの JSON（`{"part", "bus", "layer", ...}`）で書き出すので、スクリプトは文書全体を待たずに長い読み込みを追えます。分けずに読める短い区画も、読み終えた所で項目を書きます（各バスの最終の層、続いて解釈できずに残ったもの）。そのとき文書の `result` は書いた先を示します（`{"items": {"file", "counts"}}`）。

### 3.5 OEP プローブならできること

- **遅い線のサンプルを減らす。** 全部のサンプルが要らない線は、プローブの中で間引けます。その分、速い線にリンクを使えます。ID の後ろに `MODE:D` と書きます。

  | 書き方 | 残るもの |
  | --- | --- |
  | `CLK=6/sample:4` | 4 サンプルごとに 1 つ |
  | `CS=5/any_low:8` | 8 サンプルの中に 0 があれば 0（`any_high` は、1 があれば 1） |
  | `EN=7/change_latch:64` | 64 サンプルごとに、最後のレベルと、変化したかどうか |

  チェックは、間引いても確かなことだけに答えます。たとえばパルスの数は「少なくとも」の数になります。
- **短いパルスを除く。** `--glitch-filter NS` を付けると、どのロジックの線でも、NS ナノ秒より短いパルスをプローブが除きます。使った幅はファイルに残り、それより短いスパイクは判定しません（[取り込みデータを使ったテスト](capture-test-guide.ja.md) §4.11）。
- **電圧も同時に取る。** `--analog VDD=GPIO20` を付けると、ロジックと同時に始まります（`--analog-rate`、`--analog-samples`）。電圧をトリガーにもできます。`--trigger VDD:fall:2.9` は 2.9 V を下向きに横切ったとき、`VDD:low:2.9` は 2.9 V を下回っている間です。
- **メモリーに入る量より多く取る。** `--mode repeat --segments 20` は、`--samples` の取り込みを 20 回行い、1 回ごとに読み出して 1 つのファイルに入れます。`--trigger` を付けると、毎回それぞれのトリガーを待ち、ファイルの中で別の区画になります。
- **つなぎ方。** USB のあるプローブ（ESP32-P4）は `oep:oep://UNIT_ID` で開くのがいちばんです。USB なら毎秒数 MB で読めます。同じプローブのシリアルポートは遅く、負荷が高いと応答を落とすことがあります。シリアルポートだけのプローブでは、通る速度を試して選び、次からはそれを使います。`--fast 0` は起動時の速度のまま、`--fast 921600` はその速度だけを試します。

## 4. 解析

### 4.1 analyze: 線に何が載っているか

```sh
wireskein analyze buses.wireskein --out analysis.json
```

```text
spi(clk=SCLK, cs=CS, miso=MISO, mosi=MOSI) confirmed: 20 frames read, 20 ok, 0 of 20 upper checks failed
i2c(scl=SCL, sda=SDA) confirmed: 40 of 40 frames fit
uart(data=TX) confirmed: 380 of 380 frames fit
uart(data=RX) confirmed: 140 of 140 frames fit
10836 bytes -> analysis.json
```

見つけたバスはそれぞれ**主張**（claim。アプリでは「検出したバス」）になり、`confirmed`（確定）、`likely`（有力）、`ambiguous`（あいまい）の判定を持ちます。根拠が支えるものだけを主張するので、短い転送が 1 回だけの取り込みデータでは何も主張しないことがあります（そのときは `decode`、§4.3）。SPI は、コマンドが 1 つか 2 つだけでも、線に `CLK`、`CS`、`MOSI`、`MISO` のような名前が付いていれば読み、`by name`（線の名前から）と示します。命令が 1 つも流れない JTAG も、`TCK`、`TMS`、`TDI`、`TDO` と名前が付いていれば同じです。

問いに必要な分だけに文書を絞るオプションは次のとおりです。

| オプション | 残すもの |
| --- | --- |
| `--depth transport\|frames\|protocol\|device` | 結果をどの層まで上げるか（既定は `protocol`。UART はテキストの行、`frames` なら tick 付きのバイト） |
| `--mode final\|all\|select`、`--select i2c.transactions uart.lines` | 最終の層（既定）、根拠付きのすべての層、指定した層（`PROTOCOL.LAYER`、ワイルドカード可） |
| `--window 1ms 5ms`、`--part K` | ある区画の、ある時間の範囲の項目だけ |
| `--segment PATH` | マーカーの区間だけ。ターゲットが見出しの行（`# test`、`## step`）を UART に出し、その UART も取り込んでおきます（[マーカー](markers.ja.md)） |
| `--pins A,B` | このチャンネルだけを読む |
| `--threshold NAME=V`、`NAME=LOW,HIGH`、`NAME=off`、`off` | アナログチャンネルを、どの電圧を境にロジックとして読むか。デジタルの信号なら指定は不要（サンプルからしきい値を見つける）。`off` は、そのチャンネル、または指定したもの以外を読まない |

### 4.2 ヒント

ヒントは試す範囲を絞るだけで、読めたものを主張するかは、やはり根拠だけで決まります（[解析結果の形式](analysis-format.ja.md) §4.1）。

```sh
wireskein analyze buses.wireskein --hint uart,i2c                                       # このプロトコルだけ
wireskein analyze buses.wireskein --hint 'uart(RX,57600)'                               # この線のこのバス
wireskein analyze buses.wireskein --hint @hints.json                                    # ファイルから
wireskein analyze buses.wireskein --hint saved                                          # 記録に保存したヒント
```

バスの書き方は `decode` と同じです（§4.3）。ヒントで伝えられるほかのことは JSON で書きます（[解析結果の形式](analysis-format.ja.md) §4.1）。`--hint saved` は記録に保存したヒント（`view/hints.json`）を使います。アプリで与えたヒント（「このバスではない」「1 つのバス」）を、コマンドラインでもそのまま使えます（§11.2）。

ヒントで指定した線は、指定のとおりに読むか、まったく読まないかのどちらかです。そのとおりに読めなかったときは、標準エラー出力の `note:` で知らせます（`no uart read on TX (data, 9600 baud)`）。ヒントを外して解析すると、その線に何が流れているかが分かります。

### 4.3 decode: 指定したバスを読む

配線が分かっているなら、`decode` はスペックに書いたバスを、短い取り込みデータでもそのとおりにデコードし、どれだけ合っているか、何が読めなかったかを返します（[解析結果の形式](analysis-format.ja.md) §1）。

```sh
wireskein decode buses.wireskein --spec 'i2c(SCL,SDA) uart(TX,115200)' --out decoded.json
```

```text
i2c(scl=SCL, sda=SDA) confirmed: 40 frames read, 40 ok; nothing unread
uart(data=TX) confirmed: 380 frames read, 380 ok; nothing unread
13390 bytes -> decoded.json
```

バスは `プロトコル(線,...)` と書きます。線はプロトコルの役割の順に並べるか、上の結果の表示と同じく役割を付けて `spi(clk=SCK,mosi=MOSI,cs=CS,mode=3)` のように書きます。設定は線の後に `設定=値` で続けます。UART のボーレートとフレームの形式は名前なしで書けます（`uart(TX,9600,8e1)`）。この書き方に収まらないもの（デコード全体の設定、コンマを含む線の名前）は、同じスペックを JSON で、オプションに直接かファイルで渡します（`--spec @spec.json`）。

```json
{"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}},
           {"protocol": "uart", "pins": {"data": "TX"}, "params": {"baud": 115200}}]}
```


文書の各バスには `decoded`、`fit`（`score`、`claimed`、`verdict`: analyze なら主張したか）、`result`、`uninterpreted`（動きはあったがデコードできなかった区間）があります。スペックに書いていないのに動いたチャンネルは区画の `undeclared` に並ぶので、信号線の上の何かが黙って抜け落ちることはありません。

指定のとおりに読めないバスには、その線が実際には何として読めるかを添えます（文書では `reads_as`）。2 本の線が逆、ボーレートが違うといった間違いがすぐに分かります。

```text
i2c(scl=SDA, sda=SCL): not read
  its lines read as i2c(scl=SCL, sda=SDA) confirmed
```

アナログチャンネルも、ほかの線と同じように名前で指定できます（`"pins": {"data": "TX V"}`）。サンプルから見つけたしきい値でロジックとして読み、その値を標準エラー出力に知らせます。電圧を自分で決めるときは、スペックに `"thresholds": {"TX V": [0.7, 1.1]}` と書くか、`--threshold "TX V=0.7,1.1"` を付けます。

### 4.4 分割して読む

変化が `max_edges`（1 000 000）より多い区画は、信号線が静かな所で切って 1 片ずつ読みます。`--split off` で丸ごと読み、`--split KEY=VALUE,...` で切り方を決めます（[長時間の取り込み](long-captures.ja.md) §3.1: `max_edges`、`workers`、`watch=A;B`、`cuts=T1;T2` など）。区画の `split` に、どう切ったか、どの片がうまく読めなかったか（`doubtful`）が入ります。

## 5. 出力の読み方

### 5.1 JSON の文書（jq）

`analyze` と `decode` は `wireskein-analysis/1` を標準出力（または `--out FILE`）に書きます。時刻はすべて区画の先頭からの tick 数の整数（1 秒は `capture.tick_hz` tick）、バイト列は小文字の 16 進です。

```sh
# 主張したバス: プロトコル、判定、チャンネル
$ jq -r '.parts[].claims[] | "\(.protocol)\t\(.verdict)\t\(.roles|tostring)"' analysis.json
spi	confirmed	{"clk":"SCLK","cs":"CS","miso":"MISO","mosi":"MOSI"}
i2c	confirmed	{"scl":"SCL","sda":"SDA"}
uart	confirmed	{"data":"TX"}
uart	confirmed	{"data":"RX"}

# TX の UART が出した内容（行ごと）
$ jq -r '.parts[].claims[] | select(.protocol=="uart" and .roles.data=="TX") | .result.lines[]' analysis.json | sort | uniq -c
     20 Hello, wireskein!

# I2C のトランザクション
$ jq -c '.parts[].claims[] | select(.protocol=="i2c") | .result.transactions[0:2][] | {s, addr, rw, bytes, acks}' analysis.json
{"s":2010,"addr":80,"rw":"write","bytes":"00","acks":[true]}
{"s":2200,"addr":80,"rw":"read","bytes":"1234","acks":[true,false]}

# 関門: I2C バスが確定でなければ終了コード 1
$ jq -e '[.parts[].claims[] | select(.protocol=="i2c" and .verdict=="confirmed")] | length > 0' analysis.json
true

# decode: 指定した各バスがデコードできたか、どれだけ合っているか
$ jq -c '.parts[].buses[] | {protocol, decoded, fit, unread: (.uninterpreted|length)}' decoded.json
{"protocol":"i2c","decoded":true,"fit":{"score":1.0,"claimed":true,"verdict":"confirmed"},"unread":0}
{"protocol":"uart","decoded":true,"fit":{"score":1.0,"claimed":true,"verdict":"confirmed"},"unread":0}
```

各層のキーは [解析結果の形式](analysis-format.ja.md) §3 と [analysis-format.fields.json](analysis-format.fields.json) にあります。人向けの行ではなく、キーを読んでください。文書には版（`format`）がありますが、人向けの行にはありません。

### 5.2 標準エラー出力の要約行

`analyze` と `decode` は、バスごとにどう読めたかを判定と一緒に 1 行で書きます（取り込みデータに区画が複数あるときと、分割して読んだときは、先頭に `part K: ` が付きます。`--window` では時間窓の中の数を先に、続けて `over the part:` で区画全体の数を書きます）。

```text
rvswd(clk=SWCLK, dio=SWDIO) confirmed: 1736 frames read, 1323 ok, 404 unanswered, 33 with a lost clock restored
  speed: 1110 frames at a clock too fast for 50 MS/s (period 100 ns, high 20 ns, low 80 ns): ...
         capture at 250 MS/s at least, 500 MS/s best
  noise: 1.8% of the clock's changes are glitches, 3.6% of SWDIO's are ringing (...)
```

`speed:` は、もっと速く（示したレート以上で）取り込むこと、`noise:` は配線を見直すことを意味します（[上手に取り込むには](capturing.ja.md) §1）。同じ内容は文書にも入っており（各バスの `reading`、`clock_speeds`、`undersampled`）、プログラムが読むのはこちらです。要約行は、CI のログを読む人のためのものです。

### 5.3 終了コード

| コード | 場合 |
| --- | --- |
| 0 | 完了。`verify` では不合格の結果がないとき、`measure` ではすべてのリミットを満たしたとき |
| 1 | 失敗。エラーは標準エラー出力に `PROG CMD: MESSAGE` の形で出ます。`verify` で `ng`（`--allow-unchecked` なしなら `unchecked` も）があるとき、`measure` でリミットを外れたとき、`capture` でデータ欠落があったとき、`analyze` / `decode` でデータ欠落のある取り込みデータを読んだとき、`analyze` の `--require` を満たさないとき（どの場合も文書は書きます） |
| 2 | 使い方の誤り。知らないオプション、引数の不足など（`PROG CMD: error: MESSAGE`） |

そのため、シェルスクリプトの `set -e` や Python の `check=True` で最初の失敗で流れを止められ、それまでに書いたファイルは調べるために残ります。

## 6. 合否判定

### 6.1 テスト実行と verify

**テスト実行**はディレクトリです。`run.json`（見出し、取り込みデータ、各ステップのあるべき姿）と取り込みデータ `c0001.wireskein`、… が入ります（[テスト実行の形式](run-format.ja.md)）。Python の `wireskein.runlog.Recorder` がこれを書き（§7）、`verify` が検証します。

```sh
wireskein verify run1 --json run1/report.json --junit run1/report.xml
```

```text
OK  test_buses/boot  uart  c0001.wireskein  [a bit 8.681 us: 8.68 samples of 1 us]
OK  test_buses/boot  i2c  c0001.wireskein  [SCL's shorter half 5 us: 5 samples of 1 us]  [1 notice]
OK  test_buses/boot  spi  c0001.wireskein  [SCK's shorter half 10 us: 10 samples of 1 us]
OK  test_buses/boot  only_moving  c0001.wireskein
4 ok, 0 ng, 0 unchecked, 0 measured, 1 notice (2 segments, 1 captures)
```

結果は `ok`、`ng`、`unchecked`（チェックできなかった。ピンを取り込んでいないなど。既定で不合格、`--allow-unchecked` で通す）、`measured`（測定だけを頼んだもの。不合格にならない）のどれかです。NG は理由を測定値付きで示します。

```text
NG  test_buses/boot  i2c  c0001.wireskein  transactions differ: 1 expected, 8 decoded; #1 extra Sr 0x50 read [12 34:NACK] P  ...
```

`-v` は各結果の下に通知を並べます。`--mark` は通知と各区間の合否を取り込みデータのファイルに書き込むので、GUI はファイルだけで時間軸に OK / NG を表示できます。`--suite NAME` で JUnit のテストスイート名を付けます（既定は `wireskein verify` とテスト実行自身の名前で `wireskein verify run1`。渡したときのパスではありません）。`--quiet`（`-q`）は OK 以外の結果と要約の行だけを出します。

チェック（`uart`、`i2c`、`spi`、`square`、`level`、`voltage`、`pulses`、`can` など）と、取り込みの時間窓・許容幅の決め方は [取り込みデータを使ったテスト](capture-test-guide.ja.md) §3〜§5 にあります。

### 6.2 スクリプトからレポートを読む

```sh
$ jq -c .summary run1/report.json
{"ok":4,"ng":0,"unchecked":0,"measured":0,"notices":1,"segments":2,"captures":1}
$ jq -r '.results[] | select(.status!="ok") | [.path, .check, .status, .reason] | @tsv' run1/report.json
$ jq -c '.results[] | select(.check=="uart") | .measured | {baud, baud_error, chars, frame_errors}' run1/report.json
{"baud":115034.3571487706,"baud_error":-0.001437871972477467,"chars":19,"frame_errors":0}
```

測定値は OK の結果にも入っているので、ビルドごとのボーレート誤差の推移なども jq ですぐに取れます。

### 6.3 1 つの取り込みデータをファイルのチェックで判定する

テストの枠組みがなくても、シェルスクリプトで 1 つの取り込みデータをチェックの一覧と照らし合わせて判定できます。

```json
[{"kind": "uart", "pin": "TX", "baud": 115200, "text": "Hello, wireskein!\r\n"},
 {"kind": "i2c", "scl": "SCL", "sda": "SDA",
  "transactions": [{"addr": 80, "rw": "write", "bytes": [0]}, {"addr": 80, "rw": "read", "bytes": [18, 52]}]}]
```

```sh
wireskein capture --source 'demo:buses?lines=8' --channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7 \
    --rate 1M --samples 5k -o boot.wireskein
wireskein verify boot.wireskein --checks checks.json --junit boot.xml
```

```text
OK  boot  uart  boot.wireskein  [a bit 8.681 us: 8.68 samples of 1 us]
OK  boot  i2c  boot.wireskein  [SCL's shorter half 5 us: 5 samples of 1 us]  [1 notice]
2 ok, 0 ng, 0 unchecked, 0 measured, 1 notice (1 segments, 1 captures)
```

チェックはテスト実行の形式（§2.3）のものです。Python の組み立て関数が作るオブジェクトと同じで、省いたキーは組み立て関数の既定値になります。取り込みデータはファイル名の区間（`boot`）1 つとして扱います。`.sr`、VCD、CSV など、`analyze` が読めるファイルならどれでも判定できます。区画が複数ある取り込みデータ（ソフトウェアトリガーの時間窓など）では区画ごとに一覧と照らし合わせ、結果にその区画を示します（`boot.wireskein#part0`、`boot.wireskein#part1`、…）。出力、`--json`、`--junit`、`-v`、`--allow-unchecked`、終了コードは `verify RUN_DIR` と同じです。

ステップのチェックは Python で書いて、一度 JSON に出すと楽です。

```sh
python -c 'import json; from wireskein.runlog import uart; print(json.dumps([uart("TX", 115200)]))'
```

ステップが複数あるなら、やはりテスト実行のディレクトリにします。どの取り込みデータがどのステップのものか、送ったコマンドと返答が残るからです。

### 6.4 measure: 測定とリミット

`measure` に記録を渡すと、線ごとのパルスの値を 1 行ずつ表示します。電圧で取り込んだ線は、電圧の値も表示します。クロックが狙った速度で動いているか、いちばん細いパルスはどのくらいの幅かを、手早く確かめられます。`--from` と `--to` で、調べる時間を絞れます。

```text
$ wireskein measure first.wireskein
part 0, 0 s .. 100.0000 ms
      Edges    Frequency  Period mean  Duty mean  High width min  High width max  Low width min  Low width max
TX     2480  12.8253 kHz   77.9709 µs    50.50 %       8.6000 µs       3.3594 ms      8.6000 µs     52.1000 µs
SCL    1880   9.8366 kHz  101.6613 µs    51.01 %       5.0000 µs       4.5350 ms      5.0000 µs      5.0000 µs
SDA     480   2.5035 kHz  399.4351 µs    42.77 %       5.0000 µs       4.5275 ms      5.0000 µs    150.0000 µs
SCLK   1280   6.6827 kHz  149.6401 µs    48.52 %      10.0000 µs      10.0000 µs     10.0000 µs      4.3700 ms
MOSI     80   410.267 Hz    2.4374 ms    18.08 %      20.0000 µs     100.0000 µs     40.0000 µs      4.8400 ms
MISO    160   826.879 Hz    1.2094 ms    46.21 %      20.0000 µs     220.0000 µs     20.0000 µs      4.4200 ms
CS       40   200.000 Hz    5.0000 ms    86.80 %       4.3400 ms       4.3400 ms    660.0000 µs    660.0000 µs
RX      840   4.3564 kHz  229.5477 µs    47.75 %      17.3000 µs       3.8021 ms     17.3000 µs    104.2000 µs
(no items of its own kept in the recording: add them in the app, or give --setup FILE.json or --measures FILE.py)
```

GUI の測定テーブルには、「この線の周波数」のような独自の測定項目を足し、リミット（許す範囲）を付けることもできます。項目とリミットは記録に保存されます（`view/measures.json`）。そのような記録を渡すと、`measure` は線ごとの行の代わりにその項目をアプリと同じ方法で計算し、リミットを確かめます。次の記録では、`cs_rate` が CS の周波数で、190〜210 Hz に収まる必要があります。

```text
$ wireskein measure m.wireskein
part 0, 0 s .. 100.0000 ms
cs_rate  200.000 Hz  limit 190.000 Hz .. 210.000 Hz: pass
$ wireskein measure m.wireskein --from 0 --to 0.0026; echo $?
part 0, 0 s .. 2.6000 ms
cs_rate  0.000 Hz  limit 190.000 Hz .. 210.000 Hz: FAIL 1/1
wireskein measure: limits failed: cs_rate 1/1
1
```

よい取り込みデータで一度 GUI で項目を設定したら、あとは新しい取り込みデータをファイルの設定（同じ `wireskein-view-measures/1` のオブジェクト、[ファイル形式](wireskein-format.ja.md) §5.7）で `--setup` を付けて測ります。設定は記録ごとではなく、リポジトリに置くことになります。

```sh
unzip -p good.wireskein view/measures.json > measures.json      # 一度だけ。GUI で設定した記録から
wireskein measure new.wireskein --setup measures.json --json    # 新しい取り込みデータごとに。--save で記録にも書き込む
```

テスト実行に対しては、`measure RUN_DIR` が区間ごとにその取り込みデータを計算します（一部だけなら `--section GLOB`）。JSON は `wireskein-measures/1`（`--json`）です。項目は `items` に入ります。項目のない記録では、線ごとの値が `lines` に、秒と Hz で入ります。

```sh
wireskein measure first.wireskein --json | jq '.lines[] | select(.name == "SCL") | .values.low.min'   # 5e-06
```

### 6.5 解析を関門にする

「正しいか」ではなく「バスがあるか」を問うなら、`analyze --require` で解析そのものを関門にできます。

```sh
wireskein analyze boot.wireskein --hint uart,i2c --require 'i2c(SCL,SDA)' --require uart --out analysis.json
```

`--require PROTOCOL[(LINE,...)]` はそれぞれ、読んだすべての区画で、そのプロトコルの確定（`confirmed`）か有力（`likely`）の主張（チャンネルを書いたときはそのチャンネルで）によって満たされなければなりません。満たされないものは標準エラー出力に書き（`wireskein analyze: required bus not found: i2c(scl=SCL, sda=SDA) in part 0`）、終了コードは 1 です。文書はそれでも書きます。もっと細かい条件は文書を jq で（§5.1）、またはチェックで（§6.3）。

## 7. 自分の Python テストに組み込む

ここまでのことは、すべて Python からも呼べます。公開モジュールは [コマンドラインと Python API](interface.ja.md) §5 のとおりです。

```python
import sys
from wireskein import sources
from wireskein.runlog import Recorder, i2c, spi, uart, only_moving

CHANNELS = [("TX", "D0"), ("SCL", "D1"), ("SDA", "D2"), ("SCLK", "D3"),
            ("MOSI", "D4"), ("MISO", "D5"), ("CS", "D6"), ("RX", "D7")]

rec = Recorder("run1", target="demo")
with rec.section(1, "test_buses"):
    with rec.section(2, "boot", expect=[
        uart("TX", 115200, text="Hello, wireskein!\r\n"),
        i2c("SCL", "SDA", [{"addr": 0x50, "rw": "write", "bytes": [0x00]},
                           {"addr": 0x50, "rw": "read", "bytes": [0x12, 0x34]}]),
        spi("SCLK", "MOSI", "MISO", "CS", mode=0, mosi_bytes="9f000000", miso_bytes="ffef4018"),
        only_moving([name for name, _ in CHANNELS]),
    ]):
        rec.command("reset")                                  # ホストが送ったもの
        req = sources.Request(CHANNELS, rate_hz=1_000_000, samples=5_000)
        rec.capture_from("demo:buses?lines=8", req)           # c0001.wireskein としてテスト実行に取り込む
rec.close()
```

`Recorder.capture_from(source, request)` は、アームした時刻を取り、`wireskein.sources` で取り込み、その取り込みデータ（すべての区画と、欠落したもの）をテスト実行の次のファイルとして保存します。取り込み済みの取り込みデータがあるなら、アーム前に `t = rec.armed()`、その後で `rec.add(t, path_or_capture)` を呼びます。プローブの生のサンプルなら `rec.capture(t, rate, interleaved=data, names=[...])` です（[ガイド](capture-test-guide.ja.md) §2）。

続けて同じスクリプトで次のようにします。

```python
from wireskein.verify import verify, failed, summary_line, junit
from wireskein.decode import analyze_file, decode_file

report = verify("run1")                     # dict: 測定値付きの結果、集計
print(summary_line(report))                 # 4 ok, 0 ng, 0 unchecked, 0 measured, 1 notice (2 segments, 1 captures)
if failed(report):                          # 既定は allow_unchecked=False。コマンドと同じ
    sys.exit(1)

doc = analyze_file("run1/c0001.wireskein", {"protocols": ["uart"]})
for claim in doc["parts"][0]["claims"]:
    print(claim["protocol"], claim["verdict"], claim["roles"], claim["result"].get("lines", [])[:1])
# uart confirmed {'data': 'TX'} ['Hello, wireskein!']
# uart likely {'data': 'RX'} ['ok 42']      （5 ms に 1 行だけなので、確定にはならない）

doc = decode_file("run1/c0001.wireskein", {"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}}]})
```

チェックにない合否は、区間の解析に対する自分のコードで決めます。`wireskein.verify.sections(run)` が各区間を、その区間に切った取り込みデータ付きで返し、`rec.result(path, name, status, measured=...)` で自分の合否をチェックと並べて記録します（[独自の解析を追加する](extending.ja.md) §1）。

## 8. CI

### 8.1 pytest

[pytest-embedded-wireskein](https://github.com/Open-Embedded-Probe/pytest-embedded-wireskein) は、各テストにレコーダー `ws_run` を渡し、テスト本体が終わるとテスト実行を検証します。チェックが不合格ならテストは失敗し（ERROR ではなく FAILED）、NG の行がレポートに入ります。

```python
from wireskein.runlog import uart

def test_boot_banner(dut, ws_run, probe):          # probe: アナライザーを動かす自分のフィクスチャ
    with ws_run.section(1, "boot", expect=[uart("TX", 115200, text="Hello, wireskein!\r\n")]):
        dut.write("RESET")
        t = ws_run.armed()
        data, rate = probe.capture()
        ws_run.capture(t, rate, interleaved=data, names=["TX", "RX"])
```

```text
FAILED test_boot.py::test_boot_banner - wireskein: 1 NG (0 ok, 1 ng, 0 unchecked, 0 measured (1 segments, 1 captures))
```

各テストのテスト実行は、pytest-embedded の `dut.log` の隣（`<root-logdir>/pytest-embedded/<time>/<test>/wireskein/`: `run.json`、取り込みデータ、`report.json`、`report.junit`）に書かれます。`--wireskein-verify=report` は報告だけ、`--wireskein-unchecked=pass` は unchecked を通します。

### 8.2 JUnit XML

- `pytest --junitxml=results.xml`: pytest のテスト 1 つが 1 テストケース。wireskein の NG 行がその失敗に入ります。
- `wireskein verify RUN --junit FILE`: チェック 1 つが 1 テストケース（`classname` は区間、`name` はチェックと取り込みデータ）。`ng` は失敗、`unchecked` も失敗（`--allow-unchecked` ならスキップ）、`measured` は合格で、測定値が system-out に入ります。

どちらも、どの CI のテストレポートでも読めます。

### 8.3 GitHub Actions

実機のテストは、プローブとターゲットを配線したセルフホストランナーで動かします。取り込み済みのファイルの解析は、どこでも動きます。

```yaml
name: HIL

on:
  push:
    branches: [main]
  schedule:
    - cron: "0 18 * * *"          # 夜間

jobs:
  hil:
    runs-on: [self-hosted, probe]  # プローブとターゲットのあるベンチ機
    steps:
      - uses: actions/checkout@v7

      - uses: actions/setup-python@v7
        with:
          python-version: "3.13"

      - name: Install
        run: pip install pytest-embedded-wireskein "wireskein[oep]"

      - name: Build and flash the firmware
        run: make flash                     # 自分のビルドと書き込み

      - name: Tests on the hardware
        run: pytest tests/hil --junitxml=results.xml --root-logdir=hil-logs

      - name: Keep the runs of the tests that failed
        if: failure()
        uses: actions/upload-artifact@v7
        with:
          name: hil-runs
          path: hil-logs/
          retention-days: 30

      - name: Keep the test report
        if: always()
        uses: actions/upload-artifact@v7
        with:
          name: junit
          path: results.xml
```

### 8.4 NG を残す

NG の価値は、後から調べられるかどうかで決まります。レポートだけでなく、テスト実行のディレクトリを丸ごと残してください。

- 取り込みデータが証拠です。`wireskein gui RUN_DIR`（または `wireskein-gui RUN_DIR`）はテスト実行を開き、区間を時間軸の帯として、それぞれに OK / NG を表示し、NG から NG へ移れます。
- 先に `verify --mark` で合否と通知を取り込みデータのファイルに書いておけば、テスト実行から 1 つの `.wireskein` を取り出しても表示されます。
- `wireskein note FILE TEXT` や `wireskein attach FILE NAME SRC` で、ビルドの ID、コミット、ファームウェアのマップファイルをサンプルの隣に置けます。次の人、あるいは次の AI が、どういう経緯で取ったかを追えます。
- 新しい版の WireSkein のほうが同じ取り込みデータをうまく読めることがあります。取り込みデータを残し、解析は作り直してください。

## 9. 流れの例

### 9.1 書き込み、取り込み、デコード、判定（シェルスクリプト）

ベンチ機に Python はなく、`wireskein-rs` とファームウェアの書き込みツールだけがある場合です。

```sh
#!/bin/sh
set -e                                             # 最初の失敗で止める。どの段階も失敗すると 1 を返す
out=out/$(date +%Y%m%d-%H%M%S); mkdir -p "$out"

make flash                                         # 自分のビルドと書き込み

# プローブのピンにターゲットの名前を付ける。実機なら --source oep:oep://UNIT_ID --channels TX=GPIO30,...
wireskein-rs capture --source 'demo:buses?lines=8' \
    --channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7 \
    --rate 1M --samples 5k --note "build $(git rev-parse --short HEAD)" -o "$out/boot.wireskein"

wireskein-rs verify "$out/boot.wireskein" --checks checks.json --json "$out/report.json" --junit "$out/report.xml"
wireskein-rs decode "$out/boot.wireskein" --spec @spec.json --out "$out/decoded.json"

# 起動時にターゲットが出した行をログに
jq -r '.parts[].buses[] | select(.protocol=="uart") | .result.lines[]' "$out/decoded.json"
```

失敗しても `$out` には取れたもの、つまり取り込みデータと、理由を書いたレポートが残ります。

### 9.2 push のたびに pytest のテスト群

§8.1 と §8.3 のとおりです。各テストがステップと取り込みデータを記録し、プラグインが本体の後で検証し、JUnit は CI のレポートへ、失敗したテストのテスト実行はアーティファクトとして残ります。手元では同じテスト群を `pytest tests/hil -k boot` で動かせます。

### 9.3 記録した取り込みデータの夜間回帰

リポジトリに置いた取り込みデータ（実機のバスの集まり。それぞれデコードに使ったスペック付き）を毎晩デコードし直し、保存してある結果と比べます。

```sh
#!/bin/sh
set -e
for cap in corpus/*.wireskein; do
    name=${cap%.wireskein}
    wireskein-rs decode "$cap" --spec @"$name.spec.json" --out "$name.now.json"
    # 版や処理時間を除いた、大事な所だけ
    jq -S '[.parts[].buses[] | {protocol, decoded, verdict: .fit.verdict, result}]' "$name.now.json" > "$name.now.cmp"
    diff -u "$name.cmp" "$name.now.cmp" || { echo "changed: $cap"; status=1; }
done
exit ${status:-0}
```

記録したテスト実行も同じです。以前のリリースで残したテスト実行に `wireskein verify` を掛ければ、新しい WireSkein や新しい許容幅で合否が変わるかが分かります。

### 9.4 シミュレーターの波形を判定する

HDL のシミュレーター（Icarus Verilog、Verilator など）が書く VCD も、そのまま読めます。回路ができる前のシミュレーションと、できた後の実機の取り込みを、同じ `checks.json` で判定できます。

まず、テストベンチで波形を VCD に書き出します。

```verilog
initial begin
    $dumpfile("sim.vcd");
    $dumpvars(1, tb);                  // tb の直下の信号だけ
end
```

```sh
iverilog -o tb.vvp tb.v uart_tx.v && vvp tb.vvp                                # 自分のビルド
wireskein-rs summary sim.vcd                                                   # 見えている線とバス
wireskein-rs verify sim.vcd --checks checks.json --junit sim.xml               # チェックは §6.3 と同じ
```

- **線の名前**は、Verilog の信号の名前（`tx` など）です。`checks.json` の `pin` もこの名前にします。`$dumpvars(0, tb)` で下の階層まで書き出すと、同じ名前の信号には `dut.tx` のように階層が付きます。`summary` で確かめてください。
- **時刻**は、サンプルではなく正確な値として読みます。レートの心配は要りません。
- **ビットレート**は、シミュレーションの時刻で実際に流れている速さを書きます。シミュレーションを短くするために速くしているなら、その速さです。
- 合否を波形の上に残したいときは、`wireskein-rs convert sim.vcd sim.wireskein` で変換してから、`verify` に `--mark` を付けます。VCD には書き込めません。

## 10. AI エージェントに使わせる

AI エージェントは、人がコマンドラインでするのと同じように流れを回します。`analyze`、`decode`、`verify` を動かし、JSON を読み、次の手を決めます。渡すものは次のとおりです。

- **コマンドと文書。** `analyze --select` / `--window` / `--segment` / `--depth` で、問いに必要な分だけを渡せます。レポートには測定値と理由が入っています。チャンネル名と、どの取り込みデータにどのスペックやチェックが対応するかを伝えてください。
- **MCP サーバー。** `wireskein mcp`（`wireskein-rs mcp` も同じサーバー）は標準入出力で MCP を提供します。アプリなしで使える、ファイルを読むツール（`summarize_file`、`analyze_file`、`decode_file`、`read_items`、`survey_file`、`verify_run`、`measure_file`）と取り込むツール（`list_devices`、`capture`）、デスクトップアプリを読んで操作する `gui_` のツールがあります（[コマンドラインと Python API](interface.ja.md) §7.2）。一度登録すれば使えます。

  ```sh
  claude mcp add wireskein -- wireskein mcp
  ```

  または `mcpServers` の設定（プロジェクトの `.mcp.json`、Claude Desktop の `claude_desktop_config.json`）に書きます。

  ```json
  {"mcpServers": {"wireskein": {"command": "wireskein", "args": ["mcp"]}}}
  ```

  `wireskein` が仮想環境にあるときは、`command` にフルパスを書きます。Python がなければ、`wireskein-rs` のパスを書きます（デスクトップアプリの配布物にも入っています）。
- **デスクトップアプリを横から一緒に見る。** `wireskein-gui --listen`（または「設定」→「連携」）で、アプリのローカル API を 127.0.0.1 で提供します。トークンは本人しか読めないファイルに書かれます（[コマンドラインと Python API](interface.ja.md) §7.1）。エージェントは、あなたが見ているタブ、その主張（検出したバス）や測定値を読み、見つけた所にマーカーを付け、スクリーンショットを撮れます。Python の `wireskein.gui_remote` も同じ API を使います。

取り込みはハードウェアを動かします。MCP サーバーの `capture` は、エージェントが `source` に指定した機材だけを使い、`overwrite` を付けないかぎり新しいファイルにだけ書きます。実行してよいかは、エージェントのクライアントの権限の設定で決めてください（毎回確かめる、許可する、使わせない）。決まった手順の取り込みは、自分のスクリプトにしておき、エージェントにはそのスクリプトを動かさせると、毎回同じ条件で取れます。エージェントが文書を無駄なく読む方法（どの層、どの時間窓を取り、どう掘り下げるか）は [AI エージェント向けのガイド](ai-guide.ja.md) にあります。

## 11. GUI を開く場面

### 11.1 GUI が向いていること

- **初めての信号。** どのチャンネルが動いているか、どのくらいの速さか、解析がそれを何と見たか。クリックでヒントを与える（「これではない」「これは 1 つのバス」）。
- **別のマシンにある記録。** `wireskein gui runs/` は、フォルダの中の記録とテスト実行をブラウザに出します。そのマシンの中からしかつながらず、合い言葉（トークン）付きの URL を表示します。ほかのマシンから見るには、ポートを転送して（`ssh -L PORT:127.0.0.1:PORT bench`）、表示された URL を開きます。
- **NG の調査。** テスト実行を開き（`wireskein gui RUN_DIR`）、NG へ移り、チェックが測ったエッジを見て、よい取り込みデータを隣に開いて比べる。
- **設定作り。** 測定項目とリミット、「ここで書く」でのプロトコル表・デバイス定義の作成と試し、ストリーミングでのトリガーの試し。

設定が固まったらファイルに移し、テスト実行に GUI は要りません。

### 11.2 GUI からコマンドへ

| GUI でしたこと | コマンドラインでは |
| --- | --- |
| 解析に与えたヒント（`view/hints.json` に保存） | `analyze FILE --hint saved`。どの取り込みデータにも使うなら `unzip -p FILE view/hints.json \| jq .hints > hints.json` として `--hint @hints.json` |
| 測定項目とリミット（`view/measures.json` に保存） | `unzip -p FILE view/measures.json > measures.json` のあと `measure NEW --setup measures.json` |
| 取り込みパネルでの取り込みの設定 | パネルからエクスポートしたプリセットのファイルで `capture --preset FILE [--preset-name NAME]`（`--source` がなければプリセットのデバイス。測るものと合否の条件も記録に入って合否を判定し、外れると終了コード 1）、または同じオプションで `capture` |
| プロトコル表、デバイス定義、マーカー書式（「ここで書く」） | 「ディレクトリに保存…」のあと `wireskein --definitions DIR analyze ...`（[独自の解析を追加する](extending.ja.md) §2） |
| 「解析結果をエクスポート（JSON）」 | `analyze FILE --mode all --out analysis.json`。同じ文書です（アプリが読むとおりのすべての層） |
| ストリーミングのソフトウェアトリガー | `capture --soft-trigger SPEC`（§3.2） |

## 12. さらに読むもの

| 知りたいこと | 文書 |
| --- | --- |
| すべてのサブコマンド、オプション、終了コード、環境変数 | [コマンドラインと Python API](interface.ja.md) |
| すべてのチェック、取り込みの時間窓、許容幅 | [取り込みデータを使ったテスト](capture-test-guide.ja.md) |
| `run.json` とレポート | [テスト実行の形式](run-format.ja.md) |
| 解析結果の文書 | [解析結果の形式](analysis-format.ja.md) |
| 十分な速さできれいに取り込む | [上手に取り込むには](capturing.ja.md) |
| ギガバイト級の取り込みデータ | [長時間の取り込み](long-captures.ja.md) |
| 独自のプロトコル、デバイス定義、マーカー書式 | [独自の解析を追加する](extending.ja.md) |
| デバイスとドライバー | [取り込みデバイスの追加](devices.ja.md) |
