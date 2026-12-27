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

型は 3 つと、専用のコードで読む部品が 5 種類あります（`kind = "hd44780"`。I²C のポート拡張 IC につないだ文字液晶。`_engine/lcd.py`。`kind = "oled"`。I²C につないだ小さな OLED。`_engine/oled.py`。`kind = "display"`。SPI につないだ表示器（カラー液晶、小さな OLED、電子ペーパー）。`_engine/display.py`。`kind = "ads1115"`。結果の前に測定範囲を決める変換 IC。`_engine/ads1115.py`。`kind = "tm1637"`。区切り方は I²C と同じですが、アドレスがなく、各バイトを下位ビットから送ります。`_engine/tm1637.py`。ここの定義は、使うかどうかを選ぶためのものです）。`register_map`（レジスタ表）と `command_table`（コマンド表）はこのフォルダに置き、メッセージのフレーム（NMEA、Modbus、SCPI など）は `_engine/analyzers/` にあります。一致の強さは 3 段階です: `identified`（識別子の値や CRC などの検算が一致）、`consistent`（表には合うが、検算するものがない）、`address_only`（主張はせず、候補一覧だけ）。理由は [設計上の決定](../../../../docs/design.ja.md) §3.4 にあります。

SPI の `command_table` のコマンドには `mask` を指定できます（`バイト & mask == code` のとき 1 バイト目が一致し、残りのビットは `arg` に書いた名前の値として出します。`register` など）。また定義は `[[identify_read]]` でチップを特定できます（`byte`: 読み出しの 1 バイト目、`values`: 応答の `at` バイト目（既定は 1）の値）。1 バイト目の取りうる値の 4 分の 1 より多くを占める表は、そうした読み出しでしか識別せず、「consistent」にはしません（どんな SPI の通信にも合ってしまうため）。

I²C の部品が返す値は、`[[value]]` で単位の付いた値にできます。`of`（その値が入るコマンドかレジスタ）、`at`（返事の何バイト目から始まるか。CRC のバイトも数えます。既定は 0）、`type`（`u8`、`s8`、`u16`、`s16`、`u16le`、`s16le`、3 バイトの上か下の 20 ビットの `u20`、`u20low`、`u24le`、2 バイトの下 13 ビットを符号付きで読む `s13`。既定は `u16`）を書くと、`生の値 * scale / per + offset` を `unit` の単位で、小数点以下 `digits` 桁まで出します。結果はメッセージの `values` と `text` に入ります（`read measurement: CO2 612 ppm, temperature 21.40 °C, ...`）。CRC が合わない返事には付けません。レジスタの値は、手前からまとめて読んだ中にあっても見つけます。1 つのレジスタが 2 バイトの部品には、`[device]` に `register_bytes = 2` と書きます。書くのは、そのバイトだけで決まる値に限ってください。別の所で設定した測定範囲や補正の係数が要る値は、バイトのまま残します。

時計 IC の時刻は `[clock]` で読みます。`first`（時刻が始まるレジスタ）と `order`（`second`、`minute`、`hour`、`weekday`、`day`、`month`、`year` の並び順）を書きます。値は 2 進化 10 進です。そのすべてで終わる読み書きには `read the time: 2026-12-27 15:31:05` のような文と `time` が付きます。どれも時刻として正しければ、その部品は `consistent` になります。

`crc` のある `command_table` では、コマンドに続くバイトも「語と CRC」の組とみなします。そうでないコマンドには、続くバイト数を `args` で書きます（AHT20 の `AC 33 00` なら `args = 2`）。`again = true` は、一度送れば測り続けるコマンドに付けます。その後はコマンドなしで読むたびに、新しい返事として扱います（BH1750）。
