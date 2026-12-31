# テスト実行の形式 `wireskein-run/1` と検証結果

[English](run-format.md)

テスト実行と、その検証結果の仕様です。この仕様に従えば、どの言語で読み書きしてもかまいません（Python では `wireskein.runlog` が書き、`wireskein verify` が読みます）。取り込みファイルそのものについては [WireSkein のファイル形式](wireskein-format.ja.md)、区間の規則については [マーカー](markers.ja.md) で説明しています。互換性のない変更では `format` を上げ、読む側は知らない値を持つテスト実行を拒否します（[設計上の決定](design.ja.md) §1）。

## 1. テスト実行

テスト実行は 1 つのディレクトリです。

| 項目 | 内容 |
| --- | --- |
| `run.json` | ログ、取り込みの一覧、期待値（§2） |
| `cNNNN.wireskein` | 取り込み 1 回ごとのファイル（`c0001` から） |

テスト実行をディレクトリにし、取り込みを 1 回ごとに別のファイルにしているのは、テストが途中で異常終了しても、それまでの取り込みデータが残るようにするためです。

## 2. `run.json`

| キー | 型 | 意味 |
| --- | --- | --- |
| `format` | 文字列 | `"wireskein-run/1"`。読む側は、これ以外の値を持つテスト実行を拒否する |
| `meta` | オブジェクト | テスト実行についての情報（`Recorder(out, **meta)` に渡したもの） |
| `log` | 配列 | ログ: `{"host_ns": 整数, "src": "marker" / "host" / "dut" / "note" / "lost", "text": 文字列}`。`host_ns` はホストの時計 `time.monotonic_ns()`（取り込みの `meta.probe.clock` がホストの時刻を読むときの時計）。行は `host_ns` の順に並ぶ。プローブ時刻の行は、さらに `probe_ns` などを持つ（§2.4） |
| `captures` | 配列 | 取り込み: `{"file": 名前, "host_ns": 整数, "channels": [名前...], "path": 区間のパス}`。`host_ns` はアームした時刻 |
| `results` | 配列（省略可） | テスト自身が下した合否（`Recorder.result`）: `{"path", "check", "status", "measured", "reason", "notices", "capture"}`。検証は自身の結果と同じように報告する（§3）。区間ではないパスは `ng` |
| `expect` | オブジェクト | 区間のパスから `{"checks": [チェック...]}` への対応 |

### 2.1 区間とパス

- 見出し（`#` がテスト、`##` がステップ。名前のない見出しで閉じる）は `src: "marker"` として `log` に書き込まれ、区間の木構造を作ります。
- 区間のパスは、見出しの名前を `/` でつないだものです（例: `test_pwm/duty=64`）。
- **同じ親の下で同じ名前が繰り返された場合、最初のものはそのままの名前で、2 つ目からは `[1]`、`[2]`、... を付けます**（例: `duty=64`、`duty=64[1]`）。
- 2 つ目から番号を付けるのは、後から同じ名前を追加しても、それより前の区間のパスや、それに結び付けた期待値のキーが変わらないようにするためです。
- `wireskein analyze --segment` などで使うマーカー区間のパスも、同じ規則に従います。

### 2.2 取り込みの割り当て

- `captures[].path` は、取り込んだ時点で開いていたいちばん深い区間のパスです。どの区間にも入っていないときに取り込んだ場合は、キーそのものを省略します。
- 検証では、`path` を持つ取り込みを、その区間（とその祖先）に属するものとして扱います。
- `path` を持たない取り込み（ほかのツールが書いたテスト実行のもの）は、その `host_ns` を含む区間に割り当てます。
- プローブ時刻の行で開閉した区間は例外です。その区間を含む取り込みを、区間の時間だけ切り出して割り当てます（§2.4）。

### 2.3 チェック

