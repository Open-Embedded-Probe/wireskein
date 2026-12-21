# Terms

[日本語](glossary.ja.md)

The words these documents use for WireSkein's things, how the English documents use them, and the word the Japanese documents and the app's Japanese screens use for each. Command names, option names, JSON keys and values (`ok`, `ng`, `confirmed`, ...), file and format names are written as they are, in either language.

## 1. Capturing and the files

| Term | How the documents use it | Japanese |
| --- | --- | --- |
| capture (to capture, capturing) | Taking samples from a device: `wireskein capture`, the app's *Capture* panel, a capture that runs while a test goes through its conditions, a capture that ended | 取り込み, 取り込む |
| capture (what was taken) | The samples taken and their time base, as one thing: what `capture.json` describes in a WireSkein file, "a capture that lost data", "the capture's meaning", "captures taken at the same time by different probes" | 取り込みデータ |
| recording | A file the viewer opens (`.wireskein`, `.sr`, `.vcd`) with what it keeps beside the capture (the view, hints, conditions, verdicts): "open a recording", "kept with the recording" | 記録 |
| record (to record) | To write a fact down so that it stays: the file records a loss, a test run is recorded in `run.json` | 記録する |
| device, capture device | What samples come from: an OEP probe, a sigrok-supported device, the demo | デバイス, 取り込みデバイス |
| part | One stretch of a capture with no gap inside; a capture of several parts is one file (`parts[]`, `--part K`) | 区画 |
| segment (of a capture) | One part of a capture taken at each trigger (`layout: "segments"`, the capture panel's repeat) | セグメント |
| window (capture window) | The span of time one capture takes; a check's window is the span it judges | 取り込みの時間窓, 時間窓 |
| stretch | A span of a capture, such as one with no gap inside or one no frame read (`stretches`, `unread`) | 範囲 |
| loss, lost | Samples a capture did not get (`complete`, `lost`); a capture with a loss is a failure | データ欠落, 欠落 |
| channel | One signal's samples in a capture (`channels`, `encoding`) | チャンネル |
| line | A signal as the analysis and the viewer see it: a channel of the capture (shown as a row of the waveform), or the wire itself | チャンネル (a channel), 信号線 (the wire) |
| pin | A pin of the device under test, and a channel named for a role (`pins`: role → channel) | ピン |
| sample, rate | One value of a channel; samples per second | サンプル, レート (サンプリングレート) |
| tick | The capture's unit of time; every time in the files is an integer of ticks | tick |
| marker | A note at a time in a capture (`markers`), and a heading line a test sends (heading markers) | マーカー |

## 2. Tests and checks

| Term | How the documents use it | Japanese |
| --- | --- | --- |
| test run, run | One run of a test, recorded as a directory with `run.json` and its captures | テスト実行 |
| segment (of a run), section | A stretch of a run between headings, with its path (`test_pwm/duty=64`); its captures are cut to it. The verification reports sections | 区間 |
| heading | The marker line that opens a segment | 見出し |
| expectation | What a segment should show, written in the test as code | 期待値 |
| check | One condition of an expectation, judged on the capture (`freq`, `becomes`, `protocol`, ...) | チェック |
| result, status | A check's outcome: `ok`, `ng`, `unchecked` (could not be checked; a failure by default; 未チェック), `measured` (measured only) | 結果 |
| verdict (of a test) | Whether a section, a run or a recording passes: the run's verdicts (`verify/verdicts.json`), the pass conditions' verdict | 合否 |
| pass conditions | What a recording is asked to meet, kept with it (`view/conditions.json`) | 合否の条件 |
| tolerance | How far a measured value may be from the expectation | 許容幅 |
| notice | What a check found that the protocol allows but a test may want to see (`notices`) | 通知 |

## 3. Analysis

| Term | How the documents use it | Japanese |
| --- | --- | --- |
| analysis, analyze | Finding which buses a capture holds and reading them, with nothing told (`wireskein analyze`) | 解析, 解析する |
| decode | Reading a bus whose protocol and lines are given (`wireskein decode`) | デコード |
| read (a bus) | To make out what a bus sent; "not read" is what nothing explained | 解読, 解読する |
| bus, protocol | Lines that carry one transfer (an I2C pair, an SPI bus); the rules it follows | バス, プロトコル |
| claim | What the analysis says a set of lines is, as far as the evidence carries (`claims[]`). The app lists them as the buses found | 主張 |
| reading | One way a bus can be read (a candidate interpretation): "the final reading", "not this reading" | 読み |
| verdict (of an analysis) | How sure a claim is: `confirmed`, `likely`, `ambiguous` | 判定 (確定, 有力, あいまい) |
| hint | What a user told the analysis ("not this reading", "it is this protocol on these lines", "these lines are one bus"), kept with the recording | ヒント |
| layer, depth | The stages a bus is read in (`transport`, `frames`, `protocol`, `device`) | 層 (the app shows them as 表示レイヤー, the layers shown of each bus) |
| frame, transaction | A unit a protocol sends; a request with its answer | フレーム, トランザクション |
| annotation | A decoded item drawn on the time axis | 注釈 |
| engine | What runs the analysis: the Rust core or Python's | エンジン |

## 4. Pairs to tell apart

- **Capture as an act and as data.** "Start the capture" is 取り込み; "a capture that lost data" is 取り込みデータ. A recording (記録) is the file that holds a capture with what the viewer keeps beside it.
- **Two verdicts.** An analysis's verdict says how sure a claim is (判定: `confirmed` / `likely` / `ambiguous`); a test's verdict says whether it passed (合否: OK / NG).
- **Two segments.** A segment of a capture is a part taken at a trigger (セグメント); a segment of a run is a stretch between headings, the same thing the verification calls a section (区間).
- **Line and channel.** A channel is the data in the file; a line is a signal as the analysis and the viewer see it, mostly one channel. The app's Japanese screens call both チャンネル; 信号線 is the wire itself.
