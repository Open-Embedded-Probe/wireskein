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
- 証拠がなくアドレスが合うだけの定義は、アドレスごとに 1 つの候補一覧にまとめます。使われたレジスターやコマンドを持つものから順に並べ、識別番号を読んで違うと分かったものは入れません。
- `register_map` は `[[identify]]` で部品を見分けます。`register` と、そこから読める `value` を書きます。比べるのはレジスターの幅全体（`register_bytes`）です。メーカーの番号は別の部品も返すので、部品そのものの番号を書いてください。

型は 5 つと、専用のコードで読む部品が 47 種類あります（次の表）。`register_map`（レジスター表）、`command_table`（コマンド表）、`blocks`（いくつもの区画を持つ部品。後述）、`reading`（測った値だけを返す部品。後述）はこのフォルダに置き、メッセージのフレーム（NMEA、Modbus、SCPI など）は `_engine/analyzers/` にあります。一致の強さは 3 段階です: `identified`（識別子の値や CRC などの検算が一致）、`consistent`（表には合うが、検算するものがない）、`address_only`（主張はせず、候補一覧だけ）。理由は [設計上の決定](../../../../docs/design.ja.md) §3.4 にあります。

| `kind` | バス | 部品 | 読むコード |
|---|---|---|---|
| `hd44780` | I²C | ポート拡張 IC につないだ文字液晶 | `_engine/lcd.py` |
| `oled` | I²C | 小さな OLED | `_engine/oled.py` |
| `ads1115` | I²C | 結果の前に測定範囲を決める変換 IC | `_engine/ads1115.py` |
| `eeprom` | I²C | 24Cxx の仲間のメモリーと、モニターの EDID | `_engine/eeprom.py` |
| `switch` | I²C | バスのチャンネルを切り替えるスイッチ | `_engine/i2cparts.py` |
| `ht16k33` | I²C | LED 数字表示のドライバー | `_engine/i2cparts.py` |
| `tm1637` | I²C | 区切り方は I²C と同じですが、アドレスがなく、各バイトを下位ビットから送る表示器 | `_engine/tm1637.py` |
| `pn532` | I²C | NFC リーダー | `i2cframes.rs` |
| `key_chip` | I²C | 鍵を保管する IC | `i2cframes.rs` |
| `satellites` | I²C | 衛星測位の受信機 | `i2cframes.rs` |
| `onewire_bridge` | I²C | 1-Wire へのブリッジ | `i2cframes.rs` |
| `thermometer_modbus` | I²C | Modbus と同じ形で答える温湿度センサー（AM2320） | `i2cmore.rs` |
| `adc_settings` | I²C | 答えの最後に設定が付く AD 変換 IC（MCP3421〜MCP3428） | `i2cmore.rs` |
| `adc_dac` | I²C | 8 ビットの入力 4 つと出力 1 つ（PCF8591） | `i2cmore.rs` |
| `adc_commands` | I²C | コマンドで選ぶ入力 8 つの AD 変換 IC（ADS7830、ADS7828） | `i2cmore.rs` |
| `dac_four` | I²C | 出力が 4 つの DA 変換 IC（MCP4728） | `i2cmore.rs` |
| `barometer` | I²C | 気圧センサーとその校正値（MS5611、MS5607） | `i2cmore.rs` |
| `radio` | I²C | FM ラジオ（TEA5767） | `i2cmore.rs` |
| `radio_ring` | I²C | レジスターが輪になっている FM ラジオ（Si4703） | `i2cmore.rs` |
| `heat_camera` | I²C | 熱を見るカメラ（MLX90640） | `i2cmore.rs` |
| `audio_nine_bits` | I²C | 9 ビットの設定を書くオーディオ IC（WM8960、WM8978、WM8731） | `i2cmore.rs` |
| `plain_port` | I²C | レジスターのない 8 本の入出力（PCF8574） | `i2cmore.rs` |
| `power_supply` | I²C | PMBus の電源 | `i2csmbus.rs` |
| `monitor` | I²C | モニターの設定（DDC/CI） | `i2csmbus.rs` |
| `motion_hub` | I²C | 独自のメッセージで通信するモーションセンサー（BNO085） | `i2chub.rs` |
| `display` | SPI | 表示器（カラー液晶、OLED、白黒の液晶、電子ペーパー） | `_engine/display.py` |
| `max7219` | SPI | LED の数字表示とドットマトリクスのドライバー（直列接続も可） | `max7219.rs` |
| `led_strip` | SPI | クロック線のある LED テープ（APA102） | `spiframes.rs` |
| `touch` | SPI | タッチパネルの IC（XPT2046） | `spiframes.rs` |
| `spi_ports` | SPI | ポート拡張 IC（MCP23S17） | `spiframes.rs` |
| `digits_keys` | SPI | 3 本の線でつなぐ LED の数字とキー（TM1638） | `spiframes.rs` |
| `nfc_spi` | SPI | NFC リーダー（PN532） | `spiframes.rs` |
| `motor_driver` | SPI | ステッピングモーターのドライバー（TMC2130、TMC5160） | `spiframes.rs` |
| `rtd` | SPI | 白金測温抵抗体の変換 IC（MAX31865） | `spiframes.rs` |
| `ethernet_banks` | SPI | レジスターがバンクに分かれたイーサネット IC（ENC28J60） | `spiframes.rs` |
| `game_pad` | SPI | プレイステーションのコントローラー | `spiframes.rs` |
| `clock_3wire` | SPI | 3 本の線でつなぐメモリー付きの時計（DS1302） | `spichips.rs` |
| `spi_memory` | SPI | EEPROM、FRAM、RAM（25LC256、23LC1024）。書いた値の読み返しから、アドレスの長さを決める | `spichips.rs` |
| `adc_ranges` | SPI | 結果のたびに次のレンジを設定する A/D コンバーター（ADS1118） | `spichips.rs` |
| `dac` | SPI | D/A コンバーター（MCP4921、MCP4922） | `spichips.rs` |
| `adjustable` | SPI | デジタルポテンショメーター（MCP41010） | `spichips.rs` |
| `angle` | SPI | 磁石の角度のセンサー（AS5047、AS5048） | `spichips.rs` |
| `wave_generator` | SPI | 波形の発生器（AD9833） | `spichips.rs` |
| `thermocouple` | SPI | レジスターのある熱電対の変換 IC（MAX31856） | `spimore.rs` |
| `adc_registers` | SPI | レジスターが 4 つの 24 ビット A/D コンバーター（ADS1220） | `spimore.rs` |
| `adc_inputs` | SPI | 入力が 8 つの 24 ビット A/D コンバーター（ADS1256） | `spimore.rs` |
| `clock_spi` | SPI | 時計（DS3234、DS1306） | `spimore.rs` |
| `synthesizer` | SPI | 高周波のシンセサイザー（ADF4351） | `spimore.rs` |
| `avr_programming` | SPI | AVR への書き込み（ISP） | `spimore.rs` |
| `sound_decoder` | SPI | 音声のデコーダー（VS1053） | `spimore.rs` |
| `adjustable_registers` | SPI | レジスターのあるデジタルポテンショメーター（MCP4131、MCP4251） | `spiextra.rs` |
| `sine_generator` | SPI | 正弦波の発生器（AD9850、AD9851） | `spiextra.rs` |
| `led_driver` | SPI | 16 ビット × 12 の LED ドライバー（TLC59711） | `spiextra.rs` |
| `video_text` | SPI | 映像に文字を重ねる IC（MAX7456） | `spiextra.rs` |
| `uwb` | SPI | UWB の無線（DW1000） | `spiextra.rs` |
| `can_fd` | SPI | CAN FD コントローラー（MCP2518FD） | `spiextra.rs` |
| `adc_frames` | SPI | 返事に検査符号の付く 24 ビット A/D コンバーター（ADS131M04） | `spiextra.rs` |
| `adc_body` | SPI | 生体信号用の A/D コンバーター（ADS1299） | `spiextra.rs` |
| `battery_cells` | SPI | 電池のセルの監視 IC（LTC6811） | `spiextra.rs` |
| `stepper_commands` | SPI | コマンドで動かすステッピングモーターのドライバー（L6470） | `spimotor.rs` |
| `gate_driver` | SPI | 三相モーター用のゲートドライバー（DRV8323、DRV8301） | `spimotor.rs` |
| `adc_status` | SPI | 転送のたびに状態を返す A/D コンバーター（MCP3564） | `spimotor.rs` |