`checks` の各要素は `{"kind": ..., ...}` というオブジェクトです。`kind` は `becomes`、`square`、`level`、`starts`、`ends`、`only_moving`、`pulses`、`i2c`、`spi`、`qspi`、`uart`、`rs485`、`can`、`voltage`、`phase`、`skew`、`dead_time`、`i2c_timing`、`rgb_led`、`onewire`、`ir`、`lin`、`i2s`、`spdif`、`quadrature`、`sd_spi`、`protocol` のいずれかです。各チェックのキーと意味は [取り込みデータを使ったテスト](capture-test-guide.ja.md) §4 にあります（Python の `wireskein.runlog` にある同名の関数が、これらのオブジェクトを作ります）。

チェックで省いたキーは、その組み立て関数（`wireskein.runlog` の同じ名前の関数）の既定値になります: `{"kind": "square", "pin": "PA1", "freq_hz": 1000}` は `square("PA1", 1000)` と同じに判定します（`freq_rel` は 0.02 など）。組み立て関数に欠かせないキー（ここでは `pin` と `freq_hz`）は書く必要があります。ほかの道具が書いたテスト実行や `wireskein verify CAPTURE --checks` では、意味のあるキーだけを書けば足ります。チェックが受け取らないキー（`text` を `txt` と書いたなど）や、必要なキーの抜けは `ng` になり、理由にそのキーが出ます。値の種類が違うとき（`1000` を `"1000"` と書いた、`mode` が 4 など）も `ng` で、理由にそのキーと、取れる値が出ます。チェックの一部が黙って抜け落ちることはありません。`note` は自由に使えるメモで、何も判定しません。

チェックが比較する値の名前（すべてのチェックで共通の規則）:

| 形 | 意味 | 例 |
| --- | --- | --- |
| `<量>_<単位>` | 期待値 | `freq_hz`、`delay_s`、`level_v`、`phase_deg`。比率には単位を付けない（`duty`） |
| `<量>_rel` | 期待値に対する相対的な許容幅（`pytest.approx` の `rel` と同じ） | `freq_rel`、`baud_rel`、`period_rel` |
| `<量>_abs_<単位>` | その量の単位での許容幅（`pytest.approx` の `abs` と同じ）。比率には単位を付けない | `delay_abs_s`、`level_abs_v`、`phase_abs_deg`、`duty_abs` |
| `<量>_min_<単位>`、`<量>_max_<単位>` | リミット。片側だけでもよい | `dead_min_s`、`t0h_max_s`、`reset_min_s`、`break_min_bits`、`ncr_max_bytes`、`errors_max`（個数）、`jitter_max`（周期の標準偏差を周期の中央値で割った比率） |

量の部分は期待値と同じ語を使います（`freq_hz` → `freq_rel`）。単位は最後に付けます（`_s`、`_hz`、`_v`、`_deg`、`_bits`、`_bytes`）。個数と比率には付けません。

- `threshold`（V、または `(low, high)`）を指定すると、ロジックのチェック（`becomes`、`square`、`level`、`starts`、`ends`、`pulses`、`i2c`、`spi`、`uart`、`phase`、`skew`、`dead_time`、`i2c_timing`、`rgb_led`、`onewire`、`ir`、`lin`、`i2s`、`spdif`、`quadrature`、`sd_spi`、`protocol`）は、アナログチャンネルをロジックとして読みます。
- `only_moving` はデジタルチャンネルだけを見ます。

### 2.4 プローブ時刻の行

プローブ上のコードは、プローブ自身の時計でログを取ることがあります（oep-probe-arduino の `OepProbeLog.h`、oep-client-python の `oep_client.probe_log`）。行は送信せずに保持するので、UART より速く、ピンも必要ありません。`Recorder.probe_lines(rows, lost=...)` がその行をログに書き込みます。

