# AI エージェント向けの WireSkein ガイド

[English](ai-guide.md)

このガイドは、WireSkein をツールとして使う AI エージェント（Claude Code などのコーディングエージェントや、MCP クライアント）と、それを設定する人のためのものです。最初に読んでください。どの入口を使うか、答えを小さく保つ方法、よくある作業の手順、返ってきた結果を推測で埋めずに読む方法をまとめています。人向けのコマンドラインと CI の手引きは [guide-advanced](guide-advanced.ja.md)、取り決めそのものは [インターフェース](interface.ja.md)、[解析結果の形式](analysis-format.ja.md)、[テスト実行の形式](run-format.ja.md) にあります。

> **状態。** 暫定版です。使っているインターフェースと同じ扱いです（[インターフェース](interface.ja.md) で S か P かを示しています）。

以下の大きさは、デモデバイス（実機なしで 8 本のチャンネルに UART・I2C・SPI を出す）の記録で測りました。記録は次のように取りました。

```sh
wireskein capture --source 'demo:buses?lines=8' \
  --channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7 --rate 10M --samples 1M -o buses.wireskein
```

`buses.wireskein` は 0.1 秒、`buses1s.wireskein` は同じ設定で `--samples 10M`（1 秒）です。この種のテキストと JSON では、トークン数はおおよそバイト数の 4 分の 1 です（数値の多い JSON ではもっと多くなります）。正確な尺度はバイト数で、トークン数は目安として見てください。

## 1. 入口の選び方

| 入口 | 使う場面 | コスト |
| --- | --- | --- |
| MCP サーバー `wireskein mcp`（Python なしなら `wireskein-rs mcp`） | MCP クライアントを持つエージェント。アプリなしでファイルを扱うツール（`summarize_file`、`analyze_file`、`decode_file`、`read_items`、`survey_file`、`verify_run`、`measure_file`）、取り込むツール（`list_devices`、`capture`）と、デスクトップアプリのタブを扱うツール（`gui_*`） | 最小。どの答えも既定で要約され、上限があります（`max_items`、`max_chars`） |
| コマンドライン `wireskein` / `wireskein-rs` | シェルを使えるエージェント、CI、スクリプト | 出力を絞れば小さい（§2）。`--mode all` の文書を丸ごと読むと大きい。終了コードと stderr の 1 行の要約はほとんどコストがかかりません |
| デスクトップアプリのローカル API（`wireskein-gui --listen`、[インターフェース](interface.ja.md) §7.1） | 人が同じ記録を見ているとき、またはアプリの機能（測定、パターン検索、人に見せるマーカー）が要るとき | 状態と行はページ単位で取れます。スクリーンショットがいちばん高くつきます |

クライアントが MCP に対応していれば MCP サーバーを、そうでなければコマンドラインを使います。デスクトップアプリは、それが必要なとき（人が見ている、測定テーブル、パターン検索、マーカーを見せる）だけ使います。

### 1.1 MCP サーバーの登録

Claude Code では次のとおりです。

```sh
claude mcp add wireskein -- wireskein mcp
```

プロジェクトの `.mcp.json`（Claude Desktop の `claude_desktop_config.json` も同じ形）では次のとおりです。

```json
{"mcpServers": {"wireskein": {"command": "wireskein", "args": ["mcp"]}}}
```

`wireskein` が仮想環境にあるときは、`command` にフルパスを書くか、`python` に `["-m", "wireskein", "mcp"]` を渡します。Python がなければ、デスクトップアプリに付いてくる `wireskein-rs` のフルパスを書きます（同じサーバーです）。`gui_*` のツールは、デスクトップアプリが API を提供している間だけ現れます（`wireskein-gui --listen` で起動するか、「設定」→「連携」）。ファイルを扱うツールは常にあります。このほか、プロンプト `analyze_recording`（アプリが応答している間は `find_pattern` と `check_timing` も）と、リソース `wireskein://file/survey{?path}`、`wireskein://file/analysis{?path,mode}` があります（[インターフェース](interface.ja.md) §7.2）。

## 2. トークンの節約

### 2.1 まず要約を読む

どの作業も要約から始めます。記録の中身、検出したバス、読みの質、合否がわかります。デスクトップアプリが表示する要約と同じもので、次の 4 か所から取れます。