`.rs` のファイルで読むものは、Rust のコアだけが読めます（`crates/wireskein-core/src/`）。ここの定義に表はなく、使うかどうかを選ぶためのものです。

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
| `own` | `true` なら、その部品にしかないもの（名前の付いたレジスターにも書ける）。1 つでも書いた表は、そのどれかが出てくるまで名乗らない |

チップの特定には `[[identify_read]]`（`byte`: 読み出しの 1 バイト目、`values`: 返事の `at` バイト目（既定は 1）の値）か、`identify = "jedec"`、`"sfdp"` を書いたコマンドを使います。1 バイト目の取りうる値の 4 分の 1 より多くを占める表は、そうした読み出しでしか識別せず、「consistent」にはしません（どんな SPI の通信にも合ってしまうため）。

SPI の `register_map` は、I²C と同じ `[[identify]]` だけで識別します。1 バイト目の作り方を `[device]` に書きます。

| キー | |
|---|---|
| `read_bit` | 読み出しのとき 1 になるビット。既定は `0x80` |
| `write_bit` | 逆に、書き込みのとき 1 になるビット（SX1276） |
| `burst_bit` | 続けて何バイトも送ることを示すビット（ADXL345 の `0x40`） |
| `shift` | レジスター番号が何ビット上に置かれるか（MFRC522 は 1） |
| `high` | 1 バイト目に入らない、どのレジスター番号にもあるビット（BME280 の `0x80`） |
| `page_register`、`page_bit` | このレジスターのこのビットを 1 にすると、`high` を付けない側のレジスターに切り替わる（BME680 の `0x73`、`0x10`） |
| `skip` | 返事の前にあるバイト数（BMP388 は 1） |