| キー | 型 | 意味 |
| --- | --- | --- |
| `probe_ns` | 整数 | プローブ時刻での行の時刻（起動からの ns。OEP core §7.7 の uptime_ns と同じ時計） |
| `boot_id` | 整数（OEP の boot_id） | その時計がどの起動のものか |
| `probe` | 文字列（省略可） | どのプローブか（例: `"oep://30eda0123456"`。プローブの場所を表す、経路を除いた OEP のアドレスで、どの経路で接続しても 1 台のプローブは同じ値になる） |
| `uncertainty_ns` | 数値（省略可） | 行の時刻そのものの不確かさ（±ns） |

- `host_ns` も必ず入れます（プローブ時刻をホストの時計に換算した値）。区間の木構造と行の順番は `host_ns` から決めます。
- 見出しの行（`src: "marker"`）は、ほかの見出しと同じように区間を開閉します。それ以外の行は `src: "dut"` です。
- **開く行と閉じる行の両方に `probe_ns` がある区間**は、取り込みデータ内の位置で配置します。取り込みの区画の `meta.start_ns` が同じ時計（`boot_id` が同じ。行に `probe` がある場合は、取り込みの `meta.probe.address` が同じであること、それがなければ `meta.source` から `?` 以降の経路を除いたものが同じであること）なら、行の tick は (`probe_ns` − `start_ns`) × tick レートです。その区間を含む取り込みは、記録された `path` にかかわらずその区間に割り当て、区間の時間だけを切り出してチェックします。
- 区間の境界の不確かさは、取り込みの区画の `start_uncertainty_ns` に行の `uncertainty_ns` を足したものです。チェックは、境界を外側に広げた時間窓と内側に狭めた時間窓の 2 つで行い、結果が異なれば `unchecked`（境界の位置によって合否が変わる）にします。黙って `ok` にはしません。不確かさより短い区間は `unchecked` です。
- 取り込みより前に始まる（または後に終わる）区間は、取り込みの端で切り、結果の `measured` の `clipped` で示します。
- 同じ時計の取り込みがない場合、その区間の期待値は取り込みがないことによる `ng` になります。時刻が近い取り込みで代用することはありません。
- 取り込みがどの起動のものかは、`meta.boot_id`、`meta.probe.boot_id`、または `meta.probe.clock` の `boot_id` から読みます。`Recorder.capture(..., boot_id=...)` で書き込めます。
- プローブが落とした行（バッファーのオーバーフロー、印の欠落）は `src: "lost"` の行になり、検証は `probe_log` を `ng` にします。どの区間が正しいのか分からないからです。
- `Recorder.close()` は、プローブの行を各取り込みファイルのマーカーにも書き写します（`by: "probe-log"`、[ファイル形式](wireskein-format.ja.md) §5.2）。これでビューアの波形上に表示されます。
- `run.json` は `close()` で初めて書かれます。前のテスト実行が残っているディレクトリで `Recorder` を始めると、前のログは `run.json.old` に名前を変えます。`close()` の前に終わったテスト実行は、前の結果で判定されず、`run.json` がないと報告されます。
- プローブの行で作った区間の期待値は、`Recorder.expect(path, [checks...])` で指定します。
- **ホストの見出しをプローブ時刻で記録する。** `Recorder.use_clock(clock, probe=...)`（または `section()` と `heading()` の `clock=` / `probe=`）は、見出しのたびにプローブの時計を読み（OEP core §7.7。oep-client-python の `Host.clock`）、`probe_ns`（プローブの時計の値）、`boot_id`、`probe` と、その値に対応するホストの時刻 `host_ns`（往復時間の中点）を付けて書き込みます。これにより、ホストが開閉し、その中で条件を変える（プローブへの op、コンソールからのコマンド）区間を、上と同じ方法で 1 回の長い取り込みから切り出せます。読んだ値はプローブ時刻として正確で、ホストがその後に送ったものはプローブがその後に処理するので、この行には `uncertainty_ns` を付けません。時計が読めなかった場合は、見出しを `probe_ns` なしで書き、`src: "lost"` の行を追加します（`probe_log` が `ng`）。区間の境界が分からないからです。

