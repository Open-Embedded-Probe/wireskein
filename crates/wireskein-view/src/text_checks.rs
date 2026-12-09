//! The strings of the measurements' limits, the delay between two lines, the pattern in stages, the tabs' names
//! and the automation API, in English and Japanese, as [`crate::text::TEXTS`] holds the rest: `text::tr` looks in
//! every table.

/// (key, English, Japanese).
pub const TEXTS: &[(&str, &str, &str)] = &[
    // the measurements' quantities and limits
    ("limits.edit", "Quantities and limits…", "項目と限界…"),
    ("limits.title", "Quantities and limits", "項目と合否の限界"),
    ("limits.col", "Limit", "限界"),
    ("limits.shown", "Shown", "表示"),
    ("limits.lo", "Min", "下限"),
    ("limits.hi", "Max", "上限"),
    ("limits.set", "Set", "設定"),
    ("limits.clear", "Clear", "消す"),
    ("limits.pass", "Pass", "合格"),
    ("limits.fail", "Fail", "不合格"),
    ("limits.fails", "Failures", "外れ"),
    ("limits.next", "Next failure", "次の外れ"),
    ("limits.prev", "Previous failure", "前の外れ"),
    (
        "limits.no_fails",
        "No failure of the limits",
        "限界を外れた所はありません",
    ),
    (
        "limits.hint",
        "In the quantity's unit: 20us, 45 %, 50 kHz, 3.3 V; empty: none. A pulse's or cycle's quantity fails at each \
         one outside; the others once over the range.",
        "項目の単位で: 20us、45 %、50 kHz、3.3 V。空なら限界なし。パルスや周期ごとの項目は外れた 1 つずつが、ほかは\
         範囲で 1 つが外れになります。",
    ),
    (
        "limits.whole_hint",
        "To step through every failure of a recording, measure the whole part.",
        "記録のすべての外れを順に見るには、区画全体を測ってください。",
    ),
    // the measurements' items of one's own (`custom`)
    ("stats.custom", "Value", "値"),
    ("custom.title", "Items of your own", "自分の項目"),
    ("custom.add", "Item of your own…", "自分の項目…"),
    ("custom.name", "Name", "名前"),
    ("custom.expr", "Expression", "式"),
    ("custom.unit", "Unit", "単位"),
    ("custom.once", "Once over the range", "範囲で 1 つ"),
    ("custom.each", "On each cycle of", "周期ごと:"),
    ("custom.set", "Keep", "入れる"),
    ("custom.remove", "Remove the item", "項目を消す"),
    ("custom.edit", "Edit", "直す"),
    ("custom.error", "Not worked out", "計算できない"),
    ("custom.cycles", "Cycles", "周期"),
    ("custom.provider", "Worked out by", "求め方"),
    (
        "custom.process_hint",
        "FUNCTION(LINE, ...): a function of the files the app was started with (--measures FILE.py), called on \
         each window with the lines in it.",
        "関数(線, ...): アプリを起こしたときのファイル（--measures FILE.py）の関数を、窓ごとにその中の線で呼ぶ。",
    ),
    (
        "custom.hint",
        "A number from the range (or each cycle of a line): mean, min, max, rms, pp, sd, area of an analog \
         line or an expression of them (mean(A0 * A1)); edges, rises, falls, high, low, first_rise, first_fall, \
         last_rise, last_fall of a digital line (counts, seconds); LINE.QUANTITY from the table (D0.frequency); \
         another item by its name; span; + - * / abs sqrt log10.",
        "範囲（か線の周期ごと）の数: アナログの線かその式の mean、min、max、rms、pp、sd、area（mean(A0 * A1)）、\
         デジタルの線の edges、rises、falls、high、low、first_rise、first_fall、last_rise、last_fall（数と秒）、表の\
         値の 線.項目（D0.frequency）、ほかの項目の名前、span、+ - * / abs sqrt log10。",
    ),
    // the delay between two lines
    ("panel.delays", "Delay between lines", "線の間の遅れ"),
    ("job.delays", "Delay between lines", "線の間の遅れ"),
    ("delay.from", "From", "元"),
    ("delay.to", "To the next", "次の"),
    ("delay.rising", "rising", "立ち上がり"),
    ("delay.falling", "falling", "立ち下がり"),
    ("delay.any", "either", "どちらでも"),
    ("delay.delay", "Delay", "遅れ"),
    ("delay.unmatched", "No edge after", "後にエッジなし"),
    ("delay.limit", "Limit", "限界"),
    ("delay.fails", "Outside the limit", "限界の外"),
    ("delay.next_fail", "Next outside", "次の外れ"),
    ("delay.prev_fail", "Previous outside", "前の外れ"),
    (
        "delay.pick",
        "Choose the two lines (A's edges, each to B's next)",
        "2 つの線を選んでください（A のエッジから B の次のエッジまで）",
    ),
    (
        "delay.hint",
        "Setup: data (either) to the clock's next rising edge, min = the setup time. Hold: the clock's rising edge to \
         the data's next change (either), min = the hold time.",
        "セットアップ: データ（どちらでも）からクロックの次の立ち上がりまで、下限 = セットアップ時間。ホールド: \
         クロックの立ち上がりからデータの次の変化（どちらでも）まで、下限 = ホールド時間。",
    ),
    // the pattern in stages
    ("pattern.stage", "Stage", "段"),
    ("pattern.add_stage", "Then another pattern", "その後に別のパターン"),
    ("pattern.remove_stage", "Remove the stage", "段を消す"),
    ("pattern.within", "Within", "以内"),
    ("pattern.any_time", "at any time later", "後ならいつでも"),
    (
        "pattern.stages_hint",
        "A hit is stage 1, then each next stage's first hit after the one before (within its time when set)",
        "当たりは段 1 の後、次の段ごとにその前の段より後の最初の当たり（時間を決めればその中）",
    ),
    // an analog crossing in a pattern (an analog trigger in the recording)
    ("pattern.analog", "Analog", "アナログ"),
    ("pattern.analog_none", "No analog line", "アナログの線なし"),
    ("pattern.analog_level", "Level", "レベル"),
    ("pattern.analog_hysteresis", "Hysteresis", "ヒステリシス"),
    ("pattern.analog_auto", "auto", "自動"),
    (
        "pattern.analog_hint",
        "The line crossing the level, as a trigger would (the device need not trigger on it): the hits its crossings \
         where the lines' levels above hold (not their edges, a width or a bus). Level empty: the middle of the line \
         in the range; hysteresis empty: a tenth of its swing; holdoff: a crossing within it after the last one is \
         not one",
        "線がレベルを横切る所、トリガと同じに（機材がそのトリガを持たなくてよい）: 横切る所のうち上の線のレベルが合う所\
         （線のエッジ・幅・バスとは一緒にしない）。レベルが空なら範囲の線の真ん中、ヒステリシスが空なら振れ幅の 10 分の 1、\
         ホールドオフはその間の次の横切りを数えない",
    ),
    ("pattern.mark", "Markers at the hits", "当たりにマーカー"),
    ("pattern.mark_name", "T", "T"),
    (
        "pattern.mark_too_many",
        "Too many hits for markers",
        "マーカーを置くには当たりが多すぎます",
    ),
    // the tabs
    ("tab.rename", "Rename", "名前を変える"),
    (
        "tab.drag_hint",
        "Drag along the bar to move it, onto a window of tabs to move it there, outside every window for a window \
         of its own; double-click to rename it",
        "バーに沿ってドラッグで動かす・タブのウィンドウへでそこへ・どのウィンドウの外でも新しいウィンドウに・\
         ダブルクリックで名前を変える",
    ),
    (
        "tab.name",
        "The tab's name (empty: the recording's)",
        "タブの名前（空なら記録の名前）",
    ),
    // the automation API
    ("remote.menu", "Automation (local API)", "自動化（ローカルの API）"),
    ("remote.on", "Serve the local API", "ローカルの API を開く"),
    ("remote.off", "Stop the local API", "ローカルの API を止める"),
    (
        "remote.serving",
        "Serving the local API at",
        "ローカルの API を開いています:",
    ),
    ("remote.token_file", "Its token is in", "トークンのファイル:"),
    (
        "remote.hint",
        "Programs and AI agents on this computer read and drive the app through it (127.0.0.1 only, with the token \
         in the file, which only you can read). Provisional.",
        "このコンピュータのプログラムや AI のエージェントが、これを通してアプリの状態を読み、操作します（127.0.0.1 \
         だけ、ファイルのトークンが要ります。ファイルはあなただけが読めます）。暫定の口です。",
    ),
];
