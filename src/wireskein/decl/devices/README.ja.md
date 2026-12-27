# デバイスの定義

[English](README.md)

定義は `<プロトコル>/<メーカーまたは分類>/<型番>.toml` に置きます（例: `i2c/sensirion/sht30.toml`、`spi/flash/spi_nor.toml`）。

チップの知識は EmbedBenchDeviceData に置いています（`knowledge/<chip>.yaml`、アドレスは `chips/<chip>.yaml`）。ここにある I²C の定義は、wireskein の `tools/knowledge_decl.py` でそこから生成したものです（どのファイルも先頭の行に、元の DeviceData のコミットを書いてあります）。生成したファイルを直接直すのではなく、知識を直してから生成し直してください: `uv run python tools/knowledge_decl.py --devicedata DIR`（DeviceData のクローン、または `WIRESKEIN_DEVICEDATA`）。`--check` は、ここのファイルと知識のずれを示します（`WIRESKEIN_DEVICEDATA` が設定されていれば `tests/test_knowledge_decl.py` が実行します）。`spi/flash/spi_nor.toml`、`i2c/titan/tm1637.toml`、`i2c/hitachi/hd44780.toml` は手書きです。

- 最上位のフォルダ名はプロトコルで、ファイル内の `device.bus` と一致させます。一致しないと読み込み時にエラーになります。
- 使う定義は、このフォルダからの相対パスのパターンで選びます。`!` で始まるパターンは除外です。
  - CLI: `wireskein analyze CAPTURE --depth device --devices "i2c/**" "!i2c/qst/**"`
  - ヒント: `{"devices": ["i2c/sensirion/**"]}`
  - パターンを指定しなければ、すべて（`**`）を使います。
- 各ファイルは `format = "wireskein-device/1"` で始めます（この行がないファイルは受け付けません）。
- 起動時に読むのは各ファイルの `[device]` の見出しだけです。見出しは `~/.cache/wireskein/device-headers.json`（`XDG_CACHE_HOME` が設定されていればその下）に、ファイルの更新時刻をキーにしてキャッシュします。表の本体は必要になったとき、つまり I²C ならそのアドレスが現れたとき、SPI なら SPI のバスが見つかったときに初めて読みます。定義が数千件あっても、起動と照合を速く保つためです。
- 同じ証拠で識別される定義が複数あるとき（例: SHT30 と SHT31 はコマンドも CRC も同じ）は、`"SHT30 | SHT31"` という 1 件の主張として返します。
- 証拠がなくアドレスが合うだけの定義は、アドレスごとに 1 つの候補一覧にまとめます。

型は 3 つと、専用のコードで読む部品が 2 つあります（`kind = "hd44780"`。I²C のポート拡張 IC につないだ文字液晶。`_engine/lcd.py`。`kind = "tm1637"`。区切り方は I²C と同じですが、アドレスがなく、各バイトを下位ビットから送ります。`_engine/tm1637.py`。ここの定義は、使うかどうかを選ぶためのものです）。`register_map`（レジスタ表）と `command_table`（コマンド表）はこのフォルダに置き、メッセージのフレーム（NMEA、Modbus、SCPI など）は `_engine/analyzers/` にあります。一致の強さは 3 段階です: `identified`（識別子の値や CRC などの検算が一致）、`consistent`（表には合うが、検算するものがない）、`address_only`（主張はせず、候補一覧だけ）。理由は [設計上の決定](../../../../docs/design.ja.md) §3.4 にあります。

SPI の `command_table` のコマンドには `mask` を指定できます（`バイト & mask == code` のとき 1 バイト目が一致し、残りのビットは `arg` に書いた名前の値として出します。`register` など）。また定義は `[[identify_read]]` でチップを特定できます（`byte`: 読み出しの 1 バイト目、`values`: 応答の `at` バイト目（既定は 1）の値）。1 バイト目の取りうる値の 4 分の 1 より多くを占める表は、そうした読み出しでしか識別せず、「consistent」にはしません（どんな SPI の通信にも合ってしまうため）。