| 取り方 | 形 |
| --- | --- |
| `wireskein summary FILE\|RUN_DIR...` | 数行のテキスト。`--json` で下の文書。`--part K`、`--window FROM TO`、`--hint`、`--pins A,B`、`--threshold NAME=V`（アナログの線を V のしきい値でロジックとして読む）、テスト実行には `--allow-unchecked` も使えます。いくつも並べると順に読む（`--json` では 1 行に 1 つ。読めないものは知らせて続け、終了コードは 1） |
| MCP `summarize_file` | `path` と、`part`、`window`、`hints`。テスト実行のディレクトリも可。下の文書を返します |
| MCP `gui_summary`、`GET /api/summary` | デスクトップアプリのタブ（`tab`）について同じもの |

```
buses.wireskein: 0.1 s at 10 MS/s, 8 channels, complete
spi   confirmed  clk=SCLK cs=CS miso=MISO mosi=MOSI with SPI NOR flash  20 transfers, 0 errors
i2c   confirmed  scl=SCL sda=SDA  40 transactions, 0 errors
uart  confirmed  data=TX 115150 baud  20 lines, 0 errors
uart  confirmed  data=RX 57598 baud  20 lines, 0 errors
quality: the rate is enough for every clock, no noise, no line stopped
```

```json
{"format": "wireskein-summary/1",
 "recording": {"file": "buses.wireskein", "seconds": 0.1, "rate_hz": 10000000, "parts": 1,
               "channels": ["TX", "SCL", "SDA", "SCLK", "MOSI", "MISO", "CS", "RX"],
               "complete": true, "lost": []},
 "buses": [{"claim": 1, "protocol": "i2c", "roles": {"scl": "SCL", "sda": "SDA"},
            "verdict": "confirmed", "score": 1.0, "params": {},
            "items": {"transactions": 40}, "errors": 0, "unread": 0, "restored": 0}],
 "quality": {"undersampled": [], "noisy": [], "stopped": []},
 "verdict": null}
```

- `recording`: 長さ、サンプリングレート、区画の数、チャンネル、`complete` / `lost`（データ欠落。§4.3）。
- `buses[]`: 検出したバスを解析の主張の順に並べたもの（`claim` はその番号で、`read_items` と `gui_rows` に渡します）。判定と点数、設定（`params`: UART のボーレート、SPI のモードなど）、最後の層の項目数（`items`: 読みが行き着く層。UART なら `lines`。アプリでも同じ）、`errors`（読めたがチェックが通らなかった件数: 想定外の NACK、フレーミングエラー、CRC など）、`unread`（どのフレームとしても読めなかった範囲の数）、`restored`（失われたクロックを補って読んだフレームの数）。通信の内容から部品が分かったときは `devices`: `[{"device": "BME280", "address": 118}]` が付きます（SPI では `address` なし。TCA9548A などのスイッチの先にある部品には `behind`: `{"channel": 3, "switch": 112}`。テキストでは `with` の後に `SHT30 0x44 ch 3` と書く）。測定値が読めたときは `measured` に、それぞれの最後の値が入ります: `[{"name": "temperature", "value": 25.9, "unit": "°C", "device": "SHT4x", "address": 68}]`（テキストでは `last temperature 25.9 °C`）。UART の速度が、よく使われる値の近くでずれているときだけ `off_usual` が付きます。`{"baud": 115200, "percent": -6.0}` は 115200 より 6 % 遅いという意味です（2〜7.5 % のずれ。負なら遅い）。ここでは測った速度で正しく読めますが、115200 に設定した受信側では化けるか読めません。送る側のクロックが、ファームウェアの想定と違うときに起きます。応答がなかったときだけ `no_answer` も付きます。`{"addr": [72]}` は 1 度も応答のなかった I2C のアドレス（3 個まで。それより多いときはバスの走査とみなして出しません）、`{"frames": 21}` はどれにも ACK がなかった CAN のフレームの数です（送り手しかいないか、届いていない）。応答がないだけでは `errors` に数えません（波形どおりに読めているため）。そのバスで分析が気づいた点があるときだけ `findings` も付きます。種類ごとに 1 つで、`{"kind": "clock_stretch", "level": "note", "count": 1, "first": 0.000355, "lines": ["SCL"]}` の形です（`level` はその中で最も重いもの、`first` は最初の場所の秒。種類は[解析の文書](analysis-format.ja.md) §4.2 にあり、1 つずつの場所は解析の文書の `findings` に出ます）。テキストでは `worth a look:` の後に出ます。不具合はここにあることが多いので、項目より先に読んでください。
- `other_lines`: どのバスにも入らない線が、それぞれどうだったか（`{"line": "SDA", "does": "still", "level": 0}`。[解析結果の文書](analysis-format.ja.md) §4.3）。文では、バスの後の `in no bus:` の下に、バスが 1 つもなければ `no bus found` の下に出ます。`no bus found: no line moves` なら、解析の前に、配線・GND・電源・プルアップを確かめます。`fast` の線は、レートを上げて取り直します。
- `quality`: `undersampled`（`bus`、`clock`、`rate_hz`、`least_rate_hz`、`best_rate_hz`）、`noisy`（`bus`、`line`、グリッチやリンギングの割合 `share`）、`stopped`（`bus`、`line`、`tick`: バスが動いているのに止まったチャンネル、または発振しているチャンネル）。
- `verdict`: テスト実行のディレクトリでは件数（`ok`、`ng`、`unchecked`、`measured`、`notices`）と、不合格の結果の一覧 `failed`（`path`、`check`、`capture`、`reason`）。記録では null です。

