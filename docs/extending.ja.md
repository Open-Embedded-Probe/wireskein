# 独自の解析を追加する

[English](extending.md)

WireSkein は、取り込みデータを読み手が必要とする情報（そこにあるバス、そのメッセージ、テストが通ったかどうか）に変換するので、サンプルそのものを読む必要はありません。組み込まれていない機能は、次の 2 つのどちらかの方法で追加します。どちらの方法でも、独自のコードを WireSkein の中で実行することはありません。

- **定義ディレクトリの表**: WireSkein が解読するバスの上に乗るもの（独自のプロトコル、デバイス定義、マーカー書式）に使います。表は解析がエクスポートする内容を読むので、バスをどの方法で検出したかに関係なく、また解析結果の形式を読むどのプログラムでも同じように動きます。
- **文書化された形式での入出力**: 表で表現できないものに使います。取り込みファイルを入力すると、解析結果とテスト実行の合否が JSON で出力され、それを独自のコードで読みます。

どちらでも扱えないもの（WireSkein が解読しないバス、信号線の符号化方式、チェックの種類、ファイル形式）は、WireSkein 本体への要望になります。提案してください。

## 1. どの方法を使うか

| やりたいこと | 使うもの | 詳細 |
| --- | --- | --- |
| UART・SPI・I2C の上に乗るフレーム（開始バイト、長さ、CRC） | プロトコル表の `[frame]` | [プロトコル](protocols.ja.md) §2 |
| CAN・LIN・DMX512 のフレームの上位層（ノードの測定値、カウンター、チェックバイト） | `"can"` / `"lin"` / `"dmx512"` に乗せたプロトコル表の `[frame]` | [プロトコル](protocols.ja.md) §1、§2 |
| 一方の UART 線のテキストコマンドと、もう一方の線の応答（AT コマンド、シェル） | `"uart_pair"` に乗せたプロトコル表の `[lines]` | [プロトコル](protocols.ja.md) §3 |
| I2C や SPI のデバイスのレジスターとコマンドに名前を付ける | `devices/` に置くデバイス定義 | [デバイス定義](../src/wireskein/decl/devices/README.md) |
| 独自のテストログのマーカー行を区間として解読する | `markers/` に置くマーカー書式 | [マーカー](markers.ja.md) §4 |
| 表では表現できないプロトコル（フレームをまたぐ状態、分割されたデータの再構成、独自の計算） | 解析の出力を読む独自のコード: `wireskein analyze FILE`（または `wireskein.decode.analyze_file`）とバスのレイヤー | [解析結果の形式](analysis-format.ja.md) §4 |
| 1 つのテストだけで行う判定 | `wireskein.verify.sections(run)`、区間の解析、`rec.result(...)` | [ガイド](capture-test-guide.ja.md) §3.3 |
| WireSkein が読めないファイル形式の取り込みデータ | `wireskein.capture`（`logic`、`analog_volts`、`Part`、`Capture`、`write`）で WireSkein のファイルに変換する | [ファイル形式](wireskein-format.ja.md) |
| 判定ではなく、見るためのもの | Python で取り込みデータを読み（`wireskein.capture`、`wireskein.decode`）、見つけたものをファイルに書き込む（§3） | [ファイル形式](wireskein-format.ja.md) §5 |
| WireSkein が対応していない種類の取り込みデバイス | WireSkein 本体に追加するドライバー（Rust）。プラグインではない | [取り込みデバイスの追加](devices.ja.md) |
| WireSkein が対応していないバス、信号線の符号化方式、チェックの種類 | 拡張点ではない | 提案してください |

これらの方法は組み合わせて使えます。解析がバスを検出し、プロトコル表・デバイス定義・マーカー書式がその上に乗る内容を解読し、テストの `protocol(...)` チェックがそれを判定し、そのメッセージは注釈やマーカーとしてファイルに残ります。

## 2. 定義ディレクトリ

```
my_definitions/
  protocols/acme_link.toml        独自のプロトコル（wireskein-protocol/1）
  devices/i2c/acme/sensor.toml    デバイス定義（wireskein-device/1）
  markers/acme.toml               マーカー書式（wireskein-marker-dialect/1）
```

