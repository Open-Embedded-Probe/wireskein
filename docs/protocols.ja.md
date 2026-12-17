# 独自のプロトコルを追加する

[English](protocols.md)

WireSkein は UART、SPI、I2C、CAN、LIN などを自前でデコードします。その上に乗るプロトコル（デバイスのコマンドフレーム、センサーのレポート、CAN フレームに入ったノードの測定値、UART のペア上のテキストコマンドとその応答など）は、コードを書かずに表で宣言できます。宣言すると、`wireskein analyze` がそのメッセージをバスの下に表示し、テストではほかのチェックと同じようにチェックできます（§4）。クロックとデータ、または 1 本の信号線の上で、それ自体が 1 つのバスになっているプロトコルは拡張点ではありません。WireSkein に組み込まれたそうしたプロトコルは解析エンジンの一部で、変わることがあります（§5）。

## 1. プロトコル表

表は、定義ディレクトリ（[独自の解析を追加する](extending.ja.md) §2）の `protocols/<name>.toml` というファイルです。

```toml
format = "wireskein-protocol/1"
name = "acme.link"          # 作成者の名前空間と自身の名前（英小文字、数字、_）
over = ["uart", "spi"]      # 乗るバス

[frame]                      # バイトのフレーム（§2）。UART のペア上のコマンドと応答なら [lines]（§3）
...
```

| `over` | 表が読むもの（[解析結果の形式](analysis-format.ja.md) §4 でエクスポートされるバス） |
| --- | --- |
| `"uart"` | バイト列（`bytes`）。その中からフレームを探す |
| `"spi"` | 転送（`transfers`）ごと、データ線ごとに、フレームを探す。各メッセージには `line` が付く |
| `"i2c"` | トランザクション（`transactions`）ごとのバイト列からフレームを探す。その `addr` はフィールドやチェックで使える値になる（`@addr`） |
| `"can"`、`"lin"`、`"dmx512"` | フレーム（`frames`、`packets`）ごとのデータ全体を、表の 1 フレームとして読む。フレーム自体の値（`@id` など）を使える。バス自体の段階で誤りになったフレームは除く |
| `"uart_pair"` | 同じボーレートで、メッセージが交互に続く 2 本の UART 線。そのテキストの行を時刻順に読む（§3） |

どのメッセージにも、最初の tick が `"s"` として入ります。プロトコルのフレームが通ったチェックと失敗したチェックが、その根拠になります。解析は、通ったチェックが多く失敗が少ないほどそのバスの確からしさを上げ（Modbus RTU と同じ）、チェックが成り立ったときだけ、そのプロトコルをバスの最終的な解釈として表示します。チェックが一度も通らないプロトコルは何も表示しません。根拠がなければ、どんなバイト列でも何とでも解釈できてしまうからです。

## 2. フレーム: `[frame]`

```toml
[frame]
fields = [
    { name = "sof", equals = 0xA5 },                      # 0xA5 でなければならないバイト
    { name = "len", max = 32 },
    { name = "seq" },
    { name = "cmd", mask = 0x7F },                        # 表示する値は mask のビット
    { name = "reply", of = "cmd", mask = 0x80, as = "bool" },   # 前のフィールドから取る別の値
    { name = "payload", size = "len", as = "hex" },       # len の値の数だけのバイト
    { name = "crc", check = { kind = "crc8", over = ["len", "seq", "cmd", "payload"] } },
]
show = ["seq", "cmd", "reply", "payload"]                 # メッセージのキー（既定はチェック以外の全フィールド）
text = "#{seq} cmd {cmd:#x}"                              # 省略可: ビューアが表示する文字列
```

| フィールドのキー | 意味 |
| --- | --- |
| `name` | 名前（必須） |
| `size` | バイト数: 数値（既定は 1）、前にあるフィールドの名前（その値）、または `"rest"`（後ろのフィールドの手前まで） |
| `endian` | 2 バイト以上のフィールドのバイト順。`"big"`（既定）か `"little"` |
| `equals`、`min`、`max` | そこにフレームがあると見なすために値が満たすべき条件。満たさなければフレームはない（チェックの失敗ではない） |
| `mask` | 表示する値は、このビットを取り出して下位に詰めたもの（1 ビットなら `as = "bool"`） |
| `of` | 新しいバイトではなく、前にあるフィールドから読む（`mask` と併用） |
| `as` | `"hex"`（バイト列）、`"bool"`。既定は、8 バイト以下なら数値、それより長ければ 16 進 |
| `check` | このフィールドは、`over` に挙げたフィールド（そのバイトをその順に並べたもの）のチェック値: `kind` と下表のオプション |