## 3. 検証結果

検証はレポートを返します（`wireskein verify --json`）。内容は、`format`（`"wireskein-report/1"`）、`run`（テスト実行のディレクトリ）、`meta`（テスト実行のもの）、`results`（チェックごとに 1 つ。下記）、`summary`（状態ごとの件数、区間と取り込みの数）、`tree_issues`（見出しの構造の問題）、`--log` 指定時の `log`（各行の `host_ns`、`src`、`text`、`probe_ns`）です。

結果 1 件の内容:

| キー | 意味 |
| --- | --- |
| `path` | 区間のパス |
| `capture` | 取り込みファイルの名前（対応する取り込みがなければ null） |
| `check` | チェックの種類（`kind`）、またはテスト実行そのもののチェック: `segment`（そのパスの区間がない）、`capture`（区間に取り込みがない、またはデータ欠落のある取り込み）、`markers`、`probe_log` |
| `status` | 下表の 4 つのいずれか |
| `ok` | `status` が `ok` なら true、`ng` なら false、それ以外は null（`status` を読むほうが確実です） |
| `expected`、`measured`、`reason` | 期待値、測定値、理由 |
| `notices` | チェックが見つけた、プロトコルとしては許されるがテストでは確認したいかもしれない事象を 1 件ずつ: `kind`、`tick` と `part`（取り込みデータ内の位置）、種類ごとの値（[ガイド](capture-test-guide.ja.md) §4.9）。状態にかかわらず常に記録する |

状態:

| `status` | 意味 | 既定で不合格か |
| --- | --- | --- |
| `ok` | 期待どおり | いいえ |
| `ng` | 期待値と異なる。区間がない、取り込みがない、データ欠落がある場合も含む | はい |
| `unchecked` | チェックできなかった（ピンが取り込みにない、電圧への換算がない、上限・下限を付けたものが取り込みに一度も現れないなど） | **はい**（`--allow-unchecked` 指定時はいいえ） |
| `measured` | 測定だけを求められた（`uart(baud=None)` など）。測定値を返す | いいえ |

- `unchecked` を既定で不合格にするのは、その多くがテストの書き間違いや、配線・取り込みの漏れによるものだからです。
- サマリー（`summary`）は、`ok`、`ng`、`unchecked`、`measured` の件数、通知の件数（`notices`）、区間の数、取り込みの数です。
- `wireskein verify -v` は、各通知を結果の下に一覧表示します。`--mark`（`verify(run, mark=True)`）は、通知と `becomes` が見つけた変化を取り込みファイルのマーカーにも書き込み（`by: "verify"`、[ファイル形式](wireskein-format.ja.md) §5.2）、verify が以前書いたものを置き換えます。さらに、各区間の合否を、その区間を含む取り込みごとに（範囲、最も悪い状態、チェック）ファイルの `verify/verdicts.json` に書き込みます（[ファイル形式](wireskein-format.ja.md) §5.8）。これにより、ビューアは取り込みファイルだけで OK / NG を時間軸上に表示できます。
- レポートの JSON（`--json`）と JUnit XML（`--junit`）の形は、この表に従います。JUnit では、`ng` は failure、`unchecked` は既定で failure（許可したときは skipped）、`measured` は passed（system-out に測定値）です。
- テキストの行（`lines()`）は人が読むためのもので、形式は保証しません。プログラムからは JSON を読んでください。
- `wireskein.verify.sections(run)` は、何も判定せずに、すべての区間を、その区間を含む取り込みから切り出して返します。それぞれ `path`、`file`、`label`、`window`（取り込みの区画内の tick。丸ごと割り当てた取り込みでは持たない）、`part`、その範囲の `capture`、どの取り込みにも含まれない場合はその理由 `why` を持ちます。どんな解析にも使えます（`wireskein states RUN --section PATH`）。
