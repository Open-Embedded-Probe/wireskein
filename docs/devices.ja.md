# 取り込みデバイスの追加

[English](devices.md)

WireSkein は、デバイスの種類ごとに 1 つある **ドライバー** を通してデバイスから取り込みます。ソースの指定は先頭に種類を書きます。`wireskein capture --source oep:oep://30eda0123456` は `oep` ドライバーを、`--source demo:counter` はデモデバイスのドライバーを使います。ドライバーは WireSkein 本体の一部です。新しい種類のデバイスには WireSkein にドライバーを追加して対応し（外部から組み込むプラグインはありません）、ドライバーは Rust で 1 つのインターフェース `crates/wireskein-capture` に合わせて書きます。デバイスより後ろの処理（受信したバイトが待つメモリーの上限、データの組み立て、データ欠落、ファイル）は共通なので、ドライバーはデバイスとのやり取りだけを受け持ちます。

この文書では、インターフェースの内容（§1）、デモデバイスを例にしたドライバーの追加方法（§2）、サンプルを内蔵メモリーに貯めるデバイスと、開くたびにファームウェアの転送が必要なデバイスで何が違うか（§3）、WireSkein が受け入れられないライセンスのコードを読まずに、デバイスの通信を観察してプロトコルを書く方法（§4）を説明します。

## 1. インターフェース

`crates/wireskein-capture`（`driver` モジュール）:

| 構成要素 | 内容 |
| --- | --- |
| `Driver` | デバイスの種類: `kind()`（ソースの接頭辞）、`about()`、`list()`（現在見えているデバイス。それぞれソース付きの `Found`）、`open(address, &Open)` |
| `Device` | 開いたデバイス。`close()` まで占有する: `facts()`（型番、シリアル番号、ファームウェア: 取り込みの `meta.probe`）、`hold()`、`caps()`、`capture(&Request, &Ctl)` |
| `Hold` | ほかのユーザーに対する占有のしかた: `Lease`（OEP: プローブ側が保持し、取り込み中は更新し、ホストが落ちれば期限切れになる）、`Lock`（USB インターフェースの claim、tty のロック、ロックファイル）、`None` |
| `Caps` | デバイスの能力: チャンネル、対応するサンプリングレート、`stream` と `memory`（どちらか、または両方）とその上限（`RateLimit`: 何チャンネルまでなら毎秒何サンプルまでか。リンクが運べる量と、1 サンプルがリンクを通るときのビット数。メモリーのバイト数、またはモードとチャンネル数ごとに残せる量。プリトリガーのサンプルを残せるか。繰り返し（`repeat`）で電圧も取れるなら `repeats_analog`。数えるのが使う本数でなく最後のチャンネルの位置なら `from_first`。一部のチャンネルだけなら `lines`、組の中でしか一緒に使えないなら `together`）、モード、トリガーの種類、しきい値、間引き、転送が必要な `firmware`。`Caps::check(&Request)` は能力を超える要求を理由付きで拒否する。`Caps::check_field` は同じ理由を、対象の項目（`request::Field`: チャンネル、モード、サンプリングレート、長さ、セグメント、トリガー、プリトリガー、しきい値、間引き …）と一緒に返し、フォームがその項目の所に表示できるようにする。アプリの自動のレートは `Caps::ceiling` の半分までなので、上限を書かなかったり高すぎたりすると、悪いレートになる |
| `Request` | 何を取り込むか。どのデバイスでも共通（Python の `wireskein.sources.Request`）: 名前とデバイス側の ID で指定するチャンネル、サンプリングレート、サンプル数または時間、トリガーとプリトリガー、モード（`OneShot`、`Repeat`、`Stream`）、データ欠落時に停止するか続けるか、ストリーミングのファイルの置き場所、しきい値。名前で指定する設定（`set_option`: 共通の項目 `arm_now`、`timeout_s`、`glitch_filter_ns`、`input_hysteresis`、`fast`、`analog_rate_hz`、`analog_samples`、またはデバイス独自の設定は `options` に） |
| `OptionCap` | 共通のフォームにない設定で、デバイスが `Caps::options` で宣言するもの: キー、ラベル、種類（`Bool`、範囲付きの `Int` / `Float`、`Choice`、`IntList`）、既定値、単位、説明。フォームはこれだけから項目を作る（デバイスごとの画面は作らない）。`Caps::check_field` は範囲外の値と、宣言されていないデバイス独自の設定を拒否する |
| `Ctl` | 実行中の取り込みを呼び出し側が操作するためのもの: `stop()`（別スレッドから）、`Progress` の受け取り（取り込み中か読み出し中か、受信済みのバイト数とその総数、未処理の量、データ欠落）、取り込んだデータの監視（`watching`: 約 200 ms ごとの `live::Live`。後述） |
| `Acquired` | 組み立てた取り込みデータ: 区画（内部にギャップのない tick のまとまり）、各区画のチャンネル、欠落したもの、meta |
| `Registry` | プログラムが知っている種類。`crates/wireskein-sources::builtin()` が WireSkein のもの（`demo`、`oep`、`sigrok`） |

共通の処理の流れ（`flow`、`stream`、`spool`、`packed` モジュール）:

- **受信側はホストを待たない**（`stream::Inlet`）。受信したデータは、受信済みでまだ書き出していないデータ全体に対する **1 つのバイト数の上限** の範囲でメモリー上で待ちます（既定は 512 MiB、`WIRESKEIN_CAPTURE_FLOW=budget=MIB`）。ディスクが詰まったりホストが混んでいたりしても、未処理の量が増えるだけです。**受け取りはディスクを待ちません**: spool がまだ書いていない量が上限からその 8 分の 1 を引いた量（`flow::DROP_MARGIN`）に届くと、読み出し側は spool に渡すはずの分を捨て（`Flow::spool_full`。`meta.probe.link.flow.dropped_bytes` に数える）、受け取りを続けます。リンクとその応答、OEP プローブの keepalive が、ストリーミングより遅いディスクを待つことはありません。spool はその飛びを、ホストで捨てた欠落（`the host dropped N bytes ...`）として記録します。上限全体を超える（読み出し側そのものが遅れた: どのコアも塞がったホスト）と、ストリーミングするデバイスは自身のバッファーに入る分だけを保持して残りを捨て（`Inlet::try_put`）、それはストリームの位置の飛びとして現れます。ホストの速さに合わせて読み出すデバイスは、代わりに待ちます（`Inlet::put`。その spool は `SpoolWorker::waits` で、ホストでは捨てない）。
- **ギャップはデータ欠落**（`spool::Spool`）。バイトはストリーム上の位置付きで届きます。位置が飛ぶとそこで区画を終え、データ欠落として記録します。データ欠落があると取り込みは失敗になり、取り込めた部分は保存します（既定の `--on-loss stop` は最初の欠落で停止し、`continue` は最後まで続けます）。1 つのファイルに複数の区画を持てます。
- **パックされたサンプルをチャンネルに分ける**（`packed`）。多くのロジックアナライザーは、N チャンネルを 1 サンプルあたり 1・2・4 バイトにパックして送ります。`Format::Packed { width, positions }` が各チャンネルのビットを取り出し（8×8 ビットの転置。幅は任意で、バイト単位のときが高速）、spool がディスクに書き込みます。1・2・4 バイトのサンプルをディスクにストリーミングする場合で、監視もソフトウェアトリガーもないときは、届いたまま書き込み、終了後に各チャンネルのビットに分けます（`Spool::raw_first`）。ストリーミング中の spool は書き込むだけになり、WeAct LA V2 の 16 チャンネル・160〜200 MS/s でより多くのデータを残せました。終了後の分割には時間がかかります（`meta.probe.link.flow.split_ms`。16 チャンネル・133〜160 MS/s ではストリーミングとほぼ同じ時間）。`WIRESKEIN_CAPTURE_FLOW=split=stream` を指定すると、代わりにストリーミングしながらビットを分けます（監視やソフトウェアトリガーがあるときは、いずれにしてもこちらになります）。
- **ストリーミングのファイルの置き場所**（`Request::spool_dir`）。取り込みデータを保存するファイルの隣（wireskein-rs の `capture -o`、デスクトップアプリの保存先）、それがなければシステムの一時ディレクトリに置き、取り込みデータを書き終えたら削除します。失敗したときも削除します（`Acquired::discard`。全部のバイトを受け取った後の失敗 - デバイスを閉じられない、OEP プローブの割り当てを解放できない - は、取り込みを丸ごと残し `meta.end_errors` に書きます）。tmpfs（`/dev/shm`）に置くと、未処理データの上限とは別にメモリーを使います。必要な容量は取り込むチャンネルのビット分（サンプル数 × チャンネル数 / 8 バイト）で、届いたまま書いたストリームを分割している間は、1 区画分が 2 倍（サンプルとビット）になります。容量不足で書き込めなければ、取り込みのエラーになります。容量のある場所を指定するか、上限・長さ・サンプリングレートを下げてください。WireSkein がユーザーに代わって選ぶことはしません。独自のデータ配置を持つデバイス（OEP の取り込み形式 1）は `spool::BlockLayout` を渡します。
- **取り込みながら監視する**（`live`、`Ctl::watching`）。取り込み中に波形を描く呼び出し側（デスクトップアプリの波形表示）は、`Ctl` に監視用のコールバックを渡します。spool は組み立てたデータの各チャンネルのエッジを数え、`stream::collect` のポーリングごと（約 200 ms ごと）と終了時に `Live` を渡します。`Live` は区画（`part`、その `tick0`、サンプル `[first, first + samples)`）とチャンネルごとに、直前のレベルと、エッジが 4096 個以下ならエッジそのもの、それより多ければ 2^shift サンプルごとのビン（各ビン内のエッジ数と両端のレベル。最大 4096 ビン。ビューの要約レベルと同じ形）を持ちます。処理は 64 サンプルずつのワード単位でビットを走査するだけで、データ量に比例します。監視用のコールバックは、上限付きのキュー（`live::LiveQueue`、8）の先にある専用のスレッドで呼ばれます。取り込みより遅いときは最も古い `Live` を捨てて数えます（`Live::missed`）。受信側と spool がコールバックを待つことはなく、どちらにしても取り込みデータはすべて残ります。**`stream::collect` を通るドライバーは何もしなくてもこれを使えます**。独自のループで `SpoolWorker` を回すドライバーは、最初のバイトより前に `spool.watch(ctl)` を 1 回呼びます（OEP のストリーミングがそうしています）。共通の spool を使わないドライバーは自分で `ctl.watcher()` を呼びます（受信側では決して呼びません）。
- **ホストでのトリガー**（`soft`、`Request::soft_trigger`、docs/capturing.ja.md §5）。ストリーミングのソフトウェアトリガー（複数段階のチャンネルのパターン、パルス幅、UART のバイト、I2C のアドレス、SPI のワード）も同じ spool の上で動きます。`capture_with` が要求のトリガーを `Ctl` に載せ、監視用のコールバックを渡す呼び出しである `SpoolWorker::watch(ctl)` がトリガーも spool に渡します。すると spool は、チャンネルのビットの各範囲をファイルではなく `soft::Gate` に渡します。gate は最新のデータを上限付きのリングバッファー（プリトリガー分）に保持し、専用のスレッドで動く評価器に弱参照で渡し、評価器が報告したトリガーごとに、その前後の時間窓を 1 つの区画として書き込みます（`layout: "segments"`、`meta.trigger_tick`）。指定の回数に達すると、`Ctl::stop` と同じように取り込みを停止します。評価器を待つことはありません。評価器が追いつく前にリングバッファーから押し出された分は評価されないだけで（`skipped_samples`）、そのためにデバイスが送ったデータを捨てることはありません。位置の飛びによるデータ欠落のチェックも通常どおり行います。**ドライバー側で必要なことはありません**。`stream::collect` を通るか、最初のバイトより前に `spool.watch(ctl)` を呼ぶドライバーなら使えます。共通の spool を使わないドライバーでは使えず、取り込み時にその旨が示されます。`stream` を持たないデバイスに対しては `Caps::check` が拒否します。
- **ファイルへの書き出し** は wireskein-io（`save::to_capture`、`save::save`）が行い、処理の流れの統計は `meta.probe.link.flow` に入ります。

