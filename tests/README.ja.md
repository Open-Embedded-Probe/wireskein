# tests

[English](README.md)

pytest の試験です。`uv run pytest` で実行します。

| ファイル | 内容 |
| --- | --- |
| `test_*.py` | 機能ごとの試験 |
| `test_oep_virtual_bench.py` | OEP の取得元を、oep-client-python の virtual bench（`virtual_bench_serve`、TCP）に実際につないで試す。oep-client-python がなければ飛ばす |
| `test_real.py` と `data/real/` | 実機の記録のうち、照合の不具合を見つけたもの（gzip のサンプルか JSON と、期待を書いた `manifest.json`）。同じ不具合が戻らないことを確かめる |
| `test_p4x_i1.py` と `data/p4x-i1/` | ESP32-P4 のプローブで取った VCD での、線と周辺機能の検査。それぞれ、作ったときの設定を同じ名前の JSON に持つ |
| `test_uart_receiver.py` と `data/uart_truth/` | uart の検査を受信器として読む: グリッチ、break、続けて起きる誤り（試験の中で符号化した線）。OEP のプローブの ESP-IDF の UART ドライバが、フレーミングとパリティの誤り、3 % までずらした速さで送ったものと、送ったもの（`<名前>.truth.json`） |
| `test_examples.py` と `data/examples/` | analyze の例（analysis-format §4）: キャプチャと、それが持つバス（`<名前>.truth.json`） |
| `test_bench_oep.py` | 本物の OEP のプローブで取る試験。`WIRESKEIN_BENCH_OEP=oep://<unit_id>` が無ければ飛ばす |
| `test_rvswd_long.py` と `data/rvswd_long_truth/` | WCH-LinkE の記録の RVSWD と SWIO。ch32rv の出力を正解に。わざと残した悪い記録もある（クロックに対して遅い、ノイズが多い: データの [README](data/rvswd_long_truth/README.md)） |
| `test_knowledge_decl.py` | デバイスの定義と EmbedBenchDeviceData の知識のずれ（`tools/knowledge_decl.py --check`）。`WIRESKEIN_DEVICEDATA` がその clone を指していなければ飛ばす |
| `test_degrade.py` | `tools/degrade.py`: 記録から悪くしたテストデータ。シードから同じものを作れる |
| `demo_run.py` | 不具合を入れた試験の記録を合成する例。`test_verify.py` が使い、単体でも動く（`uv run python tests/demo_run.py OUT && uv run wireskein verify OUT`） |

推定の正しさの評価（正解付きのコーパスでの正答率など）は、ここではなく [eval/](../eval/README.ja.md) で行います。

## 別のチェックアウト（git の worktree）で同じ数にする

worktree には自分の `.venv` と `target/` があります。両方をそこで作るまで、それを使う試験は失敗ではなく skip に
なります: 「the Rust core (wireskein._core) not built」（Python のパッケージの Rust の部分。`uv sync` で作る）と
「wireskein-rs not built」（`tests/test_rust_cli.py`。`target/release` を `target/debug` より先に見る）。これらが無い
worktree では passed 約 1300・skipped 約 290 で、元のチェックアウトの約 1570・23 と違っていました。同じ数にするには:

1. `uv.lock` は git に無いので、元のチェックアウトから写す。
2. worktree で `uv sync`（`wireskein._core` を worktree の `.venv` に作る。別のチェックアウトの `VIRTUAL_ENV` は警告を
   出して使われない）。
3. `cargo build -p wireskein-cli`（release の物があるなら `--release` も作り直す: 古い物が先に使われる）。
4. `uv run --no-sync pytest -m 'not slow' -rs`、CI の Python 3.13 の組と同じに
   `WIRESKEIN_RUST=none uv run --no-sync pytest -m 'not slow' -rs`（Python の部品だけ）も。

`-rs` が skip の理由を並べます。上の 2 つが無ければよい。2026-12-10 には両方とも passed 1622・skipped 23・
deselected 18。23 はベンチのプローブ（`WIRESKEIN_BENCH_OEP`）、EmbedBenchDeviceData の複製（`WIRESKEIN_DEVICEDATA`）、
wireskein-captures のモニタ（`WIRESKEIN_LINKE_MONITOR`）が要るもの、または決めて skip しているもの（Python の
エンジンの読み、all の RVSWD / SWIO の層、バスの無い正解）。
