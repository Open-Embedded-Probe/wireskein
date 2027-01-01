# 記録ファイルを扱う: 読む、書く、変換する

[English](files.md)

アプリの外で記録を扱う人のための文書です。変換する、メモを足す、2 つの記録の時刻を合わせる、Python で読む・作る、の順に説明します。多くはアプリでもできます（[アプリの使い方](app.ja.md)）。形式のキーの一覧は[WireSkein のファイル形式](wireskein-format.ja.md)にあります。

| したいこと | 節 |
| --- | --- |
| ファイルの中身を見る、メモやファイルを足す | [§1](#1-ファイルの中身とメモ添付) |
| 変換する、一部だけ残す | [§2](#2-変換する) |
| 2 つの記録、または電圧とロジックの時刻を合わせる | [§3](#3-時刻を合わせる) |
| Python で読み書きする | [§4](#4-python-で読み書きする) |

## 1. ファイルの中身とメモ、添付

`.wireskein` の中身は zip です。線のサンプルと、それに付くもの（メモ、添付ファイル、マーカー、読んだ結果）が入っています。線ごとに本来のレートを保ち、実際に取ったサンプルだけを持ちます。ツールは、ファイル名ではなく中身で種類を見分けます。

```sh
wireskein info c.wireskein                                  # チャンネルとレート、メタデータ、添付ファイル、メモ
wireskein states c.wireskein --pin PB6                      # 各線をレベル、波形、その間の不規則なパルスとして表示
wireskein note c.wireskein "リフローの後に取り直し"
wireskein attach c.wireskein setup.txt --text "SDA/SCL に 10k のプルアップ"
wireskein attach c.wireskein scope.png scope.png            # 任意のファイル
```

- **メモ**は記録として積み重なります。1 回ごとに、時刻付きで 1 件増えます。後から書き換わることはありません。
- **添付ファイル**には名前が付きます。同じ名前がすでにあれば断ります。置き換えるときは `--replace` を付けます。
- メモと新しい添付は、記録の末尾に足すだけなので、長い記録でもすぐ終わります。

## 2. 変換する

書き出す形式は、拡張子で決まります。

```sh
wireskein convert c0001.wireskein c0001.sr     # PulseView 用: 1 つのレート、遅いチャンネルは繰り返しで埋める
wireskein convert c0001.sr c0001.wireskein     # 元に戻す: 各チャンネルが本来のレートに戻る
wireskein convert c0001.wireskein c0001.vcd    # GTKWave など: 変化だけ、各チャンネルはそれぞれのレートのまま
wireskein convert c0001.wireskein c0001.csv    # 表: 変化ごとに 1 行
wireskein convert saleae.vcd s.wireskein       # ほかのツールの VCD: tick はその時刻の公約数
wireskein convert long.sr part.wireskein --from 0.1 --to 0.5   # 抜粋。先頭からの秒数（meta.excerpt）
```

- **`.sr`** は、全部の線でレートが 1 つです。遅い線は、いちばん速いレートまで同じ値を繰り返して埋めるので、PulseView では、埋めたサンプルも本物と同じに見えます。本来のレート、メモ、添付は、sigrok が無視する場所に入れてあり、WireSkein で開くと元に戻ります。
- **`.vcd`** と **`.csv`** には、メモと添付の置き場所がありません。入らなかったものは `convert` が知らせます。
- 長い `.sr` は少しずつ変換するので、長さによって使うメモリーが増えることはありません。

それぞれの形式に何が残るかは、[WireSkein のファイル形式](wireskein-format.ja.md#6-ほかの形式との関係)に詳しくあります。

## 3. 時刻を合わせる

### 3.1 1 つの記録の、電圧とロジック

プローブは ADC とロジックの取り込みを同時に始めますが、マイクロ秒までそろうわけではありません。ADC の進み方も、わずかに速かったり遅かったりします。同じ信号をロジックの線とアナログの線の両方で取ってあれば、`align` がそのエッジから、ずれと進み方の違いを求めます。

```sh
wireskein align m.wireskein --reference SYNC --via SYNC_A --threshold 1.0,2.3 --save
# SYNC_A against SYNC: start +197.890 us, scale +1490.7 ppm, 166/166 edges matched, residual 5.665 us
```

`--save` を付けると、結果をファイルの中（`attach/alignment.json`）に残し、アプリやほかのコマンドがそれを使います。サンプルと、記録した時刻は変わりません。

同じ間隔で繰り返す信号は、開始のずれが 1 周期より大きくなりうるとき、合う場所が何か所もあります。`--max-offset` でずれの上限を指定するか、間隔のそろっていないパルスを使ってください。

### 3.2 2 つの記録

同時に取った 2 つの記録は、両方に入っている信号で合わせます。

```sh
wireskein align B.wireskein --to A.wireskein --reference SYNC --via SYNC --save
# B.wireskein onto A.wireskein: tick 0 at +3699.999 us, clock -79.98 +- 0.02 ppm, 264/264 edges matched, residual 0.031 us
```

結果は B に入ります。アプリで A の下に B を開くと（[別の記録と比べる](app.ja.md#58-別の記録と比べる)）、B の線が A の時間軸に合わせて並びます。Python では `wireskein.align.between()` が同じことをします。

`capture` は、複数のデバイスから同時に取り込むこともできます。このときはコンピューターの時計で合わせてあり、後から `align --move` でずらせます（[上手に取り込むには](capturing.ja.md#6-複数のデバイスを同時に取り込む)）。

## 4. Python で読み書きする

`wireskein.capture` は、標準ライブラリーだけで記録を読み書きします（線を変化に直すときだけ numpy を使います）。

### 4.1 読む

```python
from wireskein import capture as wc

cap = wc.read("c.wireskein")                                     # .sr、.vcd、.csv も可。欠落は cap.lost
initial, edges = cap.parts[0].channel("PA5").changes()           # 区画の tick 0 からの tick
seconds = [t / float(cap.tick_hz) for t in edges]
```

線の上に**何が流れているか**を読むには、ファイルを解析します。

```python
from wireskein.decode import analyze_file

doc = analyze_file("c.wireskein")                                # `wireskein analyze` が書くものと同じ
for c in doc["parts"][0]["claims"]:
    print(c["protocol"], c["verdict"], c["roles"])
```

### 4.2 ロジックを書く

```python
from wireskein import capture as wc

part = wc.Part(n, [
    wc.Channel("PA5", wc.pack(pa5_samples), n),                 # samples: 1 サンプル 1 バイト、0 か 1
    wc.Channel("PB0", wc.pack(pb0_samples), n // 32, step=32),  # 1/32 のレートで保持するチャンネル
])
wc.write("c.wireskein", wc.Capture(100_000_000, [part]))         # レート（Hz）と区画
channels = wc.from_interleaved(data, ["PA5", "PA7"], width=8)    # デバイスのストリーム: 1 サンプル width ビット、ビット k がチャンネル k
```

ほかより少ない回数しか取っていない線は、`step` でそう伝えます。同じサンプルを繰り返して間を埋めないでください。だれも見ていない時刻の値を、見たかのように伝えることになります。

### 4.3 電圧を書く

アナログの線は、それぞれのレートと開始時刻（`t0_ticks`）を持ちます。ADC のレートがロジックのレートの整数分の 1 でなくても、正しい時刻が残ります。

```python
from fractions import Fraction
from wireskein import capture as wc

wc.write("m.wireskein", wc.Capture(20_000_000, [wc.Part(n, [
    wc.Channel("CLK", wc.pack(clk_samples), n),
    wc.analog_volts("SINE", volts, 1_000_000),                     # 電圧の値をそのまま
    wc.analog_raw("VBUS", raw_values, Fraction(80_000_000, 1667), width=16, value_bits=12, zero=0, scale_nv=805_860,
                  pin=22, attenuation_db=12),                      # ADC の値と、電圧への直し方
])], meta={"probe": {"chip": "ESP32-P4"}}))
```

ADC の値は、できれば生のまま残します。`zero` と `scale_nv`（1 段あたりのナノボルト）で電圧に直せます。取り方（ピン、減衰量、基準電圧）も一緒に残すと、後で調べる人の役に立ちます。

### 4.4 メモと添付

```python
wc.attach("c.wireskein", "probe.json", {"fw": "1.2", "plan": plan})   # dict / list -> JSON、str -> テキスト、bytes はそのまま
wc.note("c.wireskein", "PA5 がうるさい。次は線を短く")
wc.attachments("c.wireskein"), wc.notes("c.wireskein")
```

テスト実行の記録にも、同じ線と添付を渡せます: `rec.capture(t, tick_hz, channels=[...], attachments={...})`（[取り込みデータを使ったテスト](capture-test-guide.ja.md#2-テスト実行を記録する)）。