## 2. ドライバーの追加

手本はデモデバイス（`crates/wireskein-capture/src/demo.rs`）です。ハードウェアなしで、カウンター（チャンネル Dk はサンプル番号のビット k）をパックしたサンプルとして送るデバイスです。`demo:buses` では、解読できる実際のバスを送ります。D0 に UART 115200（`Hello, wireskein!`）、D1 SCL / D2 SDA に I2C 100 kHz（0x50 への書き込みと 2 バイトの読み出し）、D3 SCLK / D4 MOSI / D5 MISO / D6 CS に SPI モード 0 の 50 kHz（フラッシュの JEDEC ID）、D7 に UART 57600（`ok 42`）で、5 ms の場面の繰り返しを時間軸上に配置するので、どのサンプリングレートでもバスの速度は変わりません（1 MHz 以上: `crates/wireskein-capture/src/demo_buses.rs`）。オプションで、共通の処理の流れの動作を確かめられます。`type=stream|memory`、`pace=real|fast`、`drop=K`（K 番目のチャンクを捨てる: データ欠落）、`stall=MS`（spool が止まる: 上限の範囲で待つ。`stall=drop` はデバイスがチャンクを捨てるまで、`stall=backlog:BYTES` は未処理の量がその値に達するまで。時間ではなくイベントで終わる停止なので、テストの結果がホストの速さで変わらない）、`fail=K`, `unplug=K`（デバイスがエラーで停止する、接続が切れる）、`budget=MIB`、`disk=MBPS`（spool の書き込みをその MB/s に抑える: ストリーミングより遅いディスク。受けきれない分は読み出し側がホストの欠落として捨てる）、`firmware=FILE` です。`stall=drop` はデバイスかホストがチャンクを捨てたら終わります。

`demo:analog`（`crates/wireskein-capture/src/demo_volts.rs`）は、ハードウェアなしのオシロスコープで、ロジックのチャンネルがないデバイスの手本です。A0 に同じ UART、A1 SCL / A2 SDA に同じ I2C を電圧で出します（SCL と SDA はプルアップなので、ゆっくり上がって速く下がります）。A3 は 1 kHz の正弦波です。最大 10 MS/s で、トリガーは電圧の横切りです。バスは電圧から解読します。

```
wireskein-rs capture --source 'demo:counter?lines=16' --channels A=D0,B=D5 --rate 1M --samples 100k -o demo.wireskein
wireskein-rs capture --source 'demo:buses?lines=8' --channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7 --rate 1M --samples 100k -o buses.wireskein
wireskein-rs capture --source 'demo:?lines=8&drop=3' --channels A=D0 --rate 1M --samples 100k --on-loss continue -o lost.wireskein
wireskein-rs capture --source demo:analog --analog TX=A0,SCL=A1,SDA=A2,SINE=A3 --rate 5M --samples 100k -o volts.wireskein
wireskein-rs capture --list
```

種類を追加する手順:

1. **専用のクレート**（`crates/wireskein-<kind>`）を作り、`wireskein-capture` に依存させます（USB には `nusb`: 純粋な Rust で libusb は不要）。ワークスペースと `wireskein-sources::builtin()` に追加します。
2. **`Driver::list`**: 接続されているこの種類のデバイスを（VID:PID、インターフェースのクラス、シリアル番号で探し）、それぞれ `<kind>:<address>` として返します。
3. **`Driver::open`**: アドレスを解析し、デバイスを開いて占有し（USB インターフェースを claim: `Hold::Lock`）、必要ならファームウェアを転送し（§3）、デバイスに自身の情報を問い合わせます。
4. **`Device::caps`**: チャンネル、チャンネル数ごとの上限付きの `stream` と `memory`、トリガー、しきい値、それ以外に受け付ける設定（`options`: 要求の項目のうち対応するもの、たとえば `arm_now` や `glitch_filter_ns`、およびデバイス独自の設定）を返します。`capture` は `caps.check(req)` から始めます。デバイスの能力を超える要求は、何かを送る前に拒否します。デモデバイスはアナログチャンネルのサンプリングレートと長さ（`analog=N`）、メモリー型の `arm_now` と `timeout_s` を宣言し、OEP ドライバーはトリガーのアームとタイムアウト、グリッチフィルター、ヒステリシス、UART リンクの速度、アナログのサンプリングレートと長さを宣言します。
5. **`Device::capture`**: デバイスを設定し（サンプリングレート、チャンネル、しきい値、トリガー）、開始し、共通の処理の流れでデータを受け取ります。`stream::pipe(flow)` が受信側と読み出し側を作ります。受信側（多数の USB IN 転送をキューに入れたスレッド。`crates/wireskein-oep/src/transport.rs` と同じ形）は、転送ごとのバイトをストリーム上の位置付きで渡します。`stream::collect` は、指定の時間、`Ctl::stop`、または on-loss stop でのデータ欠落まで、それを `Format::Packed` の `SpoolWorker` に読み込みます（届いたデータを `Ctl` の監視用コールバックにも伝えるので、アプリは取り込みながら波形を描けます）。その後デバイスを停止し、デバイスの情報と処理の流れの報告を `meta.probe` に入れた `Acquired` を返します。デバイスがエラーで停止した場合は、データ欠落（`stopped`）を追加し、届いた分は残します。
6. **`Device::close`**: デバイスを停止し、インターフェースを解放します。
7. **デバイスなしのテスト**: §4 のプロトコルのメモに書いた「デバイスが送るバイト」を渡す代替の受信側を、デモデバイスのテストと同じように `stream::pipe` に通します（上限内の停止では何も失われない、上限を超えればホストの欠落、遅いディスクも同じで受け取りは続く、チャンクを捨てればデータ欠落、エラー停止では届いた分を残す）。実機では、`meta.probe` の統計と既知の信号（プローブ自身の出力、信号発生器）で確かめます。テスト対象のデバイスが「送ったつもり」のものを正解にはしません。

