# デバイスの定義

[English](README.md)

定義は `<プロトコル>/<メーカーまたは分類>/<型番>.toml` に置きます（例: `i2c/sensirion/sht30.toml`、`spi/flash/spi_nor.toml`）。

チップの知識は EmbedBenchDeviceData に置いています（`knowledge/<chip>.yaml`、アドレスは `chips/<chip>.yaml`）。ここにある I²C の定義は、wireskein の `tools/knowledge_decl.py` でそこから生成したものです（どのファイルも先頭の行に、元の DeviceData のコミットを書いてあります）。生成したファイルを直接直すのではなく、知識を直してから生成し直してください: `uv run python tools/knowledge_decl.py --devicedata DIR`（DeviceData のクローン、または `WIRESKEIN_DEVICEDATA`）。`--check` は、ここのファイルと知識のずれを示します（`WIRESKEIN_DEVICEDATA` が設定されていれば `tests/test_knowledge_decl.py` が実行します）。先頭の行に DeviceData のコミットがない定義は、部品のデータシートから手で書いたものです（`spi/flash/spi_nor.toml`、`i2c/bosch/bme280.toml` など）。

- 最上位のフォルダ名はプロトコルで、ファイル内の `device.bus` と一致させます。一致しないと読み込み時にエラーになります。
- 使う定義は、このフォルダからの相対パスのパターンで選びます。`!` で始まるパターンは除外です。
  - CLI: `wireskein analyze CAPTURE --depth device --devices "i2c/**" "!i2c/qst/**"`
  - ヒント: `{"devices": ["i2c/sensirion/**"]}`
  - パターンを指定しなければ、すべて（`**`）を使います。
- 各ファイルは `format = "wireskein-device/1"` で始めます（この行がないファイルは受け付けません）。
- 起動時に読むのは各ファイルの `[device]` の見出しだけです。見出しは `~/.cache/wireskein/device-headers.json`（`XDG_CACHE_HOME` が設定されていればその下）に、ファイルの更新時刻をキーにしてキャッシュします。表の本体は必要になったとき、つまり I²C ならそのアドレスが現れたとき、SPI なら SPI のバスが見つかったときに初めて読みます。定義が数千件あっても、起動と照合を速く保つためです。
- 同じ証拠で識別される定義が複数あるとき（例: SHT30 と SHT31 はコマンドも CRC も同じ）は、`"SHT30 | SHT31"` という 1 件の主張として返します。
- 証拠がなくアドレスが合うだけの定義は、アドレスごとに 1 つの候補一覧にまとめます。使われたレジスタやコマンドを持つものから順に並べ、識別番号を読んで違うと分かったものは入れません。
- `register_map` は `[[identify]]` で部品を見分けます。`register` と、そこから読める `value` を書きます。比べるのはレジスタの幅全体（`register_bytes`）です。メーカーの番号は別の部品も返すので、部品そのものの番号を書いてください。

型は 5 つと、専用のコードで読む部品が 13 種類あります（`kind = "hd44780"`。I²C のポート拡張 IC につないだ文字液晶。`_engine/lcd.py`。`kind = "oled"`。I²C につないだ小さな OLED。`_engine/oled.py`。`kind = "display"`。SPI につないだ表示器（カラー液晶、OLED、白黒の液晶、電子ペーパー）。`_engine/display.py`。`kind = "ads1115"`。結果の前に測定範囲を決める変換 IC。`_engine/ads1115.py`。`kind = "eeprom"`。24Cxx の仲間のメモリと、モニターの EDID。`_engine/eeprom.py`。`kind = "switch"`。バスのチャンネルを切り替えるスイッチと、`kind = "ht16k33"`。LED 数字表示のドライバー。`_engine/i2cparts.py`。`kind = "tm1637"`。区切り方は I²C と同じですが、アドレスがなく、各バイトを下位ビットから送ります。`_engine/tm1637.py`。`kind = "pn532"`、`"key_chip"`、`"satellites"`、`"onewire_bridge"`。NFC リーダー、鍵を保管する IC、衛星測位の受信機、1-Wire へのブリッジ。それぞれ独自のフレームやコマンドで通信します。読めるのは Rust のコアだけです。`crates/wireskein-core/src/i2cframes.rs`。`kind = "max7219"`。SPI につなぐ LED の数字表示とドットマトリクスのドライバー（複数の直列接続も可）。これも Rust のコアだけです。`crates/wireskein-core/src/max7219.rs`。ここの定義は、使うかどうかを選ぶためのものです）。`register_map`（レジスタ表）、`command_table`（コマンド表）、`blocks`（いくつもの区画を持つ部品。後述）、`reading`（測った値だけを返す部品。後述）はこのフォルダに置き、メッセージのフレーム（NMEA、Modbus、SCPI など）は `_engine/analyzers/` にあります。一致の強さは 3 段階です: `identified`（識別子の値や CRC などの検算が一致）、`consistent`（表には合うが、検算するものがない）、`address_only`（主張はせず、候補一覧だけ）。理由は [設計上の決定](../../../../docs/design.ja.md) §3.4 にあります。

