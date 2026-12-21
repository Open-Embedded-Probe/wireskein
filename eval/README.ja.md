# 推定の評価

[English](README.md)

`wireskein analyze` の推定（プロトコル、信号線の役割、パラメータ、デコードした内容）を、正解付きのコーパスで測ります。パッケージには含めません。スクリプトは analyze が出力するもの（`wireskein.decode`）だけを読むので、ユーザーが受け取る結果そのものを測ります。評価の方法とその理由は [設計上の決定](../docs/design.ja.md) §6 にあります。

ここで測るのは解析全体です。段階ごとのアルゴリズムどうしの比較（本命と試行中のものを同じノイズのデータで比べ、すべての実行を台帳に残す）は [アルゴリズムの測定台](../bench/README.ja.md) で行います。

## 動かし方

```sh
uv sync
cd eval
uv run python evaluate.py --set heldout --tag NAME                 # 凍結した組 -> work/eval-NAME.json
uv run python evaluate.py --synth 200 --tag NAME                   # 実機の記録 + 生成した 200 件
uv run python large_eval.py                                        # 100 万エッジの実機の記録
uv run python rates.py --trials 100                                # T に k サンプルのときチェックがどう読むか -> work/rates.json
uv run python i2c_vs_truth.py FILE...                              # I2C の取り込みデータを、写っているはずの波形と突き合わせる
```

`evaluate.py` の主な引数:

| 引数 | 意味 |
| --- | --- |
| `--set NAME` | 凍結した組 `corpus/synth/NAME` を使う |
| `--synth N`、`--start S`、`--profile P`、`--stress S` | シード S から N 件を生成する |
| `--no-real`、`--large` | 実機の記録を除く / 100 万エッジの実機の記録も含める |

生成のプロファイル: `mixed`（UART / I²C / SPI とおとり）、`uartlike`（UART / LIN / DMX512）、`duplex`（SCPI）、`upper`（NMEA / Modbus / テキスト / バイナリ）、`swdcan`（SPI や UART と並ぶ SWD / CAN）。ストレスの条件: `glitch`、`midstart`、`lowrate`、`jitter`、`freqhop`、`baudhop`。

## 指標

| 指標 | 意味 |
| --- | --- |
| 確定（正解） | 信号線の割り当て、プロトコル、主なパラメータが正解と一致し、判定が `confirmed` のバスの割合 |
| 確定 + 有力（正解） | 同じく、判定が `confirmed` か `likely` のもの |
| 誤った確定 / 誤った有力 | 間違った結論を `confirmed` / `likely` として出したもの。**最も重要で、0 に保ちます** |
| デコードの一致 | 確定と有力の主張で、デコードした内容が正解とどれだけ一致するか |

## コーパス

1 件は `<id>.wireskein`（チャンネル名を `D0…Dn` に変え、シードで決まる順に並べ替えたもの。名前からも順序からも答えが分からないようにしています）と、その横の `<id>.truth.json`（元の名前、プロトコル、信号線の役割、パラメータ、期待するデコード結果、元のファイルの SHA-256）です。`<id>.truth.json` は評価だけが読みます。

| 場所 | 内容 |
| --- | --- |
| `corpus/real/` | 実機の記録。`i2cdb-*`: I²C 100 kHz（SHT30 / QMP6988）と UART 115200 のマーカー。正解はデコード済みの `.jsonl` から取ります。`wch-*-target-info`、`wch-*-flash-pattern4k`: WCH の RVSWD（L103 / V203、50、100、160 MHz）と SWIO（V003）。正解はチャンネル名と wch-protocols のデコーダから取ります（取り込みデータは現在 wireskein-captures にあります）。UART / I²C / SPI の負例も兼ねます。`flash-pattern4k` は 100 万エッジを超えるので、`--large` と `large_eval.py` だけが使います |
| `corpus/synth/<組>/` | 生成した組を凍結したもの（`manifest.json` にシード）: `tuning`（シード 0 から。調整に使う）、`heldout`（シード 1000 から。調整には一切使わない）、ストレスの組、`uartlike`、`duplex`、`upper`。ほかの言語で作り直した実装も、同じ入力で試せます |
| `raw/`、`work/` | git に含めません: 集めた元のファイル（`collect.py`）、評価の結果 |

## コーパスを作り直す

```sh
python3 eval/collect.py                       # 元のファイルを隣のリポジトリから raw/ にコピー（SHA-256 付き）
cd eval && uv run python convert_real.py      # raw/ -> corpus/real/
cd eval && uv run python export_synth.py      # 生成器（synth.py、シードで決まる）-> corpus/synth/
```

WCH の取り込みデータは、このリポジトリの隣にある wireskein-captures のチェックアウトから読みます。元のファイルが別の場所にあるときは `collect.py --i2c-root DIR --captures-root DIR` を使います。`convert_real.py` は、`WIRESKEIN_WCH_TOOLS` がそのディレクトリを指しているときだけ、wch-protocols の SWIO デコーダ（captures/tools/swio.py、419cc3d の時点）の読み取りを正解に加えます。I²C のケースは I2CDeviceDB から取りました。I2CDeviceDB は現在アーカイブされています（読み取り専用。作り直しのために残しています）。`corpus/real/` には正解ごと変換したものが入っているので、評価するだけなら何も集める必要はありません。新しいケースの正解は、確立したツール（WireSkein の外のデコーダやドライバ）か、合成した取り込みデータ（`synth.py`）から取り、WireSkein 自身の出力からは決して取りません。EmbedBenchDeviceData の runs/ は解析する材料であって、正解ではありません（その `cNNNN.i2c.json` は WireSkein のデコード結果です）。