この記録で約 1.2 KB（1,207 バイト）です。記録が長くなっても大きくなりません。バスが何を運んでいても 1 行だからです。要約を読んで見るべき所を決め、そこだけを取りに行きます（§2.2）。

次の 2 つはほぼコストがかからないので、最初に見ます。

- **終了コード。** 0 は完了、1 は失敗（不合格の結果があるテスト実行、リミットの不合格、データ欠落のある記録。どれも結果は書き出されます）、2 は使い方の誤りです（[インターフェース](interface.ja.md) §3）。何かを読む前に、これで分岐します。
- **stderr のバスごとの 1 行。** `analyze` と `decode` は、バスごとの読みの状況を stderr に 1 行ずつ出します（ここでは 4 本で 252 バイト）。判定、サンプリングレートが足りないときに必要なレート、ノイズがわかります（[上手に取り込むには](capturing.ja.md) §1）。データ欠落のある記録では、先頭に `INCOMPLETE` と出ます。`--out FILE` を付けると文書はファイルに行き、返ってくるのは `N bytes -> FILE` とこれらの行だけです。

### 2.2 出力を絞る

デモの記録で測った標準出力のバイト数です（MCP の行は、記録を相対パスで渡した答えのテキストのバイト数）。

| コマンド | 0.1 秒 | 1 秒 | トークンの目安（0.1 秒） |
| --- | ---: | ---: | ---: |
| `analyze --mode all` | 70,031 | 699,092 | 17,500 |
| `analyze`（`--mode final`、既定） | 11,006 | 93,295 | 2,800 |
| `analyze --depth frames` | 15,033 | 139,081 | 3,800 |
| `analyze --depth transport` | 1,843 | 1,871 | 460 |
| `analyze --pins SCL,SDA` | 7,068 | 66,293 | 1,800 |
| `analyze --select i2c.transactions` | 7,068 | 66,293 | 1,800 |
| `analyze --select uart.lines` | 1,376 | 6,423 | 350 |
| `analyze --window 0 0.005`（5 ms の 1 場面） | 2,462 | 2,491 | 600 |
| `analyze --pins SCL,SDA --window 0 0.005` | 916 | 921 | 230 |
| `analyze ... \| jq -c '[.parts[].claims[] \| {protocol,verdict,score,roles}]'` | 357 | 357 | 90 |
| `analyze` の stderr | 252 | 261 | 60 |
| `survey`（テキスト） | 826 | 827 | 210 |
| `survey --json`（既定の 1000 区切り） | 22,656 | 23,942 | 5,700 |
| `survey --json --bins 10 --top 1` | 3,229 | 3,395 | 800 |
| `states`（全チャンネル） | 57,717 | 579,726 | 14,000 |
| `states --pin SCL` | 2,298 | 22,999 | 570 |
| `info` | 1,843 | 1,874 | 460 |
| MCP `analyze_file`（要約、`max_items` 20） | 8,747 | 8,786 | 2,200 |
| MCP `analyze_file`、`max_items: 3` | 3,220 | 3,259 | 800 |
| MCP `analyze_file`、`max_items: 0` | 2,267 | 2,306 | 570 |
| MCP `analyze_file`、`detail: "full"` | 12,673 | 105,590 | 3,200 |