| チェックの `kind` | 内容 |
| --- | --- |
| `crc8`、`crc8_maxim`、`crc8_sae_j1850`、`crc16_modbus`、`crc16_ccitt_false`、`crc16_xmodem`、`crc16_kermit`、`crc32` | 一般的な名前で指定する CRC。`poly`、`init`、`refin`、`refout`、`xorout` で変更できる |
| `crc` | 独自の CRC: `width`、`poly`、`init`、`refin`、`refout`、`xorout` |
| `sum8`、`sum16`、`xor8` | バイトの和（2⁸、2¹⁶ を法とする）または xor。`init` から始め、最後に `xorout` と xor を取る |

`init` には、バスのフレームの値を指定できます（`"@id"`: CAN や LIN の識別子、`"@addr"`: I2C のアドレス）。

### 2.1 フレームの探し方

ストリーム（UART のバイト列、SPI の転送、I2C のトランザクション）では、すべてのバイト位置でフレームを試します。フィールドの `equals`、`min`、`max` が成り立たないか、フレームが末尾を越える場合は、そこにフレームはないとして次のバイトを試します。チェックに失敗したフレームはチェックの失敗として数え、次のバイトから探索を続けます（再同期）。CAN・LIN・DMX512 のフレームでは、表はフレームのデータ全体を読みます。データはちょうど表の 1 フレームでなければなりません。

### 2.2 カウンタ

```toml
sequence = { field = "seq", per = "@id", modulo = 256, note = " (seq skipped)" }
```

1 ずつ増える値（`per` を指定した場合は、その値ごと）を指定します。すべてのメッセージに `level` が付き、通常は `ok`、カウントが飛んだ所（フレームの欠落や二重送信）は `warn` になり、`text` の後ろに `note` が付きます。飛びは表示するだけで、チェックの失敗にはなりません。

### 2.3 ビューアに表示する文字列

`text` はテンプレートです。`{name}` は値、`{name:x}` / `{name:#x}` / `{name:02x}` / `{name:d}` は書式付きの値、`{name|-}` は値が空なら `-` を表示します。`{@id}` はバスのフレームの値です。

## 3. コマンドと応答: `[lines]`

多くのデバイスは、一方の UART 線でテキストコマンドを受け取り、もう一方の線で応答します（AT コマンド、シェル、テスト治具のプロトコル）。`[lines]` を持つ表は `"uart_pair"` に乗ります。解析は、同じボーレートでメッセージが交互に続く 2 本の UART 線をペアにし、メッセージを行に分け（各行の tick はメッセージの中に割り振ります）、表はそれを時刻順に読みます。

```toml
[lines]
command = '^#(?P<seq>[0-9a-f]{2}) (?P<verb>[A-Z][A-Z0-9_]*)(?P<args>(?: \S+)*)$'
answer = '^#(?P<seq>[0-9a-f]{2}) (?P<status>OK|ERR)(?P<values>(?: \S+)*)$'
event = '^!(?P<event>[A-Z][A-Z0-9_]*)(?P<values>(?: \S+)*)$'      # 省略可: 問い合わせなしで通知されるもの
pair = "seq"                                  # 省略可: この group が同じ応答だけを対応させる
words = ["args", "values"]                    # 単語のリストに分ける group
warn = { status = "ERR" }                     # この値を持つ応答は level warn
answered = "{command} -> {status}{values}"    # 応答があったコマンドの文字列
```

- `command`、`answer`、`event` は正規表現で、名前付きの group がメッセージのキーになります。コマンドを送る側の線がホストで、もう一方の線の行は応答とイベントです。
- **根拠は対応付けです。** 直前のコマンドへの応答（`pair` を指定した場合は、その group が同じもの）はチェックの成功、どのコマンドにも対応しない応答や、次のコマンドが来ても応答のないコマンドはチェックの失敗です。この形をしていないテキストはどちらにもならないので、ほかのテキストに対しては、表は何も表示しません。
- 各メッセージは、応答付きのコマンド（`level` は `ok`。`warn` の指定に当てはまるか応答がなければ `warn`）、イベント（`ok`）、何にも対応しない応答（`error`）のいずれかです。区画の `relations` の下に表示されます（解析結果の形式 §4）。

