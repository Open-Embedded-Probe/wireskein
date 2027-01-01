# WireSkein のビルドと試験

[English](CONTRIBUTING.md)

WireSkein をソースからビルドする人、変更する人、リリースする人のための文書です。プロトコル、部品、測定器を足すだけなら、ここにあることは要りません（[独自の解析を追加する](docs/extending.ja.md)）。

おかしな所を見つけたら、[Issue](https://github.com/Open-Embedded-Probe/wireskein/issues) で知らせてください。読み間違いは、説明よりも記録そのものが役に立ちます（[送り方](docs/capturing.ja.md#7-それでも正しく読めないとき-記録を送る)）。取り込み機器が使えないときは、[機器が使えなかったときの報告](docs/device-report.ja.md)を見てください。

## 1. どこに何があるか

| フォルダ | 中身 |
| --- | --- |
| `src/wireskein/` | Python のパッケージ。コマンドライン、記録、テスト実行、チェック、Python のエンジン（`_engine`）、部品と測定器の定義（`decl/`） |
| `crates/` | Rust のコード。エンジン、取り込み、`wireskein-rs`、アプリのコア、デスクトップアプリ |
| `web/` | ブラウザ版のページ。コアはアプリと同じもので、wasm にして使う |
| `docs/` | 文書（英語と日本語）。プログラムがどう動くべきかは、先にここに書く |
| `tests/` | pytest の試験。記録と例は `tests/data`（[README](tests/README.ja.md)） |
| `eval/`、`bench/` | `analyze` がどれだけ正しく読むかの測定（[eval](eval/README.ja.md)、[bench](bench/README.ja.md)） |
| `tools/` | 開発とリリースのスクリプト（[README](tools/README.ja.md)） |
| `packaging/` | デスクトップアプリのインストーラーとポータブル版 |

このように作った理由は[設計上の決定と理由](docs/design.ja.md)にあります。

## 2. ビルドと試験

[uv](https://docs.astral.sh/uv/) と Rust（stable）が必要です。`uv sync` が Rust のコアを `src/wireskein/` にビルドし、Rust のコードが変わるとビルドし直します。

```sh
uv sync                                       # Rust のコア（wireskein._core）と Python のパッケージ
uv run pytest -m "not slow"                   # 速い試験。Rust のコアを使う
WIRESKEIN_RUST=none uv run pytest -m "not slow"   # 同じ試験を Python のエンジンで
cargo test --workspace --exclude wireskein-py
uv build                                      # sdist と、このマシン向けの wheel
```

- 記録を読むエンジンは Rust と Python の 2 つがあり、同じ結果を出します。読み方を変えるときは、両方を変えます。
- CI は `cargo fmt --all --check` と、警告をエラーとして扱う `cargo clippy` も流します。clippy は、パソコン用と wasm 用の両方です。
- スクリプトが書くファイルが 3 つあります。元になるものを変えたら流してください。`tools/cli_help.py`（`wireskein-rs` のヘルプ）、`tools/mcp_data.py`（MCP サーバーのツール）、`tools/supported.py`（読めるもの一覧）です。古いままだと試験が知らせます。

## 3. デスクトップアプリ

```sh
cargo run --release -p wireskein-gui -- capture.wireskein
cargo run --release -p wireskein-gui -- --synth 1e8                    # 10^8 個のエッジを持つ合成の記録
cargo run --release -p wireskein-gui -- --synth 1e8 --bench out.txt    # それを拡大・移動して測り、数値を out.txt に出す
```

Rust 1.95 が必要です。ワークフロー「GUI bench」を手で起動すると、アプリとブラウザ版のベンチを GitHub のマシンで流します。2 回の結果は `python bench/gui_compare.py OLD_DIR NEW_DIR` で比べられます。

## 4. ブラウザ版

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.130
web/build.sh                                            # web/dist に入る。Node.js 22.12 以降が必要
cd web && node tools/serve.mjs --files ../tests/data    # http://127.0.0.1:8080/
```

`http://127.0.0.1:8080/?file=files/examples/mixed-1.wireskein` で見本を、`?synth=1e8` で合成の記録を開きます。`wireskein gui` も `web/dist` を配信します。wheel に入れるには、`uv build` の前に `web/dist` を `src/wireskein/web/` にコピーします。

ビルドしたページは、ウィンドウのない Chrome で確かめます（`web/tools/`）。

| スクリプト | すること |
| --- | --- |
| `smoke.mjs` | 画面の機能を順に試す。`--only 名前` で一部だけ |
| `shake.mjs` | でたらめに押し、ドラッグし、文字を入れる。失敗したら、それに必要な操作だけを表示する |
| `shots.mjs OUT` | 画面の各状態を 3 つの幅で撮り、枠からはみ出したものを一覧する |
| `webusb.mjs` | 代役のプローブから、WebUSB で取り込む |

ワークフロー「Web smoke」が、これらを GitHub で流して画面写真を残します。<https://open-embedded-probe.github.io/wireskein/> のページは、リリースのときに置き換わります。ワークフロー「Build」を `pages` にチェックを入れて手で起動したときも同じです。

## 5. リリース

1. `CHANGELOG.md` の `## Unreleased` を最新にします。
2. ワークフロー「Release」を手で起動し、バージョン（`X.Y.Z`）を入れます。

残りはワークフローが行います。全体のバージョンを書き換え、変更履歴の項目をその下に移し、試験を流し、コミットして `vX.Y.Z` のタグを付けます。そのタグから、wheel、sdist、アプリのインストーラーとポータブル版、ブラウザ版をビルドし、GitHub のリリースを作り、PyPI に公開します（Trusted Publishing）。ビルドしたものは git に入れません。