`blocks` は、レジスターやメモリーの区画をいくつも持ち、データの前のヘッダーで区画を選ぶ部品です（W5500）。`[device]` に `header`（ヘッダーのバイト数）を書き、ヘッダーの中のビット（最後に送られるビットが 0）で `address`、`block`（`[上, 下]`）、`write_bit`（書き込みのとき 1）、`clear`（決して 1 にならないビット。16 進）を書きます。

| `[[block]]` のキー | |
|---|---|
| `number`、`every`、`count` | 区画の番号。同じ区画が番号 `every` おきに `count` 個ある |
| `arg` | 繰り返す区画の呼び名（`"socket"`）。メッセージには、この名前で番号が入る |
| `registers` | その区画のレジスターの表（`[[common]]` など。`address`、`name`、`bytes` と、`show`（`"ip"`、`"mac"`、`"number"`）か `names`（値ごとの言葉）） |
| `says` | `registers` の代わりに書く。メモリーの区画と、その呼び名 |

`[[identify]]` には `of`（表の名前）、`address`、`value` を書きます。これが合えば `identified`、合わなくても、すべての転送が表のとおりで、3 種類以上のレジスターが使われていれば `consistent` です。

`reading` は、コマンドのない部品です。どの転送も同じ長さで、1 回が 1 つの測定値になります（熱電対の変換 IC、A/D 変換 IC）。`[device]` に次を書きます。ビットの番号は転送全体で数え、最後に送られるビットが 0 です。

| キー | |
|---|---|
| `length` | 転送のバイト数。8 まで |
| `clear` | 返事のうち、決して 1 にならないビット（16 進） |
| `together` | `[ビット, "マスク"]`。マスクのどれかが 1 のとき、そのときだけ 1 になるビット（異常を示すビット） |
| `sent_mask`、`sent` | 送る側のうち、どの測定でも同じビットと、その値（16 進）。書かなければ、何も送らない部品（線が止まったままか、線がない） |
| `arg` | `{ name = "channel", bits = [14, 12] }`。何を測るかの指定。上のビットから書く |

`[[value]]` には `name`、`bits`、`signed`、`scale`、`digits`、`unit` を、`[[fault]]` には `bit` と、値の代わりに出す `text` を書きます。3 回以上の測定がすべて合い、決まっているはずのビットが合計 16 以上あれば `consistent` になります。`sent_mask` のビットは 1 度だけ、`clear` と `together` のビットは違う返事ごとに数えます。