それぞれの選択肢の働きは次のとおりです。

- **`--mode final`**（既定）は各バスの最終的な読み（テキストの行、トランザクション、転送）を出します。**`--mode all`** は下位の層（文字、ビット、フレーム）とエンジンの根拠もすべて加え、6〜7 倍になります。`all` は読みがなぜそうなったかを見るときだけ、それも `--select` と `--window` で絞って使います。
- **`--depth`** は読みをどの層で止めるかを決めます。`transport`（バスの設定と読みの状況だけで項目なし。要約と同じくらいの大きさ）、`frames`、`protocol`（既定）、`device`（各バスに合うデバイス定義も当てる。デモでは SPI フラッシュの JEDEC ID が当たり、13,915 バイト）。
- **`--select PROTOCOL.LAYER`**（ワイルドカード可: `i2c.*`、`*.final`）は、指定した層と、それを名指すバスだけを出します。
- **`--pins A,B`** はそのチャンネルだけを、**`--window FROM TO`**（区画の先頭からの秒）はその時間だけを、**`--part K`** は 1 つの区画を、**`--segment PATH`** はマーカーの 1 つの区間を読みます（[マーカー](markers.ja.md)）。時間窓を指定した出力の大きさは、記録の長さではなく時間窓の中身で決まります。
- **`--hint`** は試すものを絞りますが（ここでは `--hint uart` で 1,781 バイト）、主張するものは変えません。読みは常に自分の根拠で立ちます（[解析結果の形式](analysis-format.ja.md) §4.1）。
- **`decode --spec`** は配線がわかっているときに使います。探索せず、指定したバスだけを読みます（ここでは I2C だけで 10,322 バイト。全項目と、どれだけ合うかを含みます）。
- **`survey`** はどんな長さの記録も 1 回だけ読み、デコードせずに各チャンネルの動きを示します。テキストはどの長さでも 1 KB 未満です。`--json` は既定の 1000 区切りではなく、`--bins 10 --top 1` を付けて使います。
- **`states --pin P`** を使い、長い記録で全チャンネルの `states` は取らないでください。レベルが続く範囲を 1 つ残らず並べます。
- MCP の `analyze_file` は、`detail: "full"` を付けない限り要約を返します。`max_items` は層ごとに見せる項目数の上限です（既定 20。0 なら件数だけ）。大きさは記録の長さで増えません。`detail: "full"` は `max_chars`（既定 200,000 文字）で切られるので、`out` で文書をファイルに書き、必要な所だけ読みます。

### 2.3 項目をページ単位で読む

要約で見る所がわかったら、その項目だけを読みます。

- MCP `read_items`: `path`、`claim`（要約の番号）、`layer`（層の名前: `transactions`、`lines`。省くと要約の `items` が数える層）、`from` / `to`（区画の先頭からの時間、`"1.5ms"`）、`first`、`count`（既定 50）、`fields`（残すキー。例 `["s", "addr", "bytes", "acks"]`）。`{"total", "first", "items": [...]}` を返します。
- デスクトップアプリでは `gui_rows`（`claim`、`layer`、`from` / `to`、`first`、`count`。既定は MCP 経由で 200、`/api/rows` で 1000、上限 100,000）。
- コマンドラインでは、時間窓と層で絞って jq で取り出します。

```sh
wireskein analyze buses.wireskein --select i2c.transactions --window 0 0.005 \
  | jq -c '.parts[0].claims[0].result.transactions[] | {s, addr, rw, bytes, acks}'
```

長い層は `first` と `count` でページをめくります。数件を読むために、何千件もある層を丸ごと取らないでください。

### 2.4 jq で必要なキーだけ

長い文書は一度ファイルに書き（`--out a.json`）、そこに問い合わせます。

```sh
jq -c '.capture | {complete, lost}' a.json                                  # データ欠落はあるか
jq -c '[.parts[].claims[] | {protocol, verdict, score, roles}]' a.json      # バスの一覧（ここでは 359 バイト）
jq -c '[.parts[].claims[] | {protocol, reading}]' a.json                    # 各バスの読み
jq -c '[.parts[].claims[] | select(.undersampled) | {protocol, undersampled}]' a.json
jq -c '[.results[] | select(.status != "ok") | {path, check, capture, reason}]' report.json   # テスト実行の不合格
```

`verify --json -` は、標準出力のテキストの行のあとに JSON を書きます。jq で読むときはファイルに書いてください（`--json report.json`）。