### SPI の部品

SPI の `command_table` は、転送を 1 バイト目で読みます。コマンドには `code` と `name` のほかに、次を書けます。

| キー | |
|---|---|
| `mask`、`arg` | `バイト & mask == code` のとき 1 バイト目が一致。残りのビットは `arg` に書いた名前の値として出す（`register` など） |
| `names` | 残りのビットに名前を付ける表（`[[register]]`、`[[strobe]]` など。それぞれ `address` と `name`）。表にない番号は、そのコマンドとは数えない。表の `bytes` は、続くバイト数 |
| `address_bytes`、`dummy_bytes`、`address_names` | 1 バイト目に続くアドレス、意味のないバイト、アドレスに名前を付ける表 |
| `length`、`most`、`response` | 転送のバイト数、その上限、返事のバイト数 |
| `answers` | `true` なら、運ぶ内容は送った側ではなく返事の側にある |
| `says` | 名前の代わりに出す言葉（`"erase 4 KB at"`） |
| `bits` | 状態のバイトの、ビットごとの言葉（`{ 0x01 = "busy" }`） |
| `own` | `true` なら、その部品にしかないもの（名前の付いたレジスタにも書ける）。1 つでも書いた表は、そのどれかが出てくるまで名乗らない |

チップの特定には `[[identify_read]]`（`byte`: 読み出しの 1 バイト目、`values`: 返事の `at` バイト目（既定は 1）の値）か、`identify = "jedec"`、`"sfdp"` を書いたコマンドを使います。1 バイト目の取りうる値の 4 分の 1 より多くを占める表は、そうした読み出しでしか識別せず、「consistent」にはしません（どんな SPI の通信にも合ってしまうため）。

SPI の `register_map` は、I²C と同じ `[[identify]]` だけで識別します。1 バイト目の作り方を `[device]` に書きます。

| キー | |
|---|---|
| `read_bit` | 読み出しのとき 1 になるビット。既定は `0x80` |
| `write_bit` | 逆に、書き込みのとき 1 になるビット（SX1276） |
| `burst_bit` | 続けて何バイトも送ることを示すビット（ADXL345 の `0x40`） |
| `shift` | レジスタ番号が何ビット上に置かれるか（MFRC522 は 1） |
| `high` | 1 バイト目に入らない、どのレジスタ番号にもあるビット（BME280 の `0x80`） |
| `skip` | 返事の前にあるバイト数（BMP388 は 1） |

`blocks` は、レジスタやメモリの区画をいくつも持ち、データの前のヘッダーで区画を選ぶ部品です（W5500）。`[device]` に `header`（ヘッダーのバイト数）を書き、ヘッダーの中のビット（最後に送られるビットが 0）で `address`、`block`（`[上, 下]`）、`write_bit`（書き込みのとき 1）、`clear`（決して 1 にならないビット。16 進）を書きます。

| `[[block]]` のキー | |
|---|---|
| `number`、`every`、`count` | 区画の番号。同じ区画が番号 `every` おきに `count` 個ある |
| `arg` | 繰り返す区画の呼び名（`"socket"`）。メッセージには、この名前で番号が入る |
| `registers` | その区画のレジスタの表（`[[common]]` など。`address`、`name`、`bytes` と、`show`（`"ip"`、`"mac"`、`"number"`）か `names`（値ごとの言葉）） |
| `says` | `registers` の代わりに書く。メモリの区画と、その呼び名 |

`[[identify]]` には `of`（表の名前）、`address`、`value` を書きます。これが合えば `identified`、合わなくても、すべての転送が表のとおりで、3 種類以上のレジスタが使われていれば `consistent` です。

`reading` は、コマンドのない部品です。どの転送も同じ長さで、1 回が 1 つの測定値になります（熱電対の変換 IC、A/D 変換 IC）。`[device]` に次を書きます。ビットの番号は転送全体で数え、最後に送られるビットが 0 です。

