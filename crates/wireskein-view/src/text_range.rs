//! The strings of ranges and markers (`range`: the view narrowed, the notes of the line of results, the markers'
//! table), in English and Japanese (`text::tr` looks in every table). `{name}` is filled in.

/// (key, English, Japanese).
pub const TEXTS: &[(&str, &str, &str)] = &[
    // the line of results' notes
    (
        "range.shown",
        "Showing {a} – {b} of {n}",
        "全体 {n} のうち {a}〜{b} を表示",
    ),
    ("range.analyzed", "Analyzed {a} – {b} only", "解析は {a}〜{b} だけ"),
    ("range.analyze_all", "Analyze all", "全体を解析"),
    (
        "range.offer",
        "{p}% of the recording is quiet before and after",
        "前後の {p}% は動きなし",
    ),
    ("range.hidden", "{n} markers hidden", "マーカー {n} 個を非表示"),
    (
        "range.rows_out",
        "Hidden lanes left out: {n}",
        "隠した {n} 行を出していません",
    ),
    ("range.rows_show", "Show them all", "すべて表示"),
    ("range.rows_thin", "Show them thin", "細い行で出す"),
    // the View tab's group of the hidden channels' lanes
    ("rb.hidden_lanes", "Hidden lanes", "隠した行"),
    (
        "rb.short.view.hidden_out",
        "Leave hidden lanes out",
        "隠した行を出さない",
    ),
    ("rb.hidden_thin", "Show hidden lanes thin", "隠した行を細く出す"),
    // the View tab's group of the marks where the readings took their bits (`reads`), and a mark's words
    ("rb.reads", "Bits where read", "読んだビット"),
    (
        "rb.short.view.read_marks",
        "Hide the bits on the waveform",
        "波形の上のビットを消す",
    ),
    (
        "rb.reads_show",
        "Show the bits on the waveform",
        "波形の上にビットを出す",
    ),
    ("reads.here", "Read here: {read}", "ここで読んだ: {read}"),
    // what the bit is of its frame
    ("reads.nth", "bit {n}", "ビット {n}"),
    ("reads.parity", "parity", "パリティ"),
    ("reads.start", "start bit", "スタートビット"),
    ("reads.stop", "stop bit", "ストップビット"),
    ("reads.stuffed", "stuffed, no data", "スタッフビット（データではない）"),
    ("reads.ack", "acknowledge", "ACK"),
    (
        "reads.asks",
        "no data: chooses the next reading's input and gain",
        "データではない（次の値の入力とゲインの指定）",
    ),
    ("reads.here_bare", "Read here", "ここで読んだ"),
    // the ribbon's group
    ("rb.range", "Range", "範囲"),
    // the commands' names under that caption (`ribbon::short_label`)
    ("rb.short.range.narrow", "Narrow", "絞る"),
    // (its name says what it does in a bracket: on the band that pushed a whole group out of the room)
    ("rb.short.view.autoset", "Autoset", "オートセット"),
    ("rb.short.view.back", "Previous view", "前の表示"),
    ("rb.short.range.whole", "Back to all", "全体に戻す"),
    ("rb.short.export.range", "Save as…", "別名で保存…"),
    ("rb.short.range.open_tab", "In a new tab", "新しいタブで開く"),
    ("rb.short.range.crop", "Keep only the selection", "選択範囲だけ残す"),
    (
        "rb.short.marker.from_range",
        "Selection to a marker",
        "選択範囲をマーカーに",
    ),
    (
        "rb.short.marker.hide_all",
        "Hide or show every marker",
        "マーカーをすべて隠す／出す",
    ),
    ("tb.shown", "From the start of the range", "範囲の先頭から"),
    // what cannot be done
    ("msg.empty_range", "an empty range", "範囲が空です"),
    (
        "msg.already_whole",
        "all of the recording is shown already",
        "すでに全体を表示しています",
    ),
    (
        "msg.no_active",
        "no change in the recording to narrow to",
        "絞る先の動きがありません",
    ),
    (
        "msg.cut_made_up_many",
        "this range of a made-up recording has too many changes to make a recording of (select a shorter one)",
        "合成の記録のこの範囲は変化が多すぎて、記録として切り出せません（短い範囲を選んでください）",
    ),
    (
        "msg.cut_made_up_wait",
        "the made-up recording's summary is still being built up to this range: try again in a moment",
        "合成の記録の要約をこの範囲までまだ作っています。少し待ってからもう一度",
    ),
    (
        "msg.outside_shown",
        "outside the range shown (show the whole recording first)",
        "表示している範囲の外です（先に「全体に戻す」）",
    ),
    (
        "msg.no_marker_ranges",
        "no marker shown to write a file for",
        "ファイルにするマーカーがありません",
    ),
    ("msg.exists", "is there already", "はすでにあります"),
    (
        "msg.marker_files",
        "{n} files written",
        "{n} 個のファイルを保存しました",
    ),
    // the edits' names
    ("edit.what.narrow", "Change the range shown", "表示範囲の変更"),
    ("edit.what.cut", "Cut the recording", "記録の切り詰め"),
    (
        "edit.what.hide_marker",
        "Hide or show a marker",
        "マーカーの表示切り替え",
    ),
    // the markers' table
    // the button that opens a table's words of use (they are not put over the table: its rows have the room)
    ("mk.help", "How markers are used", "マーカーの使い方"),
    ("mk.name", "Name", "名前"),
    ("mk.at", "Time", "時刻"),
    ("mk.length", "Length", "長さ"),
    ("mk.note", "Note", "メモ"),
    ("mk.to_next", "up to the next marker", "次のマーカーまで"),
    ("mk.select", "Select", "選ぶ"),
    (
        "mk.select_tip",
        "Select its range (with Shift: from the marker selected before to this one)",
        "その範囲を選択（Shift を押しながら: 前に選んだマーカーからここまで）",
    ),
    ("mk.narrow", "Narrow", "絞る"),
    ("mk.analyze", "Analyze", "解析"),
    ("mk.save", "Save as…", "別名で保存…"),
    ("mk.tab", "New tab", "新しいタブ"),
    ("mk.hide", "Hide", "隠す"),
    ("mk.show", "Show", "表示"),
    ("mk.hide_all", "Hide all", "すべて隠す"),
    ("mk.show_all", "Show all markers", "すべて表示"),
    ("mk.hidden", "hidden", "非表示"),
    ("mk.outside", "outside the range shown", "表示範囲の外"),
    (
        "mk.split_dir",
        "Folder to write a file per marker into",
        "マーカーごとのファイルを保存するフォルダ",
    ),
];