## 4. 例と、テストでのチェック

`examples/` は 3 つの表を持つ定義ディレクトリで、それぞれに、OEP のプローブが ESP-IDF のドライバで送信した取り込みデータが付いています（正解は送信した内容で `*.truth.json` にあり、テスト対象のデバイスの出力ではありません）。

| 表 | 形式 | 取り込みデータ |
| --- | --- | --- |
| `demo_link.toml` | UART と SPI 上の `0xA5 \| len \| seq \| cmd \| payload[len] \| crc8`。応答は `cmd` の bit 7 を立てる | `demo_link_p4.wireskein`（UART 115200 8N1） |
| `demo_cmd.toml` | `#<seq> <VERB>[ <arg>...]` に `#<seq> OK[ <value>...]` か `#<seq> ERR <code>` で応答し、`!<EVENT>` は問い合わせなしで通知 | `demo_cmd_p4.wireskein`（2 本の UART） |
| `demo_telemetry.toml` | CAN と LIN のフレームに入った `seq \| reading... \| check`。check は `(識別子 + それより前のバイト) & 0xFF` と `0x5A` の xor、識別子ごとのカウンタ | `demo_telemetry_p4_can.wireskein`、`_lin.wireskein` |

```
$ wireskein --definitions examples analyze examples/protocols/demo_link_p4.wireskein
"examples.demo_link": {"messages": [{"s": 563052, "seq": 1, "cmd": 16, "reply": false, "payload": "0102"}, ...],
                       "checks_passed": 3, "checks_failed": 0}
```

テストでは次のように書きます。

```python
from wireskein.runlog import protocol

with rec.section(2, "ping", expect=[protocol("examples.demo_link", "uart", {"data": "PA2"}, baud=115200,
                                             messages=[{"seq": 1, "cmd": 0x10}, {"seq": 1, "cmd": 0x10, "reply": True}])]):
    ...
```

- `bus` は `"uart"`、`"spi"`、`"i2c"`、`"uart_pair"`、`"can"`、`"lin"` のいずれかで、`roles` は役割ごとのピンです（UART・CAN・LIN は `{"data": ...}`、`{"clk", "mosi", "miso", "cs"}`、`{"scl", "sda"}`、`{"a": TX, "b": RX}`）。ペアの場合は、ペアとしてのスコアにかかわらず 2 本の線を一緒に読みます: `protocol("examples.demo_cmd", "uart_pair", {"a": "PA2", "b": "PA3"}, baud=115200, messages=[{"verb": "PING", "status": "OK"}])`。
- `messages` は順に比較し、それぞれ指定したキーだけを比べます（`"s"` など指定していないキーは比べません）。`messages` を省略した場合は、メッセージが 1 つ以上あることを確かめます。
- チェックの失敗は `checks_failed_max`（既定は 0）まで許されます。
- 定義ディレクトリは、テスト実行を検証する場所で追加します（`wireskein --definitions DIR verify RUN`、またはテストの中で `add_definitions`）。
- これで表現できない規則は、テスト独自の合否にします（`rec.result`、[ガイド](capture-test-guide.ja.md) §3.3）。

## 5. 表で扱えないもの

- **信号線そのものの上のプロトコル**（クロックとデータ、または 1 本の信号線の上の独自のフレーミング）: WireSkein に組み込まれたそうしたプロトコル（`decl/*.toml`: I²C、SPI、SWD、CAN など）は、解析エンジンの一部としてそのエンジンのレイヤーに合わせて書かれており、エンジンとともに変わることがあります。最上位にプロトコル表がある定義ディレクトリは拒否されます。WireSkein が解読しないバスについては、提案してください。
- **表では表現できないプロトコル**（フレームをまたいで持ち越す状態、断片から再構成するフレーム、独自の計算）: 解析の出力を独自のコードで読み（`wireskein analyze FILE`、バスのレイヤー）、テストでは `rec.result` で判定します。
- **デバイス定義とマーカー書式**は、同じディレクトリの `devices/` と `markers/` に置く別の種類の表です（[デバイス定義](../src/wireskein/decl/devices/README.md)、[マーカー](markers.ja.md) §4）。