### 2.5 デスクトップアプリ

- `gui_state` には `fields`（`["recording", "view", "cursors"]`）を付けます。全体にはマーカー、一覧、バックグラウンド処理、すべてのビューが入っています。
- `gui_rows` の前に `gui_claims` を呼び、主張の番号と層ごとの行数を知っておきます。
- `gui_measure` は全チャンネルではなく、`lines` と `scope` を付けます。
- 取り込みや解析の完了を待つときは、`gui_state` を繰り返し呼ばずに `gui_wait_event`（`kinds`）を使います。
- `gui_screenshot` は最後の手段で、小さく取ります。画像のトークンは大きさで決まり（Claude ではおおよそ 幅 × 高さ / 750。1200 × 600 で約 960、600 × 300 で約 240）、しかも行より情報が少なくなります。バイトの値、ナノ秒単位の時刻、エラーの理由は行にあります。人に見せるとき、または行がすでに指している所のアナログ波形の形やグリッチを見るときに、その範囲（`from` / `to`）だけを取ります。人だけが見ればよいときは `save_to` を使います。

## 3. よくある作業の手順

### 3.1 知らない記録を渡されたとき

1. `wireskein summary FILE`（MCP `summarize_file`）。まず `complete` を確かめます。データ欠落は失敗です（§4.3）。
2. 期待したバスがすべてあり、確定しているなら 4 へ。足りないか `ambiguous` なら 3 へ。
3. 絞り込みます。`--hint` でプロトコル、ボーレートやモードを伝えるか（`{"pins": {"TX": {"protocol": "uart", "baud": 115200}}}`）、配線がわかっていれば `decode --spec` で役割をそのまま指定します。`quality.undersampled` にそのバスがあれば、サンプリングレートが足りません。必要なレート（`least_rate_hz`、`best_rate_hz`）を伝えて取り込み直します（§3.3）。ヒントでは直りません。
4. 中身を読みます。要約が指す所（まず `findings`、次に `errors`、`unread`）を、`read_items`（または `analyze --select ... --window ...`）でページ単位に読みます。
5. 報告します。バスとその設定、通信の内容、各所見とその時刻、読めなかったもの（§4.4）。デスクトップアプリがあれば所見ごとにマーカーを付け（`gui_marker`、名前付き、`line` に該当するチャンネル）、人がそこへ飛べるようにします。コマンドラインでは `wireskein note FILE TEXT` で記録に残せます。

バスを運ばないチャンネル（イネーブル、割り込み、PWM）は、`states FILE --pin P`（レベルと波形を 1 行ずつ）か `survey` で見ます。

### 3.2 テストの NG を調べるとき

1. `wireskein verify RUN_DIR`（MCP `verify_run`）。終了コード 0 ならすべてのチェックが合格なので、そこで終わりです。`--quiet`（`verify_run` では既定）を付けると、OK 以外の結果と要約の行だけが返ります。デモのテスト実行（結果 17 件、うち NG 4 件。実機なしで `python examples/demo_run.py` が作ります）では 1,411 バイトが 641 バイトになります。
2. NG ごとに `reason` と `measured` を見ます（`--json report.json` のあと §2.4 の jq）。理由だけでわかることも多いです（`duty 0.6999 vs 0.7529`、`bus not released at the end (SCL=1, SDA=0)`）。
3. その区間だけを見ます。`wireskein states RUN_DIR --section 'PATH*' --pin P`（デモのテスト実行の `*eeprom*` の区間に `--pin SCL --pin SDA` で 457 バイト、8 本すべてでは 3,590 バイト）と、結果が示す取り込みデータを見ます。区間の取り込みデータに `summary` か `decode --spec` を、理由が示す時刻の前後に `--window` を付けてかけます。
4. デバイスのせいにする前に通知を確かめます。`under_rate`（チェックが見た長さが 5 サンプル未満で答えが確かでない。取り込むべきレートが付きます）や、`capture` の結果（データが欠落した取り込みデータ、区間の取り込みデータがない）は、デバイスではなくテストの側に原因があるかもしれないことを示します。
5. NG ごとに、チェック、期待値と測定値、場所、取り込みデータがそう言えるだけの質だったかを報告します。`wireskein verify RUN_DIR --mark` で合否と通知を取り込みデータに書き込めば、人がビューアで確かめられます。