- **追加のしかた:** コマンドラインでは `wireskein --definitions DIR <コマンド> ...`（複数指定可。`wireskein-rs` も同じものを読み、表はコアが実行します: [interface](interface.ja.md) §6）、スクリプトやテストでは `wireskein.plugins.add_definitions(DIR)`（外すときは `remove_definitions(DIR)`）、環境では `WIRESKEIN_DEFINITIONS`（ディレクトリをパス区切り文字で並べる。コマンドラインがこれを設定するので、分割して読むときのワーカープロセスにも渡ります）。どちらのアプリでも、設定の「解析」（web アプリは解析の設定）で 1 つ指定でき（web 版はブラウザで選択）、そのデバイス定義を読み込み、プロトコル表をコマンドラインと同じように実行し、マーカー書式で UART バス上のマーカー行を `wireskein segments` と同じように解読し、表とマーカー書式ごとの結果をその下に表示します。
- **アプリの中で書く:** 「解析」タブの「ほか ▾」の「定義の下書き」に、ディレクトリ内の場所（`protocols/x.toml`、`devices/<bus>/.../x.toml`、`markers/x.toml`）と内容を書いて「適用」すると、ディレクトリにそのファイルを置いたのと同じように、すぐに現在の記録に反映され、結果がその下に表示されます（デバイス定義のデバイスがどのバスで見つかったか、プロトコル表のチェックがバスごとにいくつ通りいくつ失敗したか、マーカー書式の区間がどのバスにあるか、何が誤っているか）。テンプレートから書き始められます。入力欄は TOML を色分けし、カーソル位置に書けるキー・値・セクションを候補に出します。チェックが通った表は、コマンドラインと同じくそのバスのスコアと判定を上げ、アプリがエクスポートする解析結果と注釈にも含まれます。マーカー書式が解読した UART バス上のマーカー行の区間は、`wireskein --definitions DIR segments` と同じように、そのバスのレイヤーとしてレベルごとに表示されます（[マーカー](markers.ja.md) §5。アプリのエクスポートには含まれません）。どちらのアプリの解析も、WireSkein のコア（`wireskein_core::declared`: Python の `wireskein._declared` を Rust にしたもので、メッセージとチェックは同じ。パターンは Rust の `regex` で、先読み・後読みや後方参照はなく、時間がかかることもありません）でデバイス定義を読み込み、プロトコル表を実行します。書いたものは記録ではなくアプリの設定に保存されます。「ディレクトリに保存…」で定義ディレクトリにすれば、コマンドラインやテストで使えます（docs/interface.ja.md §7）。
- **追加時のチェック:** 誤りのある表（形式、名前、バス、チェックの種類、参照するフィールド）は、取り込みデータを読むときではなく、追加した時点で拒否されます。最上位に表がある（`protocols/` と並んで `*.toml` がある）ディレクトリも拒否されます。信号線そのものの上のプロトコルは、WireSkein の解析エンジンの一部だからです（[プロトコル](protocols.ja.md) §5）。
- **名前:** プロトコルの名前は、作成者の名前空間と自身の名前をつないだ `owner.name` です（`acme.link`: 英小文字、数字、`_`）。WireSkein 自身の名前には名前空間がない（`src/wireskein/registry.toml` が唯一の台帳）ので、独自の名前が WireSkein の名前と衝突することは、今も将来もありません。1 つの名前は、追加したすべてのディレクトリを通して 1 回だけ宣言できます。
- **文書化された形を読む。** 表は、[解析結果の形式](analysis-format.ja.md)としてエクスポートされたバスを読みます。形式の番号（`/1`）が同じ間はこれが変わらないので、表は動き続けます。
- **根拠のあるものだけを表示する。** プロトコルは、フレームが通ったチェックと失敗したチェック（CRC、チェックサム、コマンドに対応する応答）を数えます。解析がそれを信じるのは偶然の一致を上回るときだけで、通ったチェックがなければ何も表示しません。
- **正解はテスト対象以外から取る。** 表のテストには、表とは別に作った信号を使います。テストの中の独自のエンコーダーや、定評のあるライブラリで送信するプローブ（たとえば OEP のプローブの ESP-IDF の UART ドライバー）です。テスト対象のデバイスの出力は正解にしません。

