# tests

[English](README.md)

pytest のテストです。`uv run pytest` で実行します。

| ファイル | 内容 |
| --- | --- |
| `test_*.py` | 機能ごとのテスト |
| `test_oep_virtual_bench.py` | OEP のソースを、oep-client-python の仮想ベンチ（`virtual_bench_serve`、TCP）に実際のリンクでつないで試します。oep-client-python がなければスキップします |
| `test_real.py` と `data/real/` | かつてチェックの不具合を明らかにした実機の取り込みデータ（gzip したサンプルか JSON と、期待値を書いた `manifest.json`）。直した不具合が再発しないことを確かめます |
| `test_p4x_i1.py` と `data/p4x-i1/` | ESP32-P4 のプローブで取った VCD の取り込みデータでの、信号線と周辺機能のチェック。それぞれ、取ったときの設定を同じ名前の JSON に持ちます |
| `test_uart_receiver.py` と `data/uart_truth/` | 受信器と同じように読む uart のチェック: テストの中で作った信号線でのグリッチ、ブレーク、連続するエラー。さらに、OEP のプローブの ESP-IDF の UART ドライバーがフレーミングエラーやパリティエラー、最大 3 % ずれたボーレートで送ったものと、送った内容（`<名前>.truth.json`） |
| `test_examples.py` と `data/examples/` | analyze の例（analysis-format §4）: 取り込みデータと、そこに含まれるバス（`<名前>.truth.json`） |
| `test_bench_oep.py` | 実機の OEP のプローブでの取り込み。`WIRESKEIN_BENCH_OEP=oep://<unit_id>` が設定されていなければスキップします |
| `test_rvswd_long.py` と `data/rvswd_long_truth/` | WCH-LinkE の取り込みデータの RVSWD と SWIO。ch32rv の出力を正解にします。わざと残した悪い取り込みデータもあります（クロックに対してサンプリングレートが低い、ノイズが多い: データの [README](data/rvswd_long_truth/README.md)） |
| `test_knowledge_decl.py` | デバイス定義と EmbedBenchDeviceData の知識の突き合わせ（`tools/knowledge_decl.py --check`）。`WIRESKEIN_DEVICEDATA` がそのクローンを指していなければスキップします |
| `test_degrade.py` | `tools/degrade.py`: 取り込みデータから劣化させたテストデータを、そのシードから同じように作り直せること |
| `demo_run.py` | 不具合を仕込んだ、記録したテスト実行を合成します。`test_verify.py` が使い、単体でも動きます（`uv run python tests/demo_run.py OUT && uv run wireskein verify OUT`） |

推定がどれだけ正しいか（正解付きのコーパスでの正答率）は、ここではなく [eval/](../eval/README.ja.md) で測ります。

## 別のチェックアウト（git の worktree）で同じ数にする

worktree は自分の `.venv` と `target/` を持ちます。両方をそこでビルドするまで、それらを必要とするテストは失敗ではなくスキップになります: 「the Rust core (wireskein._core) not built」（Python パッケージの Rust 部分。`uv sync` でビルドします）と、「wireskein-rs not built」（`tests/test_rust_cli.py`。`target/release` を `target/debug` より先に探します）が付いたものです。これらがない worktree で実行すると passed 約 1300・skipped 約 290 で、元のチェックアウトでは約 1570・23 でした。元のチェックアウトと同じ数にするには、次のようにします。

1. `uv.lock` は git に入っていないので、元のチェックアウトからコピーします。
2. worktree で `uv sync` を実行します（`wireskein._core` を worktree の `.venv` にビルドします。別のチェックアウトの `VIRTUAL_ENV` は、警告を出して無視されます）。
3. `cargo build -p wireskein-cli` を実行します（release ビルドがあるなら `--release` でもビルドし直します: 古いものが先に使われるため）。
4. `uv run --no-sync pytest -m 'not slow' -rs` を実行し、CI の Python 3.13 のジョブと同じく `WIRESKEIN_RUST=none uv run --no-sync pytest -m 'not slow' -rs`（Python の部分だけ）も実行します。

`-rs` は、各テストをスキップした理由を一覧にします。上の 2 つの理由がその中になければ大丈夫です。2026-12-10 には、どちらの実行も passed 1622・skipped 23・deselected 18 でした。この 23 は、ベンチのプローブ（`WIRESKEIN_BENCH_OEP`）、EmbedBenchDeviceData のクローン（`WIRESKEIN_DEVICEDATA`）、wireskein-captures のモニター（`WIRESKEIN_LINKE_MONITOR`）のいずれかが必要なものか、意図してスキップしているもの（Python のエンジンでの読み取り、all モードでの RVSWD / SWIO のレイヤー、バスのない正解）です。