### 3.3 取り込みからやるとき

1. デバイス: `wireskein capture --list` で、ドライバーが見つけたものの一覧が出ます（`SOURCE<TAB>LABEL`）。実機がなければ `demo:buses` を使います。
2. サンプリングレート: いちばん速いクロックの短いほうの High / Low に 5 サンプル以上（1 周期に 10 サンプル）、標準は 10 サンプル（バスごとの表: [上手に取り込むには](capturing.ja.md)、数字の根拠は §2）。チャンネルには名前を付けます（`--channels NAME=ID,...`）。以後のすべての答えがその名前を使います。
3. `wireskein capture ... -o FILE`。終了コード 1 で stderr に `INCOMPLETE` と出たら、データが欠落しています。ファイルには取れた分が残りますが、取り込みは失敗です（§4.3）。そのことを伝え、欠けのない記録として解析しないでください。終了コード 0 なら、標準出力に要約の行があります。
4. そのファイルで §3.1 を行います。`quality.undersampled` が出たら、デバイスの上限までの範囲で、少なくとも `least_rate_hz` で取り込み直します。

MCP では、同じことを `list_devices`、続けて `capture`（`source`、`path`、`channels`、`rate`、`samples` か `duration`）で行います。答えに要約が入っているので、§3.1 の手順 2 から続けてください。`complete` が false なら、手順 3 の「取り込みの失敗」です。`together` を使うと、ほかのデバイス（ロジックアナライザーと並べる測定器や電流計など）も同時に取り込めます。ファイルはデバイスごとに分かれ、時刻はそろえてあります（[取り込み](capturing.ja.md) §6）。使ってよいと利用者が考えている機材だけから取り込み、頼まれないかぎり、すでにある記録を置き換えないでください（`overwrite`）。

## 4. 結果の読み方

### 4.1 バスの確かさ

| `verdict` | 意味 | 伝え方 |
| --- | --- | --- |
| `confirmed`（確定） | 根拠が十分。フレームが合い、そのチェックも通っている | 読んだとおりに |
| `likely`（有力） | おそらくそうだが根拠が薄い（フレームが少ない、チェックが 95 % 未満、近い対抗がある） | 「おそらく」と、確かめるのに何が要るかを添えて |
| `ambiguous`（あいまい） | 複数の読みが同じくらい合う | 1 つに決めず、候補を挙げて |
| `named` | 通信が短くて信号からは決められず、線の名前かヒントの指定から SPI（または JTAG）として読んだ | 読んだ内容と、根拠は線の名前かヒントだけであること |
| `unknown-sync` | クロック同期のバスだが、プロトコルがわからない | クロック同期のバスがあることだけ |
| （`decode`）`fit.claimed: false` | 指定した役割ではデコードできるが、analyze なら検出しなかった | デコード結果と、チャンネルだけからはそう言えなかったこと |

`score` は根拠の量であって、正しさではありません。短い記録は、正しくても点数が低くなります。`margin` は次点の読みとの差です。

### 4.2 読みの質

- **`unread`**、`unread_edges`: どのフレームとしても読めなかった範囲です。データではありません。決して埋めないでください。
- **`undersampled`**: サンプリングレートに対してクロックが速すぎます（High か Low が 3 サンプル未満）。クロックが 1 つ欠けたフレームは、読みが 1 通りに決まる所だけ読み、残りは未解読です。`least_rate_hz` と `best_rate_hz` が付くので、それを伝えます。
- **`restored`**、`repaired`: 失われたクロックを補って読んだフレーム、グリッチのクロックを除いて読んだフレームです。条件付きの読みなので、別に数えます。
- **`under_rate`**（チェックの通知）: チェックが判定した長さが 5 サンプル未満か、プローブのグリッチフィルターの幅以内でした。そこでの OK / NG は確かではありません。取り込むべきレートが付きます。
- **`noisy`**、`glitch_share`、`ringing_share`: チャンネルの変化の 1 % 超がグリッチかリンギングです。配線、反射、遠いグラウンドを疑います（[上手に取り込むには](capturing.ja.md) §3）。
- **`stopped`**、`oscillating`: バスが動いているのに止まったチャンネル、または速く振れ続けるチャンネルです。通信ではなく、外れた線や張り付いた入力です。
- **未解読**（アプリの状態の表示も「未解読」）: まったくデコードされなかったものです。

### 4.3 データ欠落

