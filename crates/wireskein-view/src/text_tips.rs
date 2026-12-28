//! The strings with which the ribbon says what to do (docs/design.md §6), in English and Japanese (`text::tr`
//! looks in every table): a group's caption that says what the group is for (`rb.g.*`), a panel's button named for
//! what it does (`rb.do.<panel>`), a command's short name on a band (`rb.short.<command id>`), what a press does in
//! one sentence (`tip.<command id>`, `tip.panel.<name>`, `tip.field.<field>`), and why something cannot be used
//! now (`why.*`). The lists below say what each is for with `bottom.*` and `mode.*`.

/// (key, English, Japanese).
pub const TEXTS: &[(&str, &str, &str)] = &[
    // the overview above the ruler, under the pointer
    (
        "tip.overview",
        "The whole recording. The brighter and taller, the more changes there. The frame is what you are looking at now: drag it to move.",
        "記録の全体。明るい／高い所ほど変化が多い。枠が今見ている範囲で、ドラッグで動かせます。",
    ),
    (
        "tip.overview_shown",
        "The whole of the range shown. The brighter and taller, the more changes there. The frame is what you are looking at now: drag it to move.",
        "表示している範囲の全体。明るい／高い所ほど変化が多い。枠が今見ている範囲で、ドラッグで動かせます。",
    ),
    // captions: what a group is for
    ("rb.g.lines", "Lines used", "使う線"),
    ("rb.g.how", "Rate and length", "レートと長さ"),
    (
        "rb.g.optional",
        "Optional (not needed to capture)",
        "任意（なくても取り込めます）",
    ),
    ("rb.g.settings", "Settings", "設定"),
    ("rb.g.results", "Buses read", "読めたバス"),
    ("rb.g.read", "Read buses", "バスを読む"),
    ("rb.g.by_hand", "Decide by hand", "手で決める"),
    ("rb.g.pass", "Pass or fail", "合否"),
    ("rb.g.compare", "Compare", "比べる"),
    ("rb.g.export", "Write out", "書き出す"),
    ("rb.g.time", "Measure time", "時間を測る"),
    ("rb.g.mark", "Mark", "印"),
    ("rb.g.zoom", "Zoom", "拡大"),
    ("rb.g.values", "Values read", "読んだ値"),
    ("rb.g.lanes", "Lanes", "行"),
    ("rb.g.wave", "On the waveform", "波形に出すもの"),
    ("rb.radix", "Radix", "進数"),
    ("rb.lane_h", "Height", "高さ"),
    (
        "rb.optional_open",
        "Bus hints, names, pass conditions…",
        "バスの手がかり・名前・合否の条件…",
    ),
    (
        "rb.device_first",
        "Not connected: choose one, then its lines, rate and trigger",
        "未接続。選ぶと、線・レート・トリガーを決められます",
    ),
    (
        "rb.more_tip",
        "What is used less often: the rest of this tab",
        "あまり使わないもの。このタブの残りの操作が全部あります",
    ),
    // a panel's button, named for what it does
    ("rb.do.decode", "Add a bus…", "バスを足す…"),
    ("rb.do.analysis", "Reading settings…", "読み方の設定…"),
    ("rb.do.run", "Try the conditions", "条件を試す"),
    (
        "rb.do.claims",
        "Compare with the other recording's buses",
        "別の記録のバスと比べる",
    ),
    ("rb.do.info", "About the recording", "記録の情報"),
    ("rb.do.stats", "Pulse width and period", "パルス幅と周期"),
    ("rb.do.delays", "Delay between lines", "線の間の遅れ"),
    ("rb.do.search", "Find a value…", "値を探す…"),
    ("rb.do.pattern", "Find a pattern", "パターンを探す"),
    ("rb.do.markers", "Markers' table", "マーカーの表"),
    ("rb.do.spectrum", "See the spectrum", "スペクトルを見る"),
    ("rb.do.xy", "See as XY", "XY で見る"),
    ("rb.do.persist", "See with persistence", "残光で見る"),
    // a command's short name on a band (`ribbon::short_label`)
    (
        "rb.short.capture.repeat",
        "Capture with the last capture's settings",
        "前回の設定に戻して取り込む",
    ),
    ("rb.g.again", "The last capture", "前回の取り込み"),
    ("rb.short.analysis.run", "Read again", "読み直す"),
    ("rb.short.analysis.range", "Read the selection only", "選択範囲だけ読む"),
    ("rb.short.analysis.whole", "Read all of it", "全体を読む"),
    ("rb.short.analysis.manual", "Decode by hand…", "手動デコード…"),
    (
        "rb.short.analysis.use_for_capture",
        "Use this reading for the next capture",
        "この読み方を次の取り込みに使う",
    ),
    (
        "rb.short.analysis.export",
        "Results as JSON…",
        "結果を JSON で書き出す…",
    ),
    ("rb.short.export.csv", "Lines as CSV…", "線を CSV で書き出す…"),
    ("rb.short.marker.add", "Place a marker", "マーカーを置く"),
    ("rb.short.callout.add", "Place a callout", "吹き出しを置く"),
    ("rb.short.cursor.a", "Place cursor A", "カーソル A を置く"),
    ("rb.short.cursor.b", "Place cursor B", "カーソル B を置く"),
    ("rb.short.view.fit", "All", "全体"),
    // what a press of a command does
    (
        "tip.capture.repeat",
        "Puts the settings back to those of the last capture (what was changed since is dropped), then captures. \"Capture\" takes the settings as they are now",
        "設定を前回取り込んだときのものに戻して（その後に変えた分は捨てて）取り込みます。今の設定のまま取り込むのは「取り込む」です",
    ),
    (
        "tip.analysis.run",
        "Reads the recording again and finds its buses anew",
        "記録を読み直して、バスを探し直します",
    ),
    (
        "tip.analysis.range",
        "Reads only the range selected; the rest is left out of the analysis",
        "選んだ範囲だけを読みます。範囲の外は解析に入りません",
    ),
    (
        "tip.analysis.whole",
        "Reads all of the recording again, not one range alone",
        "範囲だけの解析をやめて、記録の全体を読みます",
    ),
    (
        "tip.analysis.manual",
        "Adds a bus you describe yourself: its protocol, its lines and its speed",
        "プロトコル・線・速さを自分で決めて、バスを 1 つ足します",
    ),
    (
        "tip.analysis.use_for_capture",
        "Puts the buses read here into the next capture's hints, so that it is read the same way",
        "ここで読めたバスを次の取り込みの手がかりに入れ、同じ読み方で読ませます",
    ),
    (
        "tip.analysis.export",
        "Writes everything the analysis found to a JSON file",
        "解析で分かったことを全部、JSON のファイルに書き出します",
    ),
    (
        "tip.export.csv",
        "Writes the lines' changes in the selection (or in the view) to a CSV file",
        "選択範囲（なければ表示範囲）の線の変化を CSV のファイルに書き出します",
    ),
    (
        "tip.marker.add",
        "Puts a marker at the pointer's time, to come back to",
        "ポインターの時刻にマーカーを置きます。あとで戻れます",
    ),
    (
        "tip.marker.from_range",
        "Makes the range selected a marker with a start and an end",
        "選んだ範囲を、始まりと終わりのある区間マーカーにします",
    ),
    (
        "tip.marker.hide_all",
        "Hides every marker on the waveform, or shows them again; none is removed",
        "波形の上のマーカーを全部隠すか、また出します。消えはしません",
    ),
    (
        "tip.callout.add",
        "Puts a box of text with an arrow at the pointer's time",
        "ポインターの時刻に、矢印の付いたメモの箱を置きます",
    ),
    (
        "tip.cursor.a",
        "Puts cursor A at the pointer's time: the time between A and B is measured",
        "ポインターの時刻にカーソル A を置きます。A と B の間の時間が測れます",
    ),
    (
        "tip.cursor.b",
        "Puts cursor B at the pointer's time: the time between A and B is measured",
        "ポインターの時刻にカーソル B を置きます。A と B の間の時間が測れます",
    ),
    (
        "tip.view.fit",
        "Shows the whole recording in the view's width",
        "記録の全体を表示の幅に収めます",
    ),
    (
        "tip.view.zoom_in",
        "Makes the waveform wider; the view's left edge stays where it is",
        "波形を拡大します。表示の左端は動きません",
    ),
    (
        "tip.view.zoom_out",
        "Shows a longer time; the view's left edge stays where it is",
        "波形を縮小して、より長い時間を出します。表示の左端は動きません",
    ),
    (
        "tip.view.back",
        "Goes back to the view before the last zoom or move",
        "直前の拡大・移動の前の表示に戻ります",
    ),
    (
        "tip.view.autoset",
        "Zooms to about five periods of the signal and fits the analog lines' scale",
        "信号の約 5 周期が見える拡大率にし、アナログの線の目盛りを合わせます",
    ),
    (
        "tip.range.narrow",
        "Shows only the range selected (or the view): the waveform, the lists and the analysis keep to it",
        "選んだ範囲（なければ見えている所）だけにします。波形・一覧・解析がその範囲になります",
    ),
    (
        "tip.range.whole",
        "Shows the whole recording again after narrowing",
        "絞るのをやめて、記録の全体に戻します",
    ),
    (
        "tip.export.range",
        "Saves the range selected as a recording file of its own; the recording open stays as it is",
        "選んだ範囲だけを別の記録ファイルに保存します。開いている記録は変わりません",
    ),
    (
        "tip.range.open_tab",
        "Opens the range as a recording of its own in a new tab",
        "その範囲だけの記録を新しいタブで開きます",
    ),
    (
        "tip.range.crop",
        "Cuts everything outside the selection from the recording open (undone by Ctrl+Z)",
        "開いている記録から、選択範囲の外を削除します（Ctrl+Z で戻せます）",
    ),
    (
        "tip.view.hidden_out",
        "Takes the hidden channels' thin lanes away altogether, or brings them back as thin lanes",
        "隠したチャンネルの細い行も出さないようにするか、細い行に戻します",
    ),
    (
        "tip.view.show_hidden",
        "Shows every hidden channel as a full lane again",
        "隠したチャンネルを全部、元の行に戻します",
    ),
    (
        "tip.view.read_marks",
        "Shows or hides the bits read, a 0 or a 1 on the data lines, and the small arrows on a clock's lane at the edges they were read at",
        "データ線の上の、読んだビットの 0・1 と、クロックの行の、読んだエッジの小さい矢印を出すか消します",
    ),
    (
        "tip.view.add",
        "Adds another waveform view of the same recording",
        "同じ記録の波形ビューをもう 1 つ足します",
    ),
    (
        "tip.list.add",
        "Adds another list of results below, to see two buses or layers at once",
        "下に結果の一覧をもう 1 つ足します。2 つのバスや層を同時に見られます",
    ),
    (
        "tip.terminal.add",
        "Adds a text view of a bus's bytes below, beside the others",
        "下に、バスのバイトをテキストで読む表示をもう 1 つ足します",
    ),
    (
        "tip.list.detach",
        "Opens the results list in a window of its own",
        "結果の一覧を別のウィンドウで開きます",
    ),
    // what a panel's button opens
    (
        "tip.panel.capture",
        "Opens every setting of the capture: each line's name, hints of buses, pass conditions, rate and length by hand, software trigger, threshold, where to save, presets",
        "取り込みの設定を全部開きます: 線ごとの名前、バスの手がかり、合否の条件、手で決めるレートと長さ、ソフトウェアトリガー、しきい値、保存先、プリセット",
    ),
    (
        "tip.panel.auto",
        "Opens the rules of automation: what the app does by itself, and when",
        "自動化のルールを開きます: いつ、何を自動でするか",
    ),
    (
        "tip.panel.summary",
        "Opens everything the analysis found, top to bottom: the buses, the reading's quality, the recording",
        "解析で分かったことを上から順に開きます: バス、読みの質、記録",
    ),
    (
        "tip.panel.decode",
        "Opens the form that adds a bus: choose its protocol and its lines",
        "バスを足すフォームを開きます。プロトコルと線を選びます",
    ),
    (
        "tip.panel.analysis",
        "Opens the settings' page of what the analysis reads",
        "解析が何を読むかの設定のページを開きます",
    ),
    (
        "tip.panel.run",
        "Opens the test run below: the conditions, and whether each stretch passes",
        "テスト実行を下に開きます: 条件と、区間ごとの合否",
    ),
    (
        "tip.panel.claims",
        "Lists below the buses read in the other recording, to compare with this one's",
        "比較対象の記録で読めたバスを下に並べ、この記録のものと比べます",
    ),
    (
        "tip.panel.drafts",
        "Opens below a place to write a protocol's or a device's definition and try it on this recording",
        "プロトコルやデバイスの定義を書いて、この記録で試す場所を下に開きます",
    ),
    (
        "tip.panel.info",
        "Opens what is known of the recording: device, time, rate, notes",
        "記録についての情報を開きます: デバイス、日時、レート、メモ",
    ),
    (
        "tip.panel.stats",
        "Opens below a table that measures each line's pulse widths, periods, frequency and duty",
        "線ごとのパルス幅・周期・周波数・デューティを測る表を下に開きます",
    ),
    (
        "tip.panel.periods",
        "Opens below every period of one line, to find the ones that differ",
        "1 本の線の周期を 1 つずつ下に並べます。外れたものを探せます",
    ),
    (
        "tip.panel.delays",
        "Opens below the delay from one line's edges to another's",
        "ある線のエッジから別の線のエッジまでの遅れを、下の表で測ります",
    ),
    (
        "tip.panel.spectrum",
        "Opens below the frequency spectrum of an analog line",
        "アナログの線の周波数スペクトルを下に開きます",
    ),
    (
        "tip.panel.xy",
        "Opens below one analog line drawn against another",
        "アナログの線 2 本を X と Y にした図を下に開きます",
    ),
    (
        "tip.panel.persist",
        "Opens below an analog line's sweeps drawn over one another",
        "アナログの線の波形を重ねて描いた図を下に開きます",
    ),
    (
        "tip.panel.compare",
        "Opens another recording to compare with this one: what differs is listed",
        "別の記録を開いてこの記録と比べ、違う所を並べます",
    ),
    (
        "tip.panel.search",
        "Opens the search: words in what was read, errors, edges, short pulses",
        "検索を開きます: 読んだ値や文字、エラー、エッジ、短いパルス",
    ),
    (
        "tip.panel.pattern",
        "Opens below a search for a combination of several lines' levels and edges",
        "複数の線のレベルやエッジの組み合わせを探す表を下に開きます",
    ),
    (
        "tip.panel.markers",
        "Opens below the markers' table: name, note, go there, save a part",
        "マーカーの表を下に開きます: 名前、メモ、移動、その部分の保存",
    ),
    // what a field is for
    (
        "tip.field.device",
        "The device the next capture takes from",
        "次の取り込みで使うデバイスを選びます",
    ),
    (
        "tip.field.lines",
        "The lines the capture takes: with fewer, some devices capture faster",
        "取り込みで使う線を選びます。本数が少ないほど速く取れるデバイスがあります",
    ),
    (
        "tip.field.how",
        "How fast and how long the capture is: chosen for you, or set by hand",
        "取り込みの速さと長さを決めます。おまかせでも、手でも決められます",
    ),
    (
        "tip.field.trigger",
        "Starts the capture at a change of a line instead of at once",
        "すぐにではなく、線の決まった変化から取り込みを始めます",
    ),
    (
        "tip.field.optional",
        "What may be told before capturing: the buses connected, the lines' names, the conditions to pass",
        "取り込む前に伝えておけること: つないだバス、線の名前、合否の条件",
    ),
    (
        "tip.field.go",
        "Starts a capture with what the band shows",
        "帯に出ている設定で取り込みます",
    ),
    (
        "tip.field.headline",
        "What the analysis found, in a line",
        "解析で分かったことの一言です",
    ),
    (
        "tip.field.go_to",
        "Moves the view to a time typed, or to the next or previous error, marker, pattern or failure",
        "入力した時刻、または次・前のエラー、マーカー、パターン、不合格へ表示を移します",
    ),
    (
        "tip.field.range_more",
        "More to do with the range selected: save it, open it beside, cut the rest",
        "選んだ範囲についてのほかの操作: 保存、隣で開く、ほかを削除",
    ),
    (
        "tip.field.time_base",
        "Where the times on the ruler count from",
        "目盛りの時刻をどこから数えるかを選びます",
    ),
    (
        "tip.field.radix",
        "How the values read are written: hex, decimal, binary, ASCII",
        "読んだ値の書き方を選びます: 16 進、10 進、2 進、ASCII",
    ),
    (
        "tip.field.ann_layers",
        "How many rows of what was read are drawn under each bus on the waveform",
        "波形のバスの下に、読んだ結果を何段出すかを決めます",
    ),
    (
        "tip.field.lane_scale",
        "The height of the waveform's lanes: − and + change it, Auto fits them to the window",
        "波形の行の高さです。− と + で変え、「自動」で窓に合わせます",
    ),
    (
        "tip.field.bands",
        "Which bands are drawn over the waveform",
        "波形の上にどの帯を出すかを選びます",
    ),
    (
        "tip.field.csv_every",
        "A row of the CSV at every such interval; empty: a row where any line changes",
        "CSV の 1 行をこの間隔ごとにします。空なら、線が変わる所ごとに 1 行",
    ),
    (
        "tip.field.arrangement",
        "How the panels are arranged, and whether they can be moved",
        "パネルの並べ方と、動かせるかどうかを決めます",
    ),
    // why something cannot be used now
    (
        "why.no_doc",
        "Usable once a recording is open or captured",
        "記録を開くか取り込むと使えます",
    ),
    (
        "why.no_selection",
        "Select a range first: Shift and a drag over the waveform",
        "先に範囲を選びます: 波形の上を Shift を押しながらドラッグ",
    ),
    (
        "why.no_range",
        "The view is the whole recording: zoom in or select a range first",
        "表示が記録の全体です。拡大するか、範囲を選ぶと使えます",
    ),
    (
        "why.not_narrowed",
        "The whole recording is shown already",
        "いまは記録の全体を表示しています",
    ),
    ("why.nothing_hidden", "No lane is hidden", "隠した行はありません"),
    ("why.no_last", "Nothing was captured yet", "まだ取り込んでいません"),
    ("why.capturing", "A capture is running", "取り込み中です"),
    (
        "why.no_analog",
        "This recording has no analog line",
        "この記録にアナログの線はありません",
    ),
    // the lists below: what each is, and what one with nothing in it is for (`Session::bottom_help`)
    ("bottom.channels", "Channel settings", "チャンネルの設定"),
    ("bottom.buses", "Bus settings", "バスの設定"),
    (
        "bottom.tip.results",
        "What the analysis read on a bus, row by row or as text",
        "解析がバスから読んだ中身を、1 行ずつか、テキストで読みます",
    ),
    (
        "bottom.tip.channels",
        "A table of every channel's settings: name, colour, role, trigger. Several rows are changed at once here",
        "全チャンネルの設定の表です: 名前、色、役割、トリガー。複数の行をまとめて変えられます",
    ),
    (
        "bottom.tip.buses",
        "A table of the buses found and how each is read: protocol, lines, speed, settings",
        "見つかったバスと、その読み方の設定の表です: プロトコル、線、速さ、設定",
    ),
    (
        "bottom.tip.text",
        "One more view of a bus's bytes as text, beside the results",
        "バスのバイトをテキストで読む表示を、結果の横にもう 1 つ出したものです",
    ),
    (
        "bottom.help.results_none",
        "What the analysis read comes here, row by row. Open or capture a recording",
        "解析が読んだ中身が 1 行ずつ出ます。記録を開くか取り込んでください",
    ),
    (
        "bottom.help.results_empty",
        "No bus was read yet. \"Add a bus…\" on the Analysis tab reads one whose protocol and lines you give",
        "読めたバスがまだありません。「解析」タブの「バスを足す…」で、プロトコルと線を決めて読ませられます",
    ),
    (
        "bottom.help.channels",
        "Every channel's settings come here as a table. Open a device or a recording",
        "全チャンネルの設定が表で出ます。デバイスを選ぶか、記録を開いてください",
    ),
    (
        "bottom.help.buses",
        "The buses found come here, each with how it is read (protocol, lines, speed), to correct",
        "見つかったバスが、読み方の設定（プロトコル、線、速さ）と一緒に並びます。ここで直せます",
    ),
    ("bottom.detail", "Details of what is chosen", "選んだものの詳細"),
    (
        "bottom.detail_tip",
        "Shows at the right of the lists what the thing chosen is (a result row, a marker, a range, a bus) and what can be done with it",
        "波形や一覧で選んだもの（結果の行、マーカー、範囲、バス）の内容と操作を、一覧の右に出します",
    ),
    // how a results list reads its bus (`ListPick::modes`)
    ("mode.table", "Table", "表"),
    ("mode.text", "Text", "テキスト"),
    ("mode.title", "Read as", "読み方"),
    (
        "mode.table_tip",
        "A row for each thing read: its time, its value, what it is",
        "読んだもの 1 件を 1 行で出します: 時刻、値、何か",
    ),
    (
        "mode.text_tip",
        "The bus's bytes run together as a terminal shows them: to read a log or a message",
        "このバスのバイトを、ターミナルのようにつなげて読みます。ログやメッセージを読むときに",
    ),
    (
        "mode.text_none",
        "This bus's reading has no bytes to read as text",
        "このバスの読みには、テキストで読めるバイトがありません",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn listed() {
        assert_eq!(crate::text::tr("rb.g.how", crate::Lang::Ja), "レートと長さ");
        assert_eq!(
            crate::text::tr("why.no_doc", crate::Lang::En),
            "Usable once a recording is open or captured"
        );
    }
}