ドライバーは、WireSkein をビルドするすべてのプラットフォーム（Linux、macOS、Windows）で動くようにします。nusb は 3 つすべてで動きますが、Windows でベンダー固有のインターフェースにアクセスできるのは、そこに WinUSB ドライバーが割り当てられているときだけです。OS によって異なる処理（デバイスのシリアルポートの検出、オープン、ロック、時計）は、`crates/wireskein-oep` のように（`transport::cdc_ports`、`transport::open_serial`、`host::monotonic_ns`）、1 つの関数の中に OS ごとの `#[cfg]` の本体として置きます。相当する機能がない OS では、エラーでその旨を示します。黙って動作を変えることはしません。OS の呼び出しではない処理（名前、解析）は `#[cfg]` の外に置いてそのテストを Linux で実行できるようにし、ほかのターゲットは `cargo check --target x86_64-pc-windows-gnu` と `--target aarch64-apple-darwin` で確かめます。

**ブラウザの中**（wasm32）では、スレッドも、読み取りを待って止まることも使えません。取り込みは同じコードをその場で動かします。時刻と待ちは、ページが貸すものを `wireskein_capture::clock` が渡し（`clock::install`）、`clock::THREADS` が false の所では、流量の制御・スプール・ソフトウェアトリガーが、データを受け取った呼び出しの中で仕事をします。そこでのドライバーは、ページを通してだけ待ちます（`wireskein-oep` の `browser::Link::wait`）。待つ間は wasm のスタックごと中断し（JavaScript Promise Integration）、worker は画面に答え続けます。そのため、待ちをまたいでロックを持ってはいけません。この形で作ってあるのは OEP のドライバーです（`crates/wireskein-oep/src/browser.rs`。ページの側は `crates/wireskein-view-wasm/src/usb.rs` と `web/src/usb.ts`）。

Python からは、どの Rust ドライバーも `wireskein_core.capture_source(source, request, owner)` で呼び出します。Python の実装がない種類（デモデバイス）は、`src/wireskein/sources/` の下にそれを呼び出すモジュールを置きます。

## 3. ほかの 2 つのタイプのデバイス

**サンプルを内蔵メモリーに貯めるデバイス**（高速に取り込み、後で読み出す）: `Caps::memory` に、メモリーのバイト数（分からなければ None）、何チャンネルの 1 サンプルをどうパックするか（`sample_bits`）、チャンネル数ごとのサンプリングレート、プリトリガーのサンプルを残せるかを書きます。`Caps::check` は、`samples × segments` が `MemoryCaps::samples_for(lines)` を超える要求と、残せないプリトリガーを拒否します。`capture` はデバイスをアームし、トリガーとその後のサンプルを待ち（`Ctl` に `Stage::Taking` を伝え、`Ctl::stop` で早めに停止）、その後メモリーを同じ処理の流れで読み出します。読み出しには `Inlet::put` を使い（デバイスがホストを待つので何も失われません）、進捗は `Stage::Reading` で、`of_bytes` はメモリーの大きさです。デモデバイスの `type=memory`（読み出しを遅くするには `read=BYTES_A_SECOND`）はまさにこの動作をし、そのテストでトリガーのサンプル、プリトリガー、両方の段階を確かめています。

