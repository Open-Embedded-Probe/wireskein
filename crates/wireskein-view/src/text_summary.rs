//! The strings of the summary of the results (`summary`) and of saving, in English and Japanese (`text::tr` looks
//! in every table). `{name}` is filled in.

/// (key, English, Japanese).
pub const TEXTS: &[(&str, &str, &str)] = &[
    ("panel.summary", "Summary", "結果の要約"),
    ("summary.recording", "Recording", "記録"),
    ("summary.quality", "Reading quality", "読みの質"),
    ("summary.verdict", "Verdict", "合否"),
    ("summary.no_recording", "No recording open", "記録が開かれていません"),
    (
        "summary.length",
        "{len} at {rate}, {n} channels",
        "{len}、{rate}、{n} チャンネル",
    ),
    ("summary.parts", ", {n} parts", "、{n} 区画"),
    ("summary.complete", "Complete: no data lost", "データ欠落なし"),
    (
        "summary.incomplete",
        "Incomplete: the recording is a failure",
        "不完全な記録です（失敗として扱います）",
    ),
    (
        "summary.lost",
        "Data lost after part {part}: {len} ({reason})",
        "区画 {part} の後でデータ欠落: {len}（{reason}）",
    ),
    (
        "summary.lost_stopped",
        "; the capture stopped there",
        "。取り込みはそこで止まりました",
    ),
    ("summary.lost_more", "{n} more losses", "ほかに {n} か所のデータ欠落"),
    ("summary.analysing", "Analyzing…", "解析中…"),
    ("summary.not_analysed", "Not analyzed", "解析していません"),
    (
        "summary.analysis_error",
        "The analysis failed: {e}",
        "解析に失敗しました: {e}",
    ),
    ("summary.no_buses", "No bus found", "バスは見つかりませんでした"),
    (
        "summary.still",
        "No line moves. Check the wires, the ground, the supply and the pull-ups; if they are right, nothing was sent \
         meanwhile",
        "どの線も動いていません。配線、GND、VCC、プルアップを確かめてください。正しければ、この間は何も送られていません",
    ),
    ("summary.other_lines", "In no bus:", "バスに入っていない線:"),
    ("does.low", "{line}: stays low", "{line}: Low のまま"),
    ("does.high", "{line}: stays high", "{line}: High のまま"),
    ("does.volts", "{line}: stays at {volts} V", "{line}: {volts} V のまま"),
    (
        "does.clock",
        "{line}: a steady square wave of {freq}, high {duty} %",
        "{line}: {freq} の一定の繰り返し（High {duty} %）",
    ),
    (
        "does.pwm",
        "{line}: a PWM of {freq}, high {from} to {to} %",
        "{line}: {freq} の PWM（High {from}〜{to} %）",
    ),
    (
        "does.servo",
        "{line}: a servo's pulses of {from} ms, at {freq}",
        "{line}: サーボのパルス {from} ms（{freq}）",
    ),
    (
        "does.servo_moves",
        "{line}: a servo's pulses of {from} to {to} ms, at {freq}",
        "{line}: サーボのパルス {from}〜{to} ms（{freq}）",
    ),
    (
        "does.phases",
        "{line}: a stepper motor's four phases, full steps: {steps} steps ({most} one way, {least} the other), {speed} a second",
        "{line}: ステッピングモーターの 4 相（フルステップ）。{steps} ステップ（片方へ {most}、逆へ {least}）、1 秒に {speed} ステップ",
    ),
    (
        "does.phases_half",
        "{line}: a stepper motor's four phases, half steps: {steps} steps ({most} one way, {least} the other), {speed} a second",
        "{line}: ステッピングモーターの 4 相（ハーフステップ）。{steps} ステップ（片方へ {most}、逆へ {least}）、1 秒に {speed} ステップ",
    ),
    (
        "does.phases_wave",
        "{line}: one after another, as a stepper motor's four phases (one at a time) or the digits of a display: {steps} steps, {speed} a second",
        "{line}: 1 本ずつ順番に High（ステッピングモーターの 4 相や、数字表示の切り替えなど）。{steps} ステップ、1 秒に {speed} ステップ",
    ),
    (
        "does.trigger",
        "{line}: the trigger of an ultrasonic distance sensor, {count} times (its echo: {with})",
        "{line}: 超音波センサーのトリガー {count} 回（エコーは {with}）",
    ),
    (
        "does.echo",
        "{line}: the echo of an ultrasonic distance sensor: {far} cm, the last {last} cm ({count} times)",
        "{line}: 超音波センサーのエコー: {far} cm、最後は {last} cm（{count} 回）",
    ),
    (
        "does.echo_none",
        "{line}: the echo of an ultrasonic distance sensor: nothing came back, {count} times",
        "{line}: 超音波センサーのエコー: {count} 回とも何も戻らず",
    ),
    (
        "does.contact",
        "{line}: a button's or a switch's contact, {presses} times for {held}, bouncing up to {bounce}",
        "{line}: ボタンやスイッチの接点 {presses} 回（{held}）。ばたつき（チャタリング）は最長 {bounce}",
    ),
    (
        "does.ppm",
        "{line}: a radio receiver's {channels} channels (PPM), at {freq}: {ms} ms",
        "{line}: ラジコン受信機の {channels} チャンネル（PPM、{freq}）: {ms} ms",
    ),
    (
        "does.radio_clock",
        "{line}: a radio clock's signal ({stations}): {time}, at {at} s",
        "{line}: 電波時計の信号（{stations}）。{at} s の位置で {time}",
    ),
    (
        "does.radio_clock_short",
        "{line}: a radio clock's signal ({stations}); record two minutes to read the time",
        "{line}: 電波時計の信号（{stations}）。時刻を読むには 2 分以上取り込んでください",
    ),
    (
        "does.radio_clock_unread",
        "{line}: a radio clock's signal ({stations}); no minute whole enough to read the time",
        "{line}: 電波時計の信号（{stations}）。時刻を読める 1 分がありません",
    ),
    (
        "does.fast",
        "{line}: {n} changes, too fast for the sampling rate",
        "{line}: 変化 {n} 回。サンプリングレートに対して速すぎます",
    ),
    (
        "does.pulses",
        "{line}: pulses of {long}, at {freq}",
        "{line}: {long} のパルス、{freq}",
    ),
    (
        "does.low_pulses",
        "{line}: low pulses of {long}, at {freq}",
        "{line}: {long} の Low のパルス、{freq}",
    ),
    (
        "does.bursts",
        "{line}: {bursts} bursts of a wave of {freq}, each {long} long",
        "{line}: {freq} の波のかたまりが {bursts} 個、それぞれ {long}",
    ),
    (
        "does.bursts_remote",
        "{line}: {bursts} bursts of a wave of {freq} (an infrared remote's carrier?), each {long} long",
        "{line}: {freq} の波のかたまりが {bursts} 個、それぞれ {long}（赤外線リモコンの信号?）",
    ),
    (
        "does.i2s_clocks",
        "{line}: an I2S's clocks, {freq} with {bits} bits a slot, and no data: its data line is silent, or not captured",
        "{line}: I2S のクロック（{freq}、1 スロット {bits} ビット）。データはなし（データ線が無音か、取り込んでいない）",
    ),
    ("does.same", "{line}: the same as {with}", "{line}: {with} と同じ動き"),
    (
        "does.same_after",
        "{line}: the same as {with}, {late} after it",
        "{line}: {with} と同じ動き（{late} 遅れ）",
    ),
    (
        "does.same_before",
        "{line}: the same as {with}, {late} before it",
        "{line}: {with} と同じ動き（{late} 先）",
    ),
    (
        "does.encoder",
        "{line}: two lines a quarter of a period apart, as a rotary encoder's or a stepper motor's: {steps} steps, {most} one way, {least} the other",
        "{line}: 4 分の 1 周期ずれた 2 本（ロータリーエンコーダーやステッピングモーターなど）。{steps} ステップ、片方へ {most}、逆へ {least}",
    ),
    (
        "does.encoder_one_way",
        "{line}: two lines a quarter of a period apart, as a rotary encoder's or a stepper motor's: {steps} steps, all one way",
        "{line}: 4 分の 1 周期ずれた 2 本（ロータリーエンコーダーやステッピングモーターなど）。{steps} ステップ、すべて同じ向き",
    ),
    (
        "does.as_uart",
        "{line}: {n} changes; read as a UART at {baud} baud: {chars}",
        "{line}: 変化 {n} 回。{baud} baud の UART として読むと {chars}",
    ),
    (
        "does.pulses_moves",
        "{line}: {pulses} pulses of {long}, {apart} apart",
        "{line}: 幅 {long} のパルス {pulses} 個（間隔 {apart}）",
    ),
    (
        "does.low_pulses_moves",
        "{line}: {pulses} low pulses of {long}, {apart} apart",
        "{line}: 幅 {long} の Low パルス {pulses} 個（間隔 {apart}）",
    ),
    ("does.once", "{line}: changes once", "{line}: 変化 1 回"),
    ("does.moves", "{line}: {n} changes", "{line}: 変化 {n} 回"),
    (
        "does.voltage",
        "{line}: {low} to {high} {unit}, not a digital signal",
        "{line}: {low}〜{high} {unit}。デジタルの信号ではないようです",
    ),
    (
        "does.small_voltage",
        "{line}: {low} to {high} V, too small to be taken for a digital signal (a x10 probe the scope was not told of?); read as one with a threshold set by hand",
        "{line}: {low}〜{high} V。小さすぎるのでデジタルの信号とは見なしていません（10:1 のプローブの設定違いかもしれません）。しきい値を手で決めると読めます",
    ),
    ("summary.errors", "{n} errors", "エラー {n} 件"),
    ("summary.unread", "{n} unread", "未解読 {n} 件"),
    ("summary.restored", "{n} restored", "復元 {n} 件"),
    ("summary.measured", "last {values}", "最後の値 {values}"),
    (
        "summary.undersampled",
        "{bus}: the rate {rate} is too low for {clock}; {least} at least, {best} recommended",
        "{bus}: {clock} にはサンプリングレート {rate} では足りません。{least} 以上、推奨は {best} です",
    ),
    (
        "summary.noisy",
        "{bus}: {line} is noisy ({share} of its changes are glitches or ringing)",
        "{bus}: {line} のノイズが多いです（変化の {share} がグリッチかリンギング）",
    ),
    (
        "summary.stopped",
        "{bus}: {line} stopped at {time} while the bus went on",
        "{bus}: {line} が {time} で止まり、バスのほかのチャンネルは動き続けました",
    ),
    (
        "summary.never_changed",
        "{bus}: {line} never changed while the bus went on",
        "{bus}: {line} が一度も変化せず、バスのほかのチャンネルは動いていました",
    ),
    (
        "summary.oscillating",
        "{bus}: {line} oscillates from {time}",
        "{bus}: {line} が {time} から発振しています",
    ),
    (
        "summary.quality_ok",
        "The rate is enough for every clock, no noise, no channel stopped",
        "サンプリングレートはどのクロックにも足りています。ノイズや止まったチャンネルはありません",
    ),
    (
        "summary.quality_none",
        "No analysis to judge",
        "判断する解析結果がありません",
    ),
    (
        "summary.capture_at",
        "Capture again at this rate",
        "このレートで取り直す",
    ),
    ("summary.no_verdict", "No pass conditions", "合否の条件はありません"),
    ("summary.pass", "Pass ({ok} checks)", "合格（チェック {ok} 件）"),
    (
        "summary.fail",
        "Fail: {ng} of {n} checks",
        "不合格（チェック {n} 件中 {ng} 件）",
    ),
    ("summary.unchecked", "{n} unchecked", "未チェック {n} 件"),
    ("summary.failed_more", "{n} more failed", "ほかに不合格 {n} 件"),
    (
        "summary.limit_reason",
        "{failed} of {checked} values out of the limit",
        "{checked} 個中 {failed} 個がリミットの外",
    ),
    (
        "summary.table_reason",
        "{failed} of {n} checks failed",
        "チェック {n} 件中 {failed} 件が不合格",
    ),
    (
        "summary.hint",
        "Click a row to show it on the waveform and in the results",
        "行をクリックすると、波形と結果一覧でその場所を表示します",
    ),
    (
        "summary.rate_set",
        "Rate set: {rate}",
        "サンプリングレートを設定しました: {rate}",
    ),
];
