# tools

[English](README.md)

開発とリリースに使うスクリプトです。パッケージには含めません。

| ファイル | 内容 |
| --- | --- |
| `degrade.py` | テストデータ用に取り込みデータを劣化させます: サンプリングレートを下げる（`--every N[:位相]`）、グリッチ、隣の信号線からの飛び込み（クロストーク）、エッジのリンギング、ジッタ。出力の `meta.degraded` に、手順、元のファイルの sha256、乱数のシード（`--seed`。指定しなければ乱数で決めて表示します）を残すので、まったく同じものを作り直せます。`uv run python tools/degrade.py IN OUT --help` |
| `knowledge_decl.py` | EmbedBenchDeviceData の知識（`--devicedata DIR` か `WIRESKEIN_DEVICEDATA`）から、I²C のデバイス定義（`src/wireskein/decl/devices`）を生成します。`--check` は両者のずれを示します（ずれがあれば終了コード 1）。pyyaml が必要です（dev グループに入っています） |
| `device_report.py` | 使えなかった機器の報告書（[docs/device-report.ja.md](../docs/device-report.ja.md)）を扱います。`show REPORT.zip` は中身を表示し、`replay REPORT.zip` は機器の代わりに答えて、同じ失敗を手元で再現します |
| `ci_failed.py` | テストのワークフローが、失敗したときに呼びます。出力から、何がどんな言葉で失敗したかを取り出し、実行ページの注釈にします（ログを開かなくても読めます）。`python tools/ci_failed.py LOG` |
| `cli_help.py`、`mcp_data.py`、`supported.py` | ほかのファイルから決まるものを書き出します。`wireskein-rs` のヘルプ、MCP サーバーのツール、読めるもの一覧（[docs/supported.ja.md](../docs/supported.ja.md)）です。古いままだと試験が知らせます |
| `prepare_release.py` | リリースのワークフローが呼びます。`pyproject.toml` と `src/wireskein/__init__.py` のバージョンを書き換え、`CHANGELOG.md` の `## Unreleased` をそのバージョンの見出しの下に移します |

リリースの手順は [CONTRIBUTING](../CONTRIBUTING.ja.md#5-リリース) にあります。
