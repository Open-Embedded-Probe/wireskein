# src

[English](README.md)

Python のパッケージ `wireskein` です（`pip install wireskein` でインストールされるもの）。

| 場所 | 内容 |
| --- | --- |
| `wireskein/runlog.py` | テスト実行の記録とチェックの補助関数。標準ライブラリだけで動きます（[テスト実行の形式](../docs/run-format.ja.md)） |
| `wireskein/verify.py` | 記録したテスト実行の検証（`wireskein verify`） |
| `wireskein/capture.py`、`fileformat.py` | `.wireskein` を 1 つの値として扱うもの（`capture`、公開）と、そのコンテナ（`fileformat`）。標準ライブラリだけで動きます（[ファイル形式](../docs/wireskein-format.ja.md)） |
| `wireskein/decode.py`、`annotate.py` | デコード（`wireskein analyze`、`wireskein decode`）と、デコードの注釈の保存 |
| `wireskein/align.py` | アナログチャンネルやほかのファイルとの時刻の位置合わせ（`wireskein align`） |
| `wireskein/sources/` | 取り込みのソース（`oep:`、`sigrok:`） |
| `wireskein/gui.py` | web アプリのローカルサーバー（`wireskein gui`）。アプリ本体の `wireskein/web/` は git に含めません。Build ワークフローが web/dist をそこに置いて wheel に入れます。ソースのチェックアウトでは web/dist を配信します（`sh web/build.sh`） |
| `wireskein/cli.py` | コマンドの入口 |
| `wireskein/decl/` | 定義: プロトコル（`*.toml`）、デバイス（`devices/`）、マーカー書式（`markers/`） |
| `wireskein/_engine/` | 内部: 解析のエンジン（段階の構成、TOML のインタプリタ、`.sr` と VCD の入出力など）。API としては約束しません |

設計上の決定とその理由は [docs/design.ja.md](../docs/design.ja.md) にあります。