I²C の `register_map` には、番地と名前のほかに次も書けます。識別番号のない部品は、レジスターの「決まっているはずのビット」で見分けます。違う値ごとに数えて合計 16 以上あり、表にないレジスターが使われていなければ `consistent` です。

| キー | |
|---|---|
| `[[register]]` の `bytes` | 長さ。既定は `register_bytes`。0 なら長さを問わない |
| `[[register]]` の `clear` | 決して 1 にならないビット（16 進）。1 になっていれば別の部品 |
| `[[register]]` の `usual` | ほとんどのプログラムが書く設定の値（16 進。INA219 の `399f`）。番号の分として 8 ビット多く数える |
| `[[register]]` の `count`、`every` | 同じレジスターが、番号 `every` おきに `count` 個ある（PCA9685 の 16 個） |
| `[[identify]]` の `bytes` | 識別番号の長さ。同じレジスターに値をいくつか書くと、どれかに合えばよい |
| `[device]` の `stays` | `true` なら、番号を送らずに続けて読んでも同じレジスター（LM75） |
| `[device]` の `pec` | `true` なら、値の後に SMBus の検算（PEC）が付く（MLX90614）。2 回合えば特定できる |

`like = "i2c/bosch/bme280.toml"` と書くと、WireSkein に入っている定義の表（`identify`、`register`、`value`）をそのまま使います。I²C でも SPI でも使える部品の表を、1 か所にまとめるためです。

I²C の部品が返す値は、`[[value]]` で単位の付いた値にできます。`of`（その値が入るコマンドかレジスター）、`at`（返事の何バイト目から始まるか。CRC のバイトも数えます。既定は 0）、`type`（`u8`、`s8`、`u16`、`s16`、`u16le`、`s16le`、3 バイトの上か下の 20 ビットの `u20`、`u20low`、`u24le`、2 バイトの下 13 ビットを符号付きで読む `s13`、上 13 ビットの `u13hi`、3 バイトを符号付きで読む `s24`、1 バイトの下 7 ビットの `u7`、CRC の付いた 2 つのワードに分かれた浮動小数点の `f32crc`。既定は `u16`）を書くと、`生の値 * scale / per + offset` を `unit` の単位で、小数点以下 `digits` 桁まで出します。`written = true` を付けると、書き込んだ値にも付きます。結果はメッセージの `values` と `text` に入ります（`read measurement: CO2 612 ppm, temperature 21.40 °C, ...`）。CRC が合わない返事には付けません。レジスターの値は、手前からまとめて読んだ中にあっても見つけます。1 つのレジスターが 2 バイトの部品には、`[device]` に `register_bytes = 2` と書きます。書くのは、そのバイトだけで決まる値に限ってください。別の所で設定した測定範囲や補正の係数が要る値は、バイトのまま残します。

時計 IC の時刻は `[clock]` で読みます。`first`（時刻が始まるレジスター）と `order`（`second`、`minute`、`hour`、`weekday`、`day`、`month`、`year` の並び順）を書きます。値は 2 進化 10 進です。そのすべてで終わる読み書きには `read the time: 2026-12-27 15:31:05` のような文と `time` が付きます。どれも時刻として正しければ、その部品は `consistent` になります。`stopped`（`[[レジスター, ビット], ...]`）には、合わせた後に時計が止まっていた（電池がないなど）ことを示すビットを書きます。それが立っているのを読んだ所には `stopped: true` が付きます。

指示するまで測らない部品には `[asleep]` を書きます。`register` は起こすためのレジスターで、その `bits` が `value` の間は眠っています。`first` と `last` は、測った値のある最初と最後のレジスターです。起こす前にそこを 6 バイト以上読み、すべて 0 だったときは `asleep: true` が付きます。

`crc` のある `command_table` では、コマンドに続くバイトも「語と CRC」の組とみなします。そうでないコマンドには、続くバイト数を `args` で書きます（AHT20 の `AC 33 00` なら `args = 2`）。`mask` は、残りのビットが設定の値になっているコマンドに付けます（BH1750 の測定時間）。`again = true` は、一度送れば測り続けるコマンドに付けます。その後はコマンドなしで読むたびに、新しい返事として扱います（BH1750）。
