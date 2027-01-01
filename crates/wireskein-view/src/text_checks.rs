//! The strings of the measurements' limits, the delay between two lines, the pattern in stages, the tabs' names
//! and the automation API, in English and Japanese, as [`crate::text::TEXTS`] holds the rest: `text::tr` looks in
//! every table.

/// (key, English, Japanese).
pub const TEXTS: &[(&str, &str, &str)] = &[
    // the measurements' quantities and limits
    ("limits.edit", "Quantities and limits…", "測定項目とリミット…"),
    ("limits.title", "Quantities and limits", "測定項目と合否リミット"),
    ("limits.col", "Limit", "リミット"),
    ("limits.shown", "Shown", "表示"),
    ("limits.lo", "Min", "下限"),
    ("limits.hi", "Max", "上限"),
    ("limits.set", "Set", "設定"),
    ("limits.clear", "Clear", "クリア"),
    ("limits.pass", "Pass", "合格"),
    ("limits.fail", "Fail", "不合格"),
    ("limits.fails", "Failures", "不合格"),
    ("limits.next", "Next failure", "次の不合格"),
    ("limits.prev", "Previous failure", "前の不合格"),
    (
        "limits.no_fails",
        "No failure of the limits",
        "リミットの不合格はありません",
    ),
    (
        "limits.hint",
        "In the quantity's unit: 20us, 45 %, 50 kHz, 3.3 V; empty: none. A pulse's or cycle's quantity fails at each \
         one outside; the others once over the range.",
        "測定項目の単位で指定します: 20us、45 %、50 kHz、3.3 V。空欄ならリミットなし。パルスや周期ごとの項目は範囲外の 1 つ 1 つが、それ以外の項目は範囲全体で 1 つが不合格として数えられます。",
    ),
    (
        "limits.whole_hint",
        "To step through every failure of a recording, measure the whole part.",
        "記録のすべての不合格を順に確認するには、区画全体を測定してください。",
    ),
    // the measurements' items of one's own (`custom`)
    ("stats.custom", "Value", "値"),
    ("custom.title", "Items of your own", "独自の測定項目"),
    ("custom.add", "Item of your own…", "独自の測定項目…"),
    ("custom.name", "Name", "名前"),
    ("custom.expr", "Expression", "式"),
    ("custom.unit", "Unit", "単位"),
    ("custom.once", "Once over the range", "範囲全体で 1 つ"),
    ("custom.each", "On each cycle of", "周期ごと:"),
    ("custom.set", "Keep", "設定"),
    ("custom.remove", "Remove the item", "項目を削除"),
    ("custom.edit", "Edit", "編集"),
    ("custom.error", "Not worked out", "計算できません"),
    ("custom.cycles", "Cycles", "周期数"),
    ("custom.provider", "Worked out by", "計算方法"),
    (
        "custom.process_hint",
        "FUNCTION(LINE, ...): a function of the files the app was started with (--measures FILE.py), called on \
         each window with the lines in it.",
        "関数(チャンネル, ...): アプリ起動時に指定したファイル（--measures FILE.py）の関数を、区間ごとにその中のチャンネルを渡して呼び出します。",
    ),
    (
        "custom.hint",
        "A number from the range (or each cycle of a line): mean, min, max, rms, pp, sd, area of an analog \
         line or an expression of them (mean(A0 * A1)); edges, rises, falls, high, low, first_rise, first_fall, \
         last_rise, last_fall of a digital line (counts, seconds); LINE.QUANTITY from the table (D0.frequency); \
         another item by its name; span; + - * / abs sqrt log10.",
        "範囲全体（またはチャンネルの周期ごと）の数値: アナログチャンネルやその式の mean、min、max、rms、pp、sd、area（mean(A0 * A1) など）、デジタルチャンネルの edges、rises、falls、high、low、first_rise、first_fall、last_rise、last_fall（個数と秒）、測定テーブルの値 チャンネル.項目（D0.frequency）、他の項目の名前、span、+ - * / abs sqrt log10。",
    ),
    // the delay between two lines
    ("panel.delays", "Delay between lines", "チャンネル間の遅延"),
    ("job.delays", "Delay between lines", "チャンネル間の遅延"),
    ("delay.from", "From", "起点"),
    ("delay.to", "To the next", "次のエッジ"),
    ("delay.rising", "rising", "立ち上がり"),
    ("delay.falling", "falling", "立ち下がり"),
    ("delay.any", "either", "両方"),
    ("delay.delay", "Delay", "遅延"),
    ("delay.unmatched", "No edge after", "後続エッジなし"),
    ("delay.limit", "Limit", "リミット"),
    ("delay.fails", "Outside the limit", "リミット外"),
    ("delay.next_fail", "Next outside", "次のリミット外"),
    ("delay.prev_fail", "Previous outside", "前のリミット外"),
    (
        "delay.pick",
        "Choose the two lines (A's edges, each to B's next)",
        "2 つのチャンネルを選択してください（A のエッジから B の次のエッジまで）",
    ),
    (
        "delay.hint",
        "Setup: data (either) to the clock's next rising edge, min = the setup time. Hold: the clock's rising edge to \
         the data's next change (either), min = the hold time.",
        "セットアップ: データ（両方）からクロックの次の立ち上がりまで、下限 = セットアップ時間。ホールド: クロックの立ち上がりからデータの次の変化（両方）まで、下限 = ホールド時間。",
    ),
    // the pattern in stages
    ("pattern.stage", "Stage", "ステージ"),
    ("pattern.add_stage", "Then another pattern", "次のパターンを追加"),
    ("pattern.remove_stage", "Remove the stage", "ステージを削除"),
    ("pattern.within", "Within", "時間制限"),
    ("pattern.any_time", "at any time later", "制限なし"),
    (
        "pattern.stages_hint",
        "A hit is stage 1, then each next stage's first hit after the one before (within its time when set)",
        "ステージ 1 の一致の後、各ステージで前のステージより後の最初の一致を探します（時間制限を指定した場合はその時間内）",
    ),
    // an analog crossing in a pattern (an analog trigger in the recording)
    ("pattern.analog", "Analog", "アナログ"),
    ("pattern.analog_none", "No analog line", "アナログチャンネルなし"),
    ("pattern.analog_level", "Level", "レベル"),
    ("pattern.analog_hysteresis", "Hysteresis", "ヒステリシス"),
    ("pattern.analog_auto", "auto", "自動"),
    (
        "pattern.analog_hint",
        "The line crossing the level, as a trigger would (the device need not trigger on it): the hits its crossings \
         where the lines' levels above hold (not their edges, a width or a bus). Level empty: the middle of the line \
         in the range; hysteresis empty: a tenth of its swing; holdoff: a crossing within it after the last one is \
         not one",
        "トリガーと同じように、チャンネルがレベルを横切る箇所を探します（デバイスがそのトリガーに対応していなくても使えます）。横切る箇所のうち、上で指定したチャンネルのレベルが合うものが一致になります（エッジ・幅・バスの条件とは組み合わせません）。レベルが空欄なら範囲内の中央値、ヒステリシスが空欄なら振幅の 1/10。ホールドオフの間に起きた次の横切りは数えません",
    ),
    ("pattern.mark", "Markers at the hits", "一致箇所にマーカー"),
    ("pattern.mark_name", "T", "T"),
    (
        "pattern.mark_too_many",
        "Too many hits for markers",
        "一致が多すぎるためマーカーを置けません",
    ),
    // the tabs
    ("tab.rename", "Rename", "名前を変更"),
    (
        "tab.drag_hint",
        "Drag along the bar to move it, onto a window of tabs to move it there, outside every window for a window \
         of its own; double-click to rename it",
        "バーに沿ってドラッグで移動、別のウィンドウのタブバーへドラッグでそのウィンドウへ移動、どのウィンドウの外へドラッグしても新しいウィンドウになります。ダブルクリックで名前を変更します",
    ),
    (
        "tab.name",
        "The tab's name (empty: the recording's)",
        "タブ名（空欄なら記録の名前）",
    ),
    // the automation API
    ("remote.menu", "Automation (local API)", "自動化（ローカル API）"),
    ("remote.on", "Serve the local API", "ローカル API を開始"),
    ("remote.off", "Stop the local API", "ローカル API を停止"),
    ("remote.serving", "Serving the local API at", "ローカル API を公開中:"),
    ("remote.token_file", "Its token is in", "トークンのファイル:"),
    (
        "remote.hint",
        "Programs and AI agents on this computer read and drive the app through it (127.0.0.1 only, with the token \
         in the file, which only you can read). Provisional.",
        "このコンピューター上のプログラムや AI エージェントが、これを通してアプリの状態を読み取り、操作できます（127.0.0.1 のみ。ファイル内のトークンが必要で、そのファイルはあなただけが読めます）。暫定の機能です。",
    ),
];