データ欠落のある記録（ファイルと要約の `complete: false` と `lost`。`capture`、`analyze`、`decode`、`survey`、`summary` は stderr に `INCOMPLETE` と出して終了コード 1、`info` もテキストにそう出します）は、取り込みの失敗です。取れた分は残り、参考として解析もされます。報告では、まずデータ欠落とその場所（`after_part`）を伝え、以降の内容は取れた分だけのものだと断ってください。テスト実行の取り込みデータにデータ欠落があれば、それだけで NG です（`check: "capture"`）。

### 4.4 読めなかったもの

はっきり伝えます。例:「SPI は 20 転送を読みました。MISO の 3 か所は読めていません（tick ...）。10 MHz のクロックにはサンプリングレートが足りません（50 MS/s 以上で取り込んでください）」。波形からバイトを推測したり、見た目からプロトコルを決めたり、根拠のない原因を挙げたりしないでください。読めた以上のことを求められたら、何があれば読めるか（高いレート、ヒント、配線の情報）を伝えます。`decode_file` に渡したバスが読めなかったときは、`reads_as` を見てください。その線が実際には何として読めるか（SCL と SDA が逆、ボーレート違いなど）が入っています。それに合わせて指定を直し、直したことも伝えます。

## 5. やってはいけないこと

- `--mode all` の文書や全チャンネルの `states` を丸ごとコンテキストに読み込む。デモの 0.1 秒で 66 KB、1 秒で 660 KB になります。要約が先で、そのあと時間窓と層で絞ります。
- サンプルや全エッジを読んで、自分でバスをデコードする。WireSkein の読みにはチェックが付いていますが、自前の読みにはありません。
- 何かを探すために、波形を画像で何枚も見る。行と要約のほうが少ないトークンで正確に伝えます。画像は人に見せる 1 枚を小さく。
- `gui_state` をループで呼び続ける。`gui_wait_event` で待ちます。
- `likely` を `confirmed` として扱う、`score` を正しさとみなす、主張にないバスを存在しないとみなす（短い、レート不足、ノイズのどれかかもしれません。要約の `quality` でわかります）。
- データ欠落を無視して欠けのない記録として進める、終了コード 1 の理由を読まずに進める。
- 記録と一緒に残すメモ・マーカー・報告に、手元のマシンのパスを書く。

## 6. エージェントの設定に貼るチートシート

`CLAUDE.md`、`AGENTS.md`、システムプロンプトに貼るためのものです（エージェントが読むので英語のままにしています）。

```markdown
## WireSkein (logic captures)
- Start with the summary: `wireskein summary FILE|RUN_DIR` (MCP: summarize_file). Check `complete` first: a loss
  (INCOMPLETE, exit 1) is a failed capture; report it before anything read from it.
- Exit codes: 0 ok, 1 failed (NG / unchecked, limit failed, data lost; results still written), 2 usage. Branch on them.
- analyze/decode print one line per bus on stderr: read those before any JSON. `--out FILE` keeps stdout small.
- Narrow, never dump: `--select proto.layer`, `--window FROM TO` (s), `--pins A,B`, `--part K`, `--depth transport`.
  `--mode all` (6x larger) only to see why, and narrowed. Known wiring: `decode --spec`.
- Items a page at a time: MCP read_items (claim, layer, from/to, first, count, fields) / gui_rows; CLI + jq -c.
- MCP analyze_file: summary by default; max_items 0..3 for counts; detail full only with `out` to a file.
- Tests: `wireskein verify RUN --quiet`; NG -> reason/measured (`--json r.json` + jq), then
  `states RUN --section 'PATH*'` and the section's capture with --window.
- Verdicts: confirmed = as read; likely = say "probably"; ambiguous = give the candidates. score is not correctness.
- unread = not data, never fill in. undersampled / under_rate = rate too low: give least_rate_hz/best_rate_hz.
  restored = read with a lost clock restored (count apart). noisy / stopped = wiring.
  off_usual = a UART 2-7.5 % off the rate meant (`params.baud` is the measured one): suspect the sender's clock.
  no_answer = nobody acknowledged (I2C addr, CAN frames): a part missing, unpowered, or its address or speed wrong.
- Desktop app: gui_state with fields, gui_wait_event (no polling), gui_screenshot last, small, one range.
- Never: whole documents into context, decoding samples yourself, many screenshots, guessing what was not read.
```