**開くたびにファームウェアや FPGA のコンフィギュレーションの転送が必要なデバイス**（FX2 や FX3、FPGA のロジックアナライザー）: こうしたファイルはメーカーのもので、WireSkein には同梱しません。ドライバーはそれぞれのファイルを `Caps::firmware`（`FirmwareNeed`: ファイル名、何のファイルか、ユーザーが入手できる場所、メーカーのアプリケーションがインストールする場所）に書き、`open` の中で `driver::find_firmware(kind, need)` を使って探します。探す順は、`WIRESKEIN_FIRMWARE_<KIND>`（ファイルかそのディレクトリ）、`WIRESKEIN_FIRMWARE_DIR`、WireSkein の種類ごとのディレクトリ（Linux は `~/.config/wireskein/firmware/<kind>/`、macOS は `~/Library/Application Support/...`、Windows は `%APPDATA%\wireskein\firmware\<kind>\`。`WIRESKEIN_CONFIG_DIR` やポータブル版の `wireskein-config` フォルダがあれば、その中の `firmware/<kind>/`）、最後にメーカー自身の場所です。どこにも見つからなければ、エラーメッセージで、何のファイルか、どこで入手できるか、探したすべての場所、設定すべき環境変数を示します。ユーザーが持っているファイルを別のプログラムが転送してよいかどうかは、頼る前にメーカーの利用条件で確かめてください。デモデバイスの `firmware=FILE` で、探索とエラーの動作を試せます。

## 4. デバイスの通信を観察してプロトコルを書く

多くのメーカーのホストソフトウェアや、そのデバイス向けのコミュニティ製ドライバーは GPL です。WireSkein は MIT ライセンスなので、ドライバーはそのデバイスの GPL のコードを **読まず、コピーせず、横に置いて見ながら書くこともせず** に作ります。プロトコルはメーカーのアプリケーションとデバイスの通信を観察して把握し、ドライバーはそのコードを読んでいない人がその観察メモから書きます。

1. **通信を記録する**（Linux の usbmon と Wireshark）:
   ```
   sudo modprobe usbmon
   lsusb -d 1a86:5537          # バス番号とデバイス番号（Bus 003 Device 007）
   sudo wireshark -i usbmon3 -k   # または: sudo tshark -i usbmon3 -w run.pcapng
   ```
   デバイスでフィルターします（`usb.device_address == 7`）。メーカーのアプリケーションを（Linux 上で、またはデバイスをパススルーした Windows の VM で）動かし、1 回に 1 つの操作だけを行って、それぞれの時刻を控えます。接続、オープン、設定を 1 つだけ変更（サンプリングレート、次にチャンネル、次にしきい値、次にトリガー）、短い取り込みの開始、停止、クローズです。手順ごとに別のファイルに記録します。
2. **記録から読み取る**:
   - **検出**: VID:PID、シリアル番号の文字列、インターフェースとエンドポイント（`lsusb -v`）
   - **オープン**: control 転送（`bmRequestType`、`bRequest`、`wValue`、`wIndex`、データ）とファームウェアのアップロード（接続後の長い書き込みの連続、デバイスの再列挙）
   - **設定**: サンプリングレートだけ、チャンネルだけ、しきい値だけを変えたときに変わるバイト。サンプリングレートの表し方（基準クロックの分周比か）
   - **開始と停止**: コマンドと、デバイスの応答
   - **データ**: bulk IN エンドポイント、転送サイズ、サンプルのパックのしかた（既知の信号、たとえば周波数の分かっているプローブ自身の方形波を 1 チャンネルに入れ、ほかは Low に固定して取り込み、バイト列の中からその周期を探す）、転送ごとのヘッダーやカウンター（転送の欠落が分かる）、終わりの形
   - **エラー**: ホストが遅すぎるとき（ディスクを外す、CPU に負荷をかける）に何が起きるか。デバイスは停止するのか、ギャップに印を付けるのか、黙って捨てるのか
3. **メモを書く**: `docs/instruments/<device>-protocol.md` に、メッセージごとのフィールド、観察したこととその確かさ、元にした記録（名前、日付、アプリケーションのバージョン）を書きます。生の記録はリポジトリに入れません（アップロードされるメーカーのファームウェアやシリアル番号を含むため）。日付とアプリケーションのバージョンを付けて、ベンチのデータの保管場所に残し、メモに必要なバイトだけを引用します。
4. **ドライバー** は、メーカーのコードもどの GPL ドライバーのコードも読んでいない人が、メモだけから書きます。その代替の受信側のテスト（§2 の 7）では、メモに書かれたバイトを渡します。メモで決まらないことは、そうしたコードで調べるのではなく、記録を取り直して確かめます。

## 5. sigrok-cli とそのフォーク

`sigrok:`（`crates/wireskein-sources/src/sigrok.rs`、Python では `src/wireskein/sources/sigrok.py`）は、sigrok-cli のプログラムを別プロセスとして実行し、sigrok が対応する任意のデバイスから取り込みます。sigrok のものは何もリンクせず、そのコマンドラインと、それが書き出す `.sr` だけが取り決めのすべてです。PATH 上の `sigrok-cli`（なければ、インストーラーが置く場所: Windows は Program Files の `sigrok\sigrok-cli`、macOS は Homebrew と MacPorts の `bin`、ほかに `~/.local/bin`）のほかに、特定の種類のデバイス向けにビルドされたフォーク（独自のドライバーを持つメーカー版の libsigrok と、別の名前のコマンドライン。たとえば `wch-ch32h417-libusb` を持つ `u3logicanalyzer-cli`）をフルパスで追加できます。

- デスクトップアプリでは、「設定」→「デバイス」で、パスと名前（既定はファイル名）を入れて「追加」します。
- または、ツールのファイル `<config>/wireskein/sigrok-cli.json`（`WIRESKEIN_CONFIG_DIR` やポータブル版の `wireskein-config` があればその中）（アプリが書き込むもの: `{"tools": [{"name": "u3", "path": "/opt/U3LogicAnalyzer/u3logicanalyzer-cli"}]}`）か、`WIRESKEIN_SIGROK_CLI`（PATH と同じ区切り文字で並べ、それぞれ `NAME=PATH` か `PATH`）で指定します。

コマンドライン、Python、アプリはどれも同じツールの設定を読みます。`--list`（とアプリのデバイス一覧）は、それぞれのツールでスキャンし、見つかったデバイスは `sigrok:SPEC?cli=NAME` になります。ソースは `sigrok:DRIVER[:KEY=VALUE...][?cli=NAME|PATH]` で、`cli` がなければ、ドライバー一覧（`-L`）に DRIVER を含む最初のツールを使います。デバイスの能力は `-d DRIVER --show` から読みます（チャンネル、サンプリングレート、トリガー、プリトリガーのための capture ratio、`--threshold` のための `voltage_threshold` の段階）。取り込みはワンショットです（`--samples N`）。要求より少ないサンプルしか届かなければデータ欠落（取り込みは失敗し、届いた分は残す）になり、来ないトリガーはタイムアウトになります。取り込みの `meta.probe` にはツールの名前（`sigrok_cli`）とコマンドラインを記録し、ホストのパスは記録しません。

デバイスについての注意: fx2lafw はボードを開くたびにファームウェアを転送し、ボードは別の USB アドレスで再接続されます（`conn=` が変わる）。ボードを 1 枚だけ接続している場合は、ソースに `conn` を付けないでおいてください。Kingst LA2016 には 0.5.2 より新しい libsigrok（その `kingst-la2016` ドライバー）と、メーカーのアプリケーションから取り出したファームウェアが必要です。古い sigrok-cli では認識されません。

## 6. 機種別: 直接取り込めるか

2026-12-30 に、公開されている資料（sigrok の wiki、メーカーのページとマニュアル、README）で確かめたものです。このうち、WireSkein から実機で試したのは OEP プローブと FX2 のボードだけです（Saleae、オシロスコープ、PicoScope、Digilent、Ikalogic、Power Profiler Kit、測定器については §7〜§13）。「直接」とは、ファイルを手で保存せずに `wireskein capture` やアプリから取り込めることです。

### 6.1 いま取り込めるもの

| 機種 | 使うもの | 注意 |
| --- | --- | --- |
| OEP プローブ（ESP32-P4、CH32H417 など） | `oep:` | なし |
| Saleae Logic 8、Pro 8、Pro 16 | `saleae:` | 自動化サーバーを有効にした Logic 2 か、画面のない公式サーバーを動かしておく（§7）。サーバーの模擬デバイスで確認済み。実機ではまだ試していない |
| Saleae Logic MSO | `saleae:` | 画面のない公式サーバーを動かしておく（§7）。Logic 2 からは使えない。代役のサーバーでだけ確認 |
| LAN か USB につないだ RIGOL、Siglent、Keysight、Rohde & Schwarz、Tektronix、Teledyne LeCroy のオシロスコープ（対応するシリーズは §8） | `scope:` | USB では VISA ライブラリーか、Linux に入っているドライバーを使う（§8）。プログラミングマニュアルに沿って作ったもの。実機ではまだ試していない |
| PicoScope 2000 / 3000 / 3000E / 4000 / 4000A / 5000 / 6000 / 6000E シリーズ。A API より前の古い機種も。4444、5203、5204 を除く | `picoscope:` | メーカーの PicoSDK を入れておく（§9）。公開されているプログラマーズガイドと、Pico が公開している Python 用ラッパーに沿って作ったもの。実機ではまだ試していない |
| Digilent Analog Discovery（初代 / 2 / 3）、Digital Discovery、Analog Discovery Pro（ADP3000 系など） | `digilent:` | WaveForms を入れておく（§10）。ライブラリーのヘッダーファイルと、Digilent が公開しているサンプルに沿って作ったもの。実機ではまだ試していない |
| Ikalogic SP209、SP259、SP1000G、SQ シリーズ | `ikalogic:` | ScanaStudio 6 か、そのサーバーを起動しておく（§11）。メーカーが公開しているプロトコルに沿って作ったもの。サーバーでも実機でもまだ試していない |
| Nordic Power Profiler Kit II | `ppk2:` | 入れるものはない（§12）。ボードの消費電流と、8 本のデジタルの線。通信の仕様は公開されていないので、公開されているプログラムの動きを調べて作ったもの。実機ではまだ試していない |
| シリアルポートのマルチメーター、安定化電源、電子負荷。XY-FZ25 / FZ35、OWON XDM1041 / XDM1241、Metex、UNI-T UT61E、FS9721 か DTM0660 のチップの機種、Riden RD6006 と、自分で定義を書いた機種 | `meter:` | 入れるものはない（§13）。ときどき来る値を、次の値まで続けて記録する。メーカーや利用者が公開している説明から作ったもの。実機ではまだ試していない |
| FX2 の 8ch / 16ch ボード、WeAct Logic Analyzer V1、初代 Saleae Logic | `sigrok:`（配布中の 0.7.2） | Windows ではドライバーを Zadig で入れ替える |
| Saleae Logic16 | 同上 | ファームウェアを古い Saleae のアプリから取り出す |
| Saleae Logic Pro 16（メーカーのソフトなしで使う場合） | 同上（sigrok では「実験的」） | 同上。2022 年以降の個体で動くかは不明 |
| DSLogic の初代、Pro、Basic、旧 Plus | 同上 | sigrok のスクリプトでファイルを取得する |
| Hantek 4032L、Sysclk LWLA / SLA5032、ASIX SIGMA、ZeroPlus LAP-C、Ikalogic ScanaPLUS、ChronoVu LA8 / LA16、LeCroy LogicStudio | 同上 | Sysclk と LeCroy はメーカーのソフトからファイルを取り出す（LWLA1034 は不要） |
| SUMP を話すもの: Openbench Logic Sniffer、Bus Pirate 5 / 6、ESP32 や RP2040 の SUMP 対応ファームウェア | 同上（`ols` ドライバー、`conn=` にシリアルポート） | Openbench の 200 MHz と圧縮は使えない |
| Sipeed SLogic Combo 8 / 16U3 / 32U3 | メーカーの sigrok-cli を §5 のとおりパスで足す | 16U3 / 32U3 は、対応する版のファームウェアが必要 |
| WeAct Logic Analyzer V2（元のファームウェア） | 同上（`u3logicanalyzer-cli`） | OEP のファームウェアなら `oep:` |
| Kingst LA1010 / 1016 / 2016 / 5016 / 5032 | 開発版（nightly）の sigrok-cli をパスで足す | ファームウェアを Linux 版の KingstVIS から取り出す。LA1010 の低いレートと LA5016 の 500 MHz は、うまく動かないという報告がある |
| sigrok-pico（Raspberry Pi Pico）、GreatFET | 開発版の sigrok-cli をパスで足す | Pico は専用のファームウェアを書く |

DSLogic U3Pro16 / U3Pro32 は、有志の libsigrok を自分でビルドすれば同じ形で使えます。

### 6.2 まだ取り込めないが、公開された手段があるもの

| 機種 | 公開されている手段 | ドライバーを作るときの注意 |
| --- | --- | --- |
| PicoScope 4444 / 5203 / 5204 | PicoSDK | 4444 は、つないだプローブで入力の種類が変わる。5203 と 5204 はガイドが配布されなくなっていて、値の上限を確かめられない |
| ADALM2000 | libm2k（LGPL） | C++ と Python 向けだけで、C から呼べる口がない。libiio だけで取るのに要る情報（デバイスや設定の名前、サンプルを電圧に直す式）は公開資料にない |
| Acute TravelLogic など | メーカーの SDK か、起動中のアプリへの gRPC | 生のデータで受け取れるかは未確認 |
| ほかのオシロスコープ（R&S の RTO や MXO、Keysight の Infiniium など） | プログラミングマニュアルにある SCPI | シリーズごとに命令が違うので、`scope:` に 1 つずつ足していく。この 3 つは、マニュアルを見るのに会員登録が必要で、まだ確かめられていない |

### 6.3 直接の手段が見つからないもの

| 機種 | 代わりの方法 |
| --- | --- |
| 新しい DSLogic Plus（2023 年ごろから。USB の ID が `2a0e:0030` か `2a0e:0034`） | 配布中の sigrok-cli では動かない。`0034` には、sigrok にまだ入っていない変更の提案がある |
| DSLogic U2Basic / U2Pro16 | DSView で保存したファイルを開く |
| LeCroy のデジタルの線 | アナログは読める（§8）。デジタルは、オシロスコープで保存したファイルを開く |
| GW Instek のデジタルの線 | アナログは読める（§8）。デジタルは、オシロスコープで保存したファイルを開く |

ファイルから開くだけなら、機種によらず [アプリの使い方](app.ja.md#4-記録を開く) の形式が使えます。

## 7. Saleae（公式の自動化サーバー経由）

`saleae:`（`crates/wireskein-sources/src/saleae.rs`）は、Saleae が公開している自動化サーバーを通して、Saleae のロジックアナライザーから取り込みます。Saleae が Apache-2.0 で公開しているインターフェースの定義に沿って gRPC で指示し、サーバーが書き出したバイナリのファイルを読みます。Saleae のソフトは WireSkein に含まれず、WireSkein がサーバーを起動することもありません。同じパソコンで、次のどちらかを動かしておいてください。

- **Logic 2**: 設定（Preferences）を開き、いちばん下の自動化サーバーを有効にします（`--automation` を付けて起動しても同じです）。
- **画面のないサーバー**: `pip install logic2-automation` で入れ、その中の `logic_automation_server` を動かします。

デバイスは `saleae:シリアル番号` として一覧に出ます。`saleae:` だけなら、最初の 1 台を使います。

```bash
wireskein capture --list --source saleae
wireskein capture --source saleae: --channels SCL=D0,SDA=D1 --rate 10M --samples 1M --trigger SDA:fall -o i2c.wireskein
```

| | |
| --- | --- |
| チャンネル | `D0`〜。電圧として取るなら `A0`〜（`--analog V=A0 --analog-rate 1M`） |
| レート | 選んだチャンネルに対して Saleae のソフトが用意しているものだけ。ほかの値では取り込みを断られ、Saleae 側のメッセージがそのまま出ます |
| トリガー | デジタルの線の `rise` か `fall`。トリガーの前も残せます。すぐに探し始めるので、早く来たときは前の部分が短くなります |
| しきい値（Pro） | `--threshold` に 0.6、0.9、1.65。Saleae の設定の 1.2 V、1.8 V、3.3 V にあたります |
| ストリーム | `--mode stream --duration 10s`。サンプルは終わってからまとめて届くので、取り込み中の波形の表示とソフトウェアトリガーは使えません |
| メモリー | 取り込み中のサンプルは Saleae のソフトの中に貯まります。バッファーがいっぱいになると、長さを決めた取り込みはそこで終わり、止めるまでの取り込みは始めの部分が消えます。どちらも失敗として扱い、そう表示します。バッファーの大きさは `buffer_mb`（アプリでは「デバイスの設定」の「バッファー」）で変えられます |
| ポート | 10430。変えるときは `saleae:シリアル番号?port=N` か `WIRESKEIN_SALEAE_PORT` |
| 設定 | シリアル番号の後ろに `&` でつないで書きます: `saleae:シリアル番号?buffer_mb=4000` |

**Logic MSO**（画面のないサーバーからだけ使えます）。オシロスコープの入力を、電圧、デジタルの線、またはその両方として取り込めます。ポートにつないだロジックプローブの線も同時に取れます。

```bash
wireskein capture --source "saleae:シリアル番号?range_v=5&offset_v=1.65" --channels SCL=P0.0,SDA=P0.1 --analog V=A0 --rate 100M --analog-rate 12.5M --samples 1M --trigger SDA:fall -o both.wireskein
```

| | |
| --- | --- |
| チャンネル | `A0`〜`A3` は入力の電圧。`S0`〜`S3` は同じ入力をデジタルにした線。`P0.0`、`P0.1`〜は、ポート 0 のロジックプローブの 0 番、1 番〜の線。一覧には、つながっているプローブの分だけ出ます |
| レート | `--rate` は、デジタルの線の変化をどの細かさで残すかです（デバイスは自分のクロックで取ります）。`--analog-rate` は、デバイスの最高レートを整数で割った値にします。25 MS/s（USB 2 では 2.5 MS/s）までは流しながら取り、それより速いと、デバイスのメモリーに入る長さまでです。入りきらないときは、取れる長さがメッセージに出ます |
| しきい値 | `--threshold`。指定しなければ 1.65 V。`S` の線と、1 本の線で測るプローブに効きます。2 本の差で測るプローブは、その 2 本を比べます |
| トリガー | デジタルの線の `rise` か `fall`。電圧でもかけられます: `--trigger V:rise:1.2` |
| 設定 | `range_v`（10。入力できる電圧の幅）、`offset_v`（2.5。その真ん中の電圧）、`probe`（10。プローブの減衰比）、`ac`、`bandwidth_limit` |

**確認の範囲**: MSO は、公開されているインターフェースの定義から作った代役のサーバーでだけ試しました。ほかの機種は、Saleae の公式サーバー（画面のないもの、2.4.51）と、その模擬デバイス（Logic 8、Pro 8、Pro 16）で試しました。1 回の取り込み、手前のサンプルを残すトリガー、連続取り込み、電圧、しきい値、使えないレートの断り方までです。Logic 2 と実機では、まだ試していません。うまく動かないときは、表示されたメッセージを添えて報告してください。

## 8. LAN や USB につないだオシロスコープ

`scope:`（`crates/wireskein-sources/src/scope.rs`）は、メーカーのプログラミングマニュアルにある命令（SCPI）を使って、オシロスコープの波形をネットワークか USB 経由で読みます。設定はオシロスコープ側のものをそのまま使います。使うチャンネル、電圧の目盛り、時間軸、メモリーの長さ、トリガーは、ふだんどおりオシロスコープの画面で合わせておいてください。WireSkein は 1 回だけ取り込みを始め、終わったらオシロスコープのメモリーから読み出します。

```bash
wireskein capture --source scope:192.168.1.50 -o wave.wireskein              # 新しく 1 回取る。オンのチャンネル全部
wireskein capture --source "scope:192.168.1.50?read=held" -o wave.wireskein  # いまオシロスコープに残っている波形を読む
wireskein capture --source scope:192.168.1.50 --analog SCL=CH1,SDA=CH2 -o i2c.wireskein
wireskein capture --source scope:usb -o wave.wireskein                       # USB につないだもの
```

**LAN の場合**: アドレスは、オシロスコープのネットワークの設定画面に表示されるものです。アプリでは、デバイスとしてソース（`scope:192.168.1.50`）を直接入力します。

**USB の場合**: オシロスコープの USB デバイス端子（背面にある四角い端子。USB メモリー用の端子ではありません）と PC をつなぎます。USB の計測器が 1 台だけなら `scope:usb`、何台かあるときは `scope:usb:シリアル番号` と書きます。シリアル番号は `wireskein capture --list --source scope` で分かり、アプリではデバイスの一覧から選べます。一覧には、計測器用の USB の規格（USBTMC）で話すものがすべて出るので、電源装置なども並びます。対応するオシロスコープでなければ、開いたときに断ります。通信には次のものを使います。

| | |
| --- | --- |
| Windows、macOS | 計測器のメーカーが配布している VISA ライブラリー（NI-VISA、Keysight IO Libraries、R&S VISA など）。標準と違う場所に入れたときは、そのファイルを環境変数 `WIRESKEIN_VISA` に書きます |
| Linux | カーネルに入っているドライバー `usbtmc` を使うので、何も入れなくて構いません。ただし、ドライバーが作るファイル（`/dev/usbtmc0` など）は、はじめは root しか使えません。下のルールを置くと、PC の前にいるユーザーが使えるようになります。VISA ライブラリーがあれば、そちらも使います |

```
# /etc/udev/rules.d/60-usbtmc.rules に書き、sudo udevadm control --reload を実行してから、つなぎ直す
SUBSYSTEM=="usbmisc", KERNEL=="usbtmc*", TAG+="uaccess"
```

VISA の名前をそのまま書くこともできます。GPIB など、VISA でしか届かない機器に使います（`scope:GPIB0::7::INSTR`）。

| | |
| --- | --- |
| チャンネル | `CH1`〜は電圧として取ります（`--analog`）。ロジック入力のある機種では `D0`〜も使えます（`--channels`）。オシロスコープでオンにしてあるものだけです |
| レートと長さ | オシロスコープの設定のとおり。`--rate` と `--samples` を省くと、その値を使い、使った値を表示します。`--samples` を付けると、先頭からその数だけを残します |
| トリガー | オシロスコープに設定したもの。待つ時間は `--timeout` で決めます。トリガーの位置は記録に残ります |
| 終わったあと | オシロスコープは止まったままで、波形も残っています |
| 電圧の細かさ | 8 ビット。8 ビットを超える Siglent と、R&S、LeCroy、Tektronix の 4 / 5 / 6 Series は、すべてのビットを読みます。GW Instek は、オシロスコープが送ってくる細かさ（1 目盛りが 25 段）です |
| ポート（LAN） | 5025、5555（RIGOL）、4000（Tektronix）、1861（LeCroy）の順に試します。ほかは `scope:ホスト:ポート`。LeCroy を 1861 以外のポートで使うとき（トンネル経由など）は `?by=vicp` を付けます。GW Instek のポートはオシロスコープ側で決めるので、いつも書きます |

対応するオシロスコープ:

| メーカー | シリーズ | 注意 |
| --- | --- | --- |
| RIGOL | DS1000Z / MSO1000Z、MSO5000、DHO800 / 900 | ロジックアナライザー機能がオンなら、ロジック入力は 16 本すべてオンとして扱います |
| Siglent | SDS800X HD、SDS1000X HD、SDS2000X Plus / HD 以降。それより前の SDS1000X-E、SDS1000X、SDS2000X、SDS2000X-E | なし |
| Keysight | InfiniiVision の 1000 X、2000 X、3000 X、4000 X シリーズ | 時間軸は通常のモード（ズームやロールでない）、取り込みはピーク検出以外にする |
| Rohde & Schwarz | RTB2000、RTM3000 | 取り込みをエンベロープ以外にする。画面に出ている範囲を、サンプルを間引かずに読みます |
| Tektronix | 2 / 4 / 5 / 6 Series MSO、6 Series LPD、3 Series MDO、MDO3000、MDO4000、MSO / DPO4000B | ネットワークの設定で *Socket Server* をオンにし、プロトコルを *None* にする。2 Series は、デジタルチャンネルがオンなら、ロジック入力は 16 本すべてオンとして扱います。4 / 5 / 6 Series では、ロジックプローブが入力を 1 つ使います。入力 1 の線は `D0`〜`D7`、入力 2 の線は `D8`〜`D15` と続きます |
| Teledyne LeCroy | MAUI の画面を持つ WaveSurfer、HDO、WaveRunner、WavePro、WaveMaster | リモート制御を *TCP/IP (VICP)* にし、サンプリングはリアルタイム、シーケンスモードはオフにする。ロジック入力は読めないので、ファイルに保存して開きます。いまの設定で一度トリガーがかかっている必要があります。T3DSO、WaveJet、WaveAce シリーズには対応していません |
| GW Instek | GDS-1000B と、同じ命令に答えるもの | インターフェースの設定で「ソケットサーバ」をオンにし、そこで決めたポートを使います（`scope:192.168.1.50:3000`）。レートを答える命令がないので、取り込み前に表示するレートは時間軸とメモリーの長さから求めた値です。記録には、サンプルに付いてくる正しい値が入ります |
| Hantek | MPO6000、DPO6000 | 時間軸は YT モード、取り込みはピーク検出以外にする。ロジック入力 `D0`〜`D3` はオシロスコープの D10〜D13、`D4`〜`D7` は D20〜D23、`D8`〜`D11` は D30〜D33、`D12`〜`D15` は D40〜D43 です。つなぎ方は USB を勧めます。LAN で届かないときは、VISA ライブラリーを入れて `scope:TCPIP0::192.168.1.127::INSTR` のように書きます |

これ以外の機種は、機種名を表示して断ります。波形をファイルに保存して開いてください（[読める形式](app.ja.md)）。

アナログのチャンネルに出ているバスは、ほかの電圧の記録と同じように読めます。しきい値はサンプルから見つけます。

**確認の範囲**: 上のシリーズのプログラミングマニュアルから作った代役で試験しています。実機ではまだ試していません。送られてきたデータがマニュアルと違うと分かったときは、誤った波形を出さずに、メッセージを表示して失敗します。最初の 1 回は、オシロスコープの画面と見比べてください。

Hantek のマニュアルには、サンプルの値を電圧に直す方法がはっきり書かれていません。そこで WireSkein は、オシロスコープ自身が測った最大と最小の電圧（VMAX、VMIN）に合う読み方を選びます。どれも合わなければ、両方の電圧を表示して失敗します。ロジック入力には、このような確かめ方がありません。最初の 1 回は、線の並びも画面と見比べてください。

うまく読めないときや、一覧にない機種を足してほしいときは、`--report report.zip` を付けて取り込み、[報告書](device-report.ja.md)を送ってください。オシロスコープとのやり取りが入っているので、実機がなくても直せます。

## 9. PicoScope（PicoSDK を通して）

`picoscope:`（`crates/wireskein-sources/src/picoscope.rs`）は、USB でつないだ PicoScope から取り込みます。Pico Technology が配布しているライブラリー、PicoSDK を呼び出して使います。WireSkein には入っていないので、先に[メーカーのダウンロードページ](https://www.picotech.com/downloads)から入れてください（WireSkein と同じ 64 ビット版）。PicoScope のアプリは起動しなくて構いません。起動しているとそちらが機器を使うので、閉じてから取り込みます。

```bash
wireskein capture --list --source picoscope
wireskein capture --source picoscope: --channels SCL=D0,SDA=D1 --rate 10M --samples 1M --trigger SDA:fall --pretrigger 1000 -o i2c.wireskein
wireskein capture --source "picoscope:?A=5&B=0.5" --analog TX=A,NOISE=B --rate 50M --samples 500k -o wave.wireskein
wireskein capture --source picoscope: --analog TX=A --rate 1M --mode stream --duration 10 -o long.wireskein
wireskein capture --source picoscope: --analog V=A --rate 10M --samples 2k --trigger V:rise:1.5 --pretrigger 500 --mode repeat --segments 100 -o each.wireskein
```

**最初の 1 回。** 次の順に進めると、うまくいかないときに原因がわかります。

1. PicoSDK を入れ、PicoScope をつなぎ、PicoScope のアプリを閉じます。
2. `wireskein capture --list --source picoscope` で、シリーズとシリアル番号が出るのを確かめます。見つからなければ、考えられる理由を表示します。
3. `A` に信号をつなぎ、`wireskein capture --source picoscope: --analog TX=A --rate 1M --samples 5k -o first.wireskein` を実行します。プローブのスイッチが 10x なら、`--source "picoscope:?probe=10"` と書きます。スイッチの位置は機器からは分からないので、書かないと電圧が 10 分の 1 で記録されます。
4. 同じ信号を PicoScope のアプリでも見て、電圧と時間が合うかを比べます。

| | |
| --- | --- |
| チャンネル | `A`〜`D`（8 入力の機種は `H` まで）は電圧として（`--analog`）、MSO の `D0`〜`D15` はロジックとして（`--channels`）取ります。6000E では MSO ポッドの線で、`D0`〜`D7` が 1D0〜1D7、`D8`〜`D15` が 2D0〜2D7 です。両方を同じクロックで取るので、時刻がそろいます |
| 機種 | 型番では、2104〜2208、3204〜3206、3224、3424、3425 と、その後の 3000 シリーズすべて、4223〜4227、4262、4423、4424、4000A（4444 を除く）、5000 は末尾に文字が付くもの（5242A 以降）、6402〜6407、6000E です。PicoSDK のライブラリーは世代ごとに分かれていますが、`picoscope:` が合うものを自分で選びます |
| レンジ | 既定は ±5 V です。`?range=10` で全部、`?A=0.5` でそのチャンネルだけを変えます（0.01、0.02、0.05、0.1、0.2、0.5、1、2、5、10、20、50。100 と 200 が使える機種もあります。どれが使えるかは機種によります）。6407 は ±0.1 V だけです。レンジを超えた電圧はそこで切れます。コマンドラインでは、取り込みの後にそう表示します |
| プローブ | 既定は 1x です。10x のプローブなら、`?probe=10` で全部、`?probe_A=10` でそのチャンネルだけを変えます（1、10、20、100、1000）。電圧はプローブの先端での値で記録し、トリガーの電圧も先端での値で書きます。レンジは入力そのものの値です。±5 V は、10x のプローブの先端では ±50 V にあたります。3.3 V や 5 V の信号を 10x のプローブで見るなら、`?probe=10&range=1`（先端で ±10 V）にすると細かく測れます |
| 結合 | 直流まで取る DC です。`?coupling=ac` で交流だけにします。3000E、6000、6000E では、`?coupling=dc50` で 50 Ω の入力にもできます（6000 では ±5 V まで。6407 は 50 Ω だけです） |
| 値のビット数 | 機種によります（8 ビット。高分解能の機種は 12〜16 ビット）。機種によっては、`?bits=12` のように書くと細かくできます（5000 は 12、14、15、16、6000E は 10 と 12、3000E は 10）。その分、レートは下がり、同時に使えるチャンネルも減ります（5000 では、15 ビットで 2 チャンネル、16 ビットで 1 チャンネルまで） |
| しきい値（ロジックの線） | `--threshold` に -5〜5 V。省くと 1.5 V で、3.3 V と 5 V のどちらのロジックでも使えます |
| レート | 機器が持つクロックのうち、指定にいちばん近いもの。実際の値は取り込みの後に表示します。上限は、使うチャンネルの数で下がります |
| ワンショットの長さ | 機器のメモリーに入るだけ。入らなければ、入る数を示して断ります。2204A と 2205A は数千サンプルしか入りません。ほかは百万サンプル以上入ります |
| トリガーごとに繰り返す | `--mode repeat --segments 100` で、トリガーのたびに 1 回ずつ、100 回分を 1 つの記録に取ります。ロジックも電圧も取れます。次の回までの隙間はごくわずかで（機種によりますが、マイクロ秒ほど）、たまにしか起きない短い現象を集めるのに向きます。機器のメモリーは回数で分け合います。5000、6000E、3000E では、トリガーからトリガーまでの時間も記録に残ります。ほかの機種（3405D など）は時間を知らせないので、その旨をコマンドラインに表示します。`--timeout` の間トリガーが来なかったときや、途中で止めたときは、それまでに取れた分を残します。2104〜2205A、3204〜3206、3224、3424、3425 では使えません |
| ストリーム | `--mode stream` で、PC へ送りながら取り続けます。ロジックはディスクに空きがある限り、電圧は 1 回に 512 MB まで（1 チャンネルなら 8 ビットで約 5 億、それより細かい機種で約 2 億 6 千万サンプル）です。レートの上限は世代で決まり、使うチャンネルで分け合います。1 チャンネルでは、2000A で 31.25 MS/s、3000 と 5000 で 125 MS/s、4000A で 160 MS/s、2204A と 2205A で 1 MS/s です。実際に通るレートは、機種、USB、PC によってこれより低くなります。USB 2.0 の機種（5242A〜5444B など）や USB 2.0 の端子につないだときは、1 チャンネルで 31.25 MS/s ほどまでです。`--trigger` は使えず、すぐに始まります |
| トリガー | 線 1 本のエッジかレベル。電圧のチャンネルでは `--trigger A:rise:1.5` のように電圧も書きます。`--pretrigger` でその前も残します。3000 シリーズの MSO でロジックの線をトリガーにできるのは、3000D だけです。2104〜2205A、3204〜3206、3224、3424、3425 のトリガーはエッジだけです |

ストリームで失われたサンプルは、欠損として知らせます。ただし、PicoSDK は途中の抜けをほとんど知らせないので、WireSkein は届いた数と経った時間を比べて確かめます。わずかな抜け（0.25 秒分と、長さの 0.1 % を足した分まで）はわからないことがあり、抜けた場所を示せないこともあります。欠損が出たら、レートを下げるか、チャンネルを減らしてください。

4 チャンネルの機種（3405D など）は、USB だけで動かすと `C` と `D` が使えないことがあります。4 本とも使うときは、付属の電源をつないでください。

アプリでは、デバイスの一覧に出ます。レンジ、プローブの倍率、結合、ビット数は「デバイスの設定」で選べます。PicoSDK を標準と違う場所に入れたときは、そのライブラリーがあるフォルダを環境変数 `WIRESKEIN_PICOSDK` に書きます。

**確認の範囲**: 公開されているプログラマーズガイドから作った代役のライブラリーで試験しています（3000E はガイドが手に入らなかったので、[Pico が公開している Python 用ラッパー](https://github.com/picotech/pyPicoSDK)から作りました）。実機と本物の PicoSDK では、まだ試していません。

## 10. Digilent（WaveForms を通して）

`digilent:`（`crates/wireskein-sources/src/digilent.rs`）は、Analog Discovery、Digital Discovery、Analog Discovery Pro から取り込みます。Digilent の WaveForms と一緒に入るライブラリー `dwf` を呼び出して使うので、先に [WaveForms](https://digilent.com/shop/software/digilent-waveforms/) を入れてください（WireSkein と同じ 64 ビット版）。WaveForms は起動しなくて構いません。起動しているとそちらがデバイスを使うので、閉じてから取り込みます。

```bash
wireskein capture --list --source digilent
wireskein capture --source digilent: --channels SCL=D0,SDA=D1 --rate 10M --samples 4096 --trigger SDA:fall --pretrigger 200 -o i2c.wireskein
wireskein capture --source "digilent:?CH1=2.5" --channels TX=D0 --analog TX_V=CH1 --rate 5M --samples 4096 -o tx.wireskein
wireskein capture --source digilent: --channels TX=D0,RX=D1 --rate 1M --mode stream --duration 10 -o uart.wireskein
```

| | |
| --- | --- |
| チャンネル | `D0`〜`D15` はロジックとして（`--channels`）取ります。デバイスの DIO0〜DIO15 です。Digital Discovery では、`D0`〜`D23` が DIN0〜DIN23、`D24`〜`D31` が DIO24〜DIO31 です。`CH1`、`CH2` などは電圧として（`--analog`）取ります |
| レンジ | 既定は、デバイスでいちばん広いもの（Analog Discovery 2 では ±25 V）です。`?range=2.5` で全部、`?CH1=2.5` でそのチャンネルだけを変えます（0 V から片側の電圧）。±2.5 V にすると細かく取れますが、3.3 V の信号は途中で切れます。切れたときは、コマンドラインが取り込みの後にそう表示します |
| プローブ | 既定は 1x です。BNC アダプターで 10x のプローブを使うなら、`?probe=10` で全部、`?probe_CH1=10` でそのチャンネルだけを変えます（1、10、20、100、1000）。電圧はプローブの先端での値で記録し、トリガーの電圧も先端での値で書きます。レンジは入力そのものの値です。±2.5 V は、10x のプローブの先端では ±25 V にあたります |
| しきい値 | デバイスで決まっていて、変えられません |
| レート | デバイスのクロック（Analog Discovery 2 では 100 MHz）を整数で割った値のうち、指定にいちばん近いもの。Digital Discovery は、`D0`〜`D7` だけなら 800 MS/s、`D15` までなら 400 MS/s、`D31` までなら 200 MS/s です |
| ワンショットの長さ | デバイスのメモリーに入るだけ。メモリーの分け方が何通りかあるので、WireSkein が入るものを選びます。入らなければ、入る数を示して断ります |
| ストリーム | `--mode stream` で、ロジックだけを、ディスクに空きがある限り取り続けます。通るレートは PC と USB しだいで、数 MS/s です。PC が間に合わずに失われたサンプルは、欠損として知らせます |
| トリガー | 線 1 本のエッジかレベル。電圧のチャンネルではエッジだけで、`--trigger TX_V:rise:1.5` のように電圧も書きます。ロジックと電圧を一緒に取るときも、トリガーは共通です。`--pretrigger` でその前も残します。ストリームはすぐに始まります |

アプリでは、デバイスの一覧に出ます。レンジとプローブの倍率は「デバイスの設定」で選べます。ライブラリーが標準と違う場所にあるときは、そのフォルダかファイルを環境変数 `WIRESKEIN_DWF` に書きます。

**確認の範囲**: ライブラリーのヘッダーファイルと Digilent の公開サンプルから作った、代役のライブラリーで試験しています。実機と本物の WaveForms では、まだ試していません。最初の 1 回は、WaveForms で見た波形と見比べてください。

## 11. Ikalogic（ScanaStudio を通して）

`ikalogic:`（`crates/wireskein-sources/src/ikalogic.rs`）は、SP209、SP259、SP1000G、SQ シリーズから取り込みます。Ikalogic の ScanaStudio 6 が持つサーバーを通すので、先に ScanaStudio を起動してください。画面のない PC では、一緒に入る `scanastudio-server` だけでも使えます。ほかに入れるものはありません。

```bash
wireskein capture --list --source ikalogic
wireskein capture --source ikalogic: --channels SCL=CH1,SDA=CH2 --rate 25M --samples 1M --trigger SDA:fall --pretrigger 1000 -o i2c.wireskein
wireskein capture --source ikalogic:se254 --channels CH1,CH2 --rate 25M --samples 100k -o demo.wireskein
```

最後の例は、ScanaStudio が持つデモ用のデバイスです。機器がなくても、サーバーにつながるかを確かめられます。

| | |
| --- | --- |
| チャンネル | デバイスに書かれた名前から空白を除いたもの（`CH1`、`CHB3`） |
| レート | デバイスが持つレートのどれか。それ以外は、使えるレートを示して断ります |
| 長さ | デバイスが取れる上限をサーバーに聞き、超えるものは断ります。サンプルは取り込みが終わってから届くので、ストリームはありません |
| しきい値 | `--threshold` に電圧で書きます。ロジックレベルが段階式の機種では、レベルの半分の電圧です（1.8 V なら 0.9 V）。省くとデバイスの既定値です。全チャンネルで共通です |
| トリガー | 線 1 本の立ち上がりか立ち下がり。`--pretrigger` で、取り込み全体の 9 割までをトリガーの前に残せます |

取り込みのたびに専用のワークスペース（ScanaStudio のタブ）を作り、終わったら閉じます。使用中のワークスペースには触れません。

サーバーは、この PC のポート 4911 を探します。ほかの場所にあるときは、ソースに `?at=ホスト:ポート` を付けるか、環境変数 `WIRESKEIN_SCANASTUDIO` に `ホスト:ポート` を書きます。このサーバーにはパスワードがありません。ポートに届く人は誰でもデバイスを操作できるので、信頼できるネットワークだけに開いてください。

**確認の範囲**: Ikalogic が公開しているプロトコル（バージョン 11、ScanaStudio 6.0.36）から作った代役で試験しています。本物の ScanaStudio と実機では、まだ試していません。プロトコルのバージョンが違うサーバーには、そのことを示してつなぎません。最初の 1 回は、ScanaStudio で見た波形と見比べてください。

## 12. Power Profiler Kit II

`ppk2:`（`crates/wireskein-sources/src/ppk2.rs`）は、Nordic の Power Profiler Kit II（PPK2）から取り込みます。ボードの消費電流を 1 秒に 10 万サンプル、ロジックポートの 8 本の線と一緒に、同じ時計で記録します。USB のシリアルポートとして動くので、ほかに入れるものはありません。同時に使えるプログラムは 1 つだけです。Nordic の Power Profiler アプリは先に閉じてください。

```bash
wireskein capture --list --source ppk2
wireskein capture --source ppk2: --analog Current=I --channels BUSY=D0 --rate 100k --samples 1M -o sleep.wireskein
wireskein capture --source ppk2: --analog Current=I --analog-rate 1000 --mode stream --rate 100k --duration 1h --channels BUSY=D0 -o hour.wireskein
wireskein capture --source 'ppk2:?source_v=3.3' --analog Current=I --channels BUSY=D0 --rate 100k --samples 300k -o start.wireskein
```

**ボードの電源。** PPK2 の使い方は 2 通りあります。ボードの電源を PPK2 に通して測るか、PPK2 からボードに電源を供給するかです。

| | 配線 | 設定 |
| --- | --- | --- |
| 測るだけ（既定） | ボードの電源を VIN に入れ、VOUT からボードへ | なし。電源はそのまま通り、取り込みが終わっても切れない |
| 電源も供給する | VOUT からボードへ。VIN には何もつながない | `source_v` に 0.8〜5.0 V。電圧が出るのは取り込みの間だけ。`leave_on=true` を付けると出したままにする |

設定はソースの `?` の後ろに書き、複数あるときは `&` でつなぎます（`ppk2:シリアル番号?source_v=3.3&leave_on=true`）。

**ボードに合わない電圧をかけると、壊れることがあります。** WireSkein が電圧を出すのは、ソースかアプリの取り込み画面で `source_v` を指定したときだけです。前回の値を勝手に使うことはありません。測り始めてから電源を入れるので、起動のときに流れる電流も記録に入ります。

| | |
| --- | --- |
| 線 | 電流は `I` で、`--analog` に書く。`D0`〜`D7` は `--channels` に書く。ロジックポートは、専用の VCC ピンにボードの I/O 電圧をつながないと読めない |
| レート | 100 kS/s だけ。`--analog-rate` で、電流の値の数を減らせる（10 万を割り切るレート）。それぞれの値は、その間のサンプルの平均になる。デジタルの線は 100 kS/s のまま |
| 長さ | 電流の値は 1 つの記録に 6000 万個まで。最高のレートで 10 分、1 秒 1000 個なら 16 時間 |
| 範囲 | 1 µA 未満から 1 A まで。5 つのレンジをデバイスが自動で切り替える。切り替えた直後の 3 サンプルはまだ落ち着いていないので、Nordic のアプリと同じように、前後の値をならした値で記録する。`settle=false` で、読んだままの値になる |

デバイスにはトリガーがありません。`--soft-trigger`（例: `BUSY:rise`）を使うと、ソフトウェアで線の変化を待ちます。

**ロジックアナライザーと一緒に使う。** PPK2 の線はバスを読むには遅すぎますが、目印には使えます。電流を知りたい処理の間だけボードの GPIO を High にして、その線を `D0` とロジックアナライザーの両方につなぎます。2 つの記録を、この線で合わせられます。

**データ落ち。** サンプルには 0〜63 の通し番号が付いているので、抜けると分かり、記録はそこで区切られます。ただし、ちょうど 64 の倍数だけ抜けた場合は分かりません。

**確認の範囲**: 電流の値が分かっている代役で試験しています。実機では、まだ試していません。最初の 1 回は、Nordic のアプリの値と見比べてください。

## 13. 測定器（マルチメーター、電源、電子負荷）

`meter:`（`crates/wireskein-sources/src/meter.rs`）は、ときどき値を 1 つずつ送ってくる機器を、シリアルポートで記録します。マルチメーター、安定化電源、電子負荷などです。機器が何を送り、どう尋ねるかは、**定義**という小さなテキストファイルに書いてあります。同じ種類の機器なら、プログラムを書かずに、定義を 1 つ足すだけで増やせます（[書き方](extending.ja.md#6-自分の測定器を足す)）。定義で書けない機器は、値を出力するプログラムを自分で用意すれば読めます（[`readings:`](extending.ja.md#7-自分のプログラムから値を渡す)）。

```bash
wireskein capture --source meter:xy-fz25@/dev/ttyUSB0 --samples 6000 -o load.wireskein
wireskein capture --source meter:owon-xdm@COM5 --analog Voltage --mode stream --rate 100 --duration 10m -o volts.wireskein
wireskein capture --source meter:rd6006@tcp:192.168.1.20:4001 --mode stream --rate 100 --duration 1h -o supply.wireskein
wireskein capture --source meter:./mine.toml@/dev/ttyUSB1 --samples 6000 -o mine.wireskein
```

ソースは `meter:定義@ポート` の形です。ポートはシリアルポートか、ネットワーク越しなら `tcp:ホスト:ポート` です（`ser2net` や Wi-Fi のシリアル変換器など、バイトをそのまま運ぶもの。Modbus TCP ではありません）。

| 定義 | 機器 | 線 | 値の間隔 |
| --- | --- | --- | --- |
| `xy-fz25` | 電子負荷 XY-FZ25、XY-FZ35 | `Voltage`、`Current`、`Charge` | 1 秒 |
| `owon-xdm` | OWON XDM1041、XDM1241、XDM2041 | 測っている量。`Voltage`、`Voltage_AC`、`Current`、`Resistance` など | 約 0.3 秒 |
| `metex-14` | Metex のマルチメーターと、同じ 14 文字を送る他社名の機種 | 同上 | 1 秒 |
| `rd6006` | 安定化電源 Riden RD6006 | `Voltage`、`Current`、`Power`、`Input` | 0.25 秒 |
| `ut61e` | UNI-T UT61E。RS-232 のケーブルか、シリアル変換チップの入ったケーブルでつなぐ（HID のケーブルと UT61E+ は対象外） | 測っている量 | 0.5 秒 |
| `fs9721` | FS9721_LP3 というチップのマルチメーター。Voltcraft VC-820、UNI-T UT60E、TekPower TP4000ZC など | 同上。温度は記録しない | 0.5 秒 |
| `dtm0660` | DTM0660 というチップのマルチメーター。PeakTech 3415 など | 同上 | 0.5 秒 |

- **値は、次の値が来るまで続きます。** 機器の表示と同じです。記録には 1 秒に 100 個の値が入り（`--rate` で 1000 まで）、値が来た時刻は 10 ms の細かさで残ります。機器が測る回数は増えません。
- **値が来なければ、空きになります。** 本来の間隔の 3 倍待っても来ないときと、表示が範囲外（`OL`）のときは、線が途切れます。
- **量ごとに別の線になります。** 記録中にダイヤルを回すと、次の線に続きます。一度も測らなかった線はファイルに入りません。
- **値の時刻**は、このコンピューターに届いた時刻です。機器が測ったのは少し前で、最大で 1 間隔ぶん早くなります。ロジックアナライザーと並べると、どの値がどの 1 秒のものかは分かりますが、どのパルスのものかまでは分かりません。
- **警報**は、定義にあるもの（電子負荷の `OCP`、`LVP` など）を、時刻と一緒に記録の情報に残します。
- 設定は `?` の後ろに書きます。機器の速度が違うときは `?baud=600`、Modbus のアドレスは `?unit=7` です。

ポートは探しません。シリアルポートの先に何がつながっているかは開いてみないと分からず、勝手に開くと別の機器に影響することがあるためです。ポートを書かずに定義だけを渡すと、足りないものを知らせます。

**XY-FZ25 と XY-FZ35。** 基板のシリアルのピン（3.3 V、9600 bps）を、USB シリアル変換アダプターでつなぎます。この定義が切り替えるのは値の送信だけで、負荷のオンとオフは変えません。amazon.co.jp で売られているものなど、一部の個体は、どこにも書かれていない別のプロトコルで話すと報告されています。その場合は、届いた内容を示すエラーで終わります。

**確認の範囲**: 資料どおりに答える代役で試験しています。実機では、まだ試していません。最初の 1 回は、機器の表示と値を見比べてください。

## 14. 報告書を受け取ったら

機器が使えなかった人から届く[報告書](device-report.ja.md)（`--report`、または自動で残ったもの）には、機器とのやり取りが入っています。これを使って、手元にない機器の不具合を直します。

1. **読む。** `python tools/device_report.py show report.zip` で、エラーと、その前後のやり取りが出ます。報告書は知らない人から届くファイルです。展開せずに、この道具で読んでください。
2. **再現する。** `python tools/device_report.py replay report.zip` は、記録された機器の代わりに `127.0.0.1` で待ち受け、同じ問いに同じ答えを返します。表示された `--source` で取り込むと、同じ失敗が起きます。報告書にない問いが来ると、それを表示します。直した後に出る「報告書にない問い」は、その機器がどう答えるか分からない所です。もう一度試してもらう必要があります。
3. **直して、試験に残す。** 代役の試験（`crates/wireskein-sources/src/` の各 `*_tests.rs`）に、報告書にあった答えを足します。公開してよいかを送り主に確かめたものだけを入れます。

| 種類 | 報告書に入るもの | 再現 |
| --- | --- | --- |
| `scope:`、`ppk2:`、`meter:`、`readings:` | 送ったバイトと、届いたバイト | `replay` でできます（`meter:` は、表示の `DEFINITION` を、報告にある定義の名前にします） |
| `picoscope:`、`digilent:` | 呼んだ関数、引数、書き込まれた値、戻り値、読んだサンプル、探したライブラリーの場所 | 試験の代役に、その値を返させます |
| `saleae:`、`ikalogic:` | メーカーのサーバーとのメッセージ | 同上 |
| `sigrok:` | 実行したコマンド、出力、メッセージ | 同じ出力をする代役の `sigrok-cli` で |
| `oep:` | 命令と応答のフレーム（ストリームの本体は入りません） | 同上 |

`--report` で作ったものには、届いたバイトがすべて（64 MB まで）入ります。自動で残ったものは、1 つの返事につき先頭の 1024 バイトだけです。`replay` は、足りない分を 0 で埋めて返します。

**新しいドライバーを書くとき**は、機器との通信を `wireskein_capture::talk` に渡します（`sent`、`came`、`call`、`note`）。シリアルと TCP は `Transport::noted("種類")`、ライブラリーの関数は `library.rs` の `Args` を使えば、それだけで残ります。シリアル番号は、分かった所で `talk::secret` に渡します。渡し忘れると、報告書に番号が残ります。失敗したときに報告書を残すのは、`Registry` の仕事です。