| キー | |
|---|---|
| `length` | 転送のバイト数。8 まで |
| `clear` | 返事のうち、決して 1 にならないビット（16 進） |
| `together` | `[ビット, "マスク"]`。マスクのどれかが 1 のとき、そのときだけ 1 になるビット（異常を示すビット） |
| `sent_mask`、`sent` | 送る側のうち、どの測定でも同じビットと、その値（16 進）。書かなければ、何も送らない部品（線が止まったままか、線がない） |
| `arg` | `{ name = "channel", bits = [14, 12] }`。何を測るかの指定。上のビットから書く |

`[[value]]` には `name`、`bits`、`signed`、`scale`、`digits`、`unit` を、`[[fault]]` には `bit` と、値の代わりに出す `text` を書きます。3 回以上の測定がすべて合い、決まっているはずのビットが合計 16 以上あれば `consistent` になります。`sent_mask` のビットは 1 度だけ、`clear` と `together` のビットは違う返事ごとに数えます。

I²C の `register_map` には、番地と名前のほかに次も書けます。識別番号のない部品は、レジスタの「決まっているはずのビット」で見分けます。違う値ごとに数えて合計 16 以上あり、表にないレジスタが使われていなければ `consistent` です。

| キー | |
|---|---|
| `[[register]]` の `bytes` | 長さ。既定は `register_bytes`。0 なら長さを問わない |
| `[[register]]` の `clear` | 決して 1 にならないビット（16 進）。1 になっていれば別の部品 |
| `[[register]]` の `usual` | ほとんどのプログラムが書く設定の値（16 進。INA219 の `399f`）。番号の分として 8 ビット多く数える |
| `[[register]]` の `count`、`every` | 同じレジスタが、番号 `every` おきに `count` 個ある（PCA9685 の 16 個） |
| `[[identify]]` の `bytes` | 識別番号の長さ。同じレジスタに値をいくつか書くと、どれかに合えばよい |
| `[device]` の `stays` | `true` なら、番号を送らずに続けて読んでも同じレジスタ（LM75） |
| `[device]` の `pec` | `true` なら、値の後に SMBus の検算（PEC）が付く（MLX90614）。2 回合えば特定できる |

`like = "i2c/bosch/bme280.toml"` と書くと、WireSkein に入っている定義の表（`identify`、`register`、`value`）をそのまま使います。I²C でも SPI でも使える部品の表を、1 か所にまとめるためです。

I²C の部品が返す値は、`[[value]]` で単位の付いた値にできます。`of`（その値が入るコマンドかレジスタ）、`at`（返事の何バイト目から始まるか。CRC のバイトも数えます。既定は 0）、`type`（`u8`、`s8`、`u16`、`s16`、`u16le`、`s16le`、3 バイトの上か下の 20 ビットの `u20`、`u20low`、`u24le`、2 バイトの下 13 ビットを符号付きで読む `s13`、上 13 ビットの `u13hi`。既定は `u16`）を書くと、`生の値 * scale / per + offset` を `unit` の単位で、小数点以下 `digits` 桁まで出します。`written = true` を付けると、書き込んだ値にも付きます。結果はメッセージの `values` と `text` に入ります（`read measurement: CO2 612 ppm, temperature 21.40 °C, ...`）。CRC が合わない返事には付けません。レジスタの値は、手前からまとめて読んだ中にあっても見つけます。1 つのレジスタが 2 バイトの部品には、`[device]` に `register_bytes = 2` と書きます。書くのは、そのバイトだけで決まる値に限ってください。別の所で設定した測定範囲や補正の係数が要る値は、バイトのまま残します。

時計 IC の時刻は `[clock]` で読みます。`first`（時刻が始まるレジスタ）と `order`（`second`、`minute`、`hour`、`weekday`、`day`、`month`、`year` の並び順）を書きます。値は 2 進化 10 進です。そのすべてで終わる読み書きには `read the time: 2026-12-27 15:31:05` のような文と `time` が付きます。どれも時刻として正しければ、その部品は `consistent` になります。

`crc` のある `command_table` では、コマンドに続くバイトも「語と CRC」の組とみなします。そうでないコマンドには、続くバイト数を `args` で書きます（AHT20 の `AC 33 00` なら `args = 2`）。`mask` は、残りのビットが設定の値になっているコマンドに付けます（BH1750 の測定時間）。`again = true` は、一度送れば測り続けるコマンドに付けます。その後はコマンドなしで読むたびに、新しい返事として扱います（BH1750）。