## 3. ビューアでの結果表示

- **注釈:** `wireskein annotate FILE --save`（または `wireskein.decode.annotations_file` と `wireskein.capture.write_annotations`）は、解析結果を行として書き込みます。独自のプロトコルのメッセージもその中に含まれます。メッセージの `text` はビューアが表示する文字列（なければフィールド）、`level`（`ok`、`warn`、`error`）は色、`s` と `e` は範囲です。
- **マーカー:** `wireskein.capture.add_markers(path, [{"t": tick, "label": ..., "end"?: tick, "part"?: k}], by="my_tool")` は、独自のマーカーをファイルに書き込みます。そのツールが以前書き込んだマーカーは置き換え、ほかのツールのマーカーは残します。`wireskein.capture.markers(path)` ですべて読めます。検証も同じ方法で通知と変化を書き込みます（`by: "verify"`）。
- **メモと添付ファイル:** `wireskein.capture.note(path, ...)` と `attach(path, name, data)` を使うと、チャンネルを書き換えずに、ほかの情報を取り込みデータと一緒に保存できます。

## 4. 未知の取り込みデータから独自の解析まで

1. `wireskein analyze FILE` が見つけたものを示します。たとえば、UART が `likely` で、バイト列はあるもののその上位は何もない、という結果です。
2. `wireskein states FILE` とバイト列から形が分かります。開始バイト、長さ、チェックサムなどです。
3. 表を書きます（[プロトコル](protocols.ja.md) §2）。フィールドを順に並べ、その一部にかかるチェックを書きます。
4. 表とは別に作った信号でテストします。テストの中の独自のエンコーダーでフレームをエンコードして信号線に乗せ（UART のフレームは、スタートビット、下位ビットから順のデータビット、ストップビット）、`wireskein.capture` で取り込みデータとして書き出すか、プローブの UART ドライバーで送信します。
5. これで `wireskein --definitions DIR analyze FILE` が UART を `confirmed` と判定し、`result` の下にフレームを出力します。手順 3〜5 は、どちらのアプリの「ここで書く」でも繰り返せます。適用すると、表がその名前でバスのレイヤーになり、通ったチェックがその下に表示されます。
6. テストでは、`protocol(NAME, "uart", {"data": PIN}, messages=[...])` が区間のフレームをチェックします。

独自のチェックを持たないプロトコル（たとえば 1 本の信号線上のただのテキスト）は、解析に何も表示されません。チェックを追加する（対応する応答、カウントするフィールド、偶然には起きないほど厳密な固定の形）か、テストで行を読み（`wireskein.verify.sections`、解析結果の `lines`）、そこで判定してください。

## 5. リポジトリ内の例

`examples/` は定義ディレクトリです: `wireskein --definitions examples analyze examples/protocols/demo_link_p4.wireskein`。

| 例 | 示している内容 |
| --- | --- |
| `examples/protocols/demo_link.toml` | UART と SPI の上のフレーム: 開始バイト、長さ、バイト内のフラグ、根拠としての CRC-8 |
| `examples/protocols/demo_cmd.toml` | UART のペア上のテキストコマンドと応答: 根拠としての対応付け、イベント、ビューア用の level |
| `examples/protocols/demo_telemetry.toml` | CAN と LIN のフレームの中のフレーム: 識別子を初期値にするチェックバイト、識別子ごとのカウンター、ビューア用の text |
| `examples/protocols/*_p4.wireskein` | それぞれ OEP のプローブが ESP-IDF のドライバー（UART、TWAI）で送信して取り込んだもの。送信した内容は `*.truth.json` |
| `tests/test_protocols.py`、`tests/test_demo_cmd.py`、`tests/test_demo_telemetry.py` | 例とは別に作った信号での例のテスト、テストの中のプロトコルチェック、注釈とマーカー |
| `tests/test_plugins.py` | 拒否される名前、コマンドラインと環境から指定する定義ディレクトリ |
