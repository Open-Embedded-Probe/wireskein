//! The strings of the ribbon (`ribbon`), the line of results (`results::ResultLine`), a lane's label, the channels'
//! table (`chantable`) and the buses' table (`bustable`), in English and Japanese (`text::tr` looks in every
//! table). `{name}` is filled in.

/// (key, English, Japanese).
pub const TEXTS: &[(&str, &str, &str)] = &[
    // the ribbon's tabs
    ("rb.capture", "Capture", "取り込み"),
    ("rb.channels", "Channels", "チャンネル"),
    ("rb.analysis", "Analysis", "解析"),
    ("rb.tools", "Measure", "測定"),
    ("rb.view", "View", "表示"),
    ("rb.fold", "Fold the band", "帯をたたむ"),
    ("rb.unfold", "Keep the band open", "帯を出したままにする"),
    ("rb.menu", "Menu", "メニュー"),
    ("rb.more_groups", "More of this band", "この帯のほかの項目"),
    ("rb.summary", "Capture", "取り込み"),
    (
        "rb.summary_tip",
        "What the next capture takes. Press for the Capture tab",
        "次の取り込みの内容。押すと「取り込み」タブを開きます",
    ),
    ("rb.close", "Close", "閉じる"),
    // capture
    ("rb.lines", "Lines", "線"),
    ("rb.lines_of", "{on} of {n}", "{on} / {n} 本"),
    ("rb.lines_title", "Lines the capture takes", "取り込みで使う線"),
    (
        "rb.lines_hint",
        "A line's name, colour and trigger: press its name at the left of the waveform, or the channels' table below",
        "線ごとの名前・色・トリガーは、波形の左の名前を押すか、下の「チャンネルの設定」で決めます",
    ),
    ("rb.buses_given", "Buses given", "バスの指定"),
    ("rb.conditions", "Pass conditions", "合否"),
    ("rb.none_given", "none", "なし"),
    ("rb.n_given", "{n} given", "{n} 個"),
    ("rb.find_auto", "found by itself", "自動で探す"),
    ("rb.more", "More", "ほか"),
    ("rb.go", "Capture", "取り込む"),
    ("rb.rescan", "Look again", "再検索"),
    ("rb.connected", "connected", "つながっています"),
    ("rb.not_connected", "not connected", "未接続"),
    (
        "rb.trigger_hint",
        "or by the mark beside a line's name",
        "線の名前の横の印でも決められます",
    ),
    ("rb.position", "Position", "位置"),
    // channels
    // the card of the channels chosen (`chancard`)
    ("card.look", "Name and look", "名前と見た目"),
    ("card.place", "Height and place", "高さと並び"),
    ("card.short", "Short pulses", "短いパルス"),
    (
        "card.measure",
        "Measure this channel (opens below)",
        "このチャンネルを測る（下に開く）",
    ),
    (
        "card.table",
        "All the channels in a table…",
        "すべてのチャンネルを表で…",
    ),
    (
        "card.table_tip",
        "Opens the channels' table below: every channel's settings at once",
        "下の「チャンネルの設定」を開きます。全チャンネルの設定を一度に見て変えられます",
    ),
    (
        "card.open",
        "{name}: press for this channel's settings",
        "{name}: 押すとこのチャンネルの設定が開きます",
    ),
    ("card.title", "Settings of {name}", "{name} の設定"),
    ("rb.no_target", "No channel chosen", "チャンネルを選んでいません"),
    (
        "rb.no_target_hint",
        "Press a channel's name at the left of the waveform, or tick rows of the channels' table below",
        "波形の左の名前を押すか、下の「チャンネルの設定」でチェックを付けます",
    ),
    ("rb.n_channels", "{n} channels", "{n} 本"),
    (
        "rb.n_same",
        "{n} lines: a change goes to all",
        "{n} 本・変えると全部変わる",
    ),
    ("rb.unchoose", "Let go", "選択を外す"),
    ("rb.prev", "The channel before", "前のチャンネル"),
    ("rb.next", "The channel after", "次のチャンネル"),
    ("rb.each_name", "named one at a time", "1 本ずつ決めます"),
    ("rb.order", "Order", "順番"),
    ("rb.up", "Up", "上へ"),
    ("rb.down", "Down", "下へ"),
    ("rb.height_auto", "auto", "自動"),
    ("rb.no_group", "none", "なし"),
    ("rb.new_group", "A new group", "新しいグループ"),
    ("rb.role", "Role", "役割"),
    ("rb.role_found", "{role} (found by itself)", "{role}（自動で見つけた）"),
    ("rb.role_given", "{role} (given by hand)", "{role}（手で決めた）"),
    ("rb.role_none", "none found", "見つかっていません"),
    (
        "rb.role_each",
        "roles are given one at a time",
        "役割は 1 本ずつ決めます",
    ),
    ("rb.add_bus_here", "Add a bus on this line…", "この線でバスを足す…"),
    ("rb.read_as_bus", "Read as a bus…", "バスとして読む…"),
    (
        "rb.role_fix_hint",
        "Corrected, it is read again",
        "違えば直すと読み直します",
    ),
    (
        "rb.next_capture",
        "Capture (from the next one)",
        "取り込み（次の取り込みから）",
    ),
    ("rb.filter", "Display filter", "表示のフィルター"),
    ("rb.hide_short", "Hide short pulses", "短いパルスを隠す"),
    ("rb.shorter", "and shorter", "より短い"),
    ("rb.analog", "Analog", "アナログ"),
    ("rb.mixed", "(differ)", "（まちまち）"),
    // analysis
    ("rb.all_results", "See every result…", "すべての結果を見る…"),
    ("rb.reading", "How it is read", "読み方"),
    // tools
    ("rb.compare_with", "With another recording…", "別の記録と比べる…"),
    ("rb.rules", "Rules…", "ルール…"),
    // view
    ("rb.lanes", "Lanes' height", "行の高さ"),
    (
        "tip.lanes_auto",
        "The lanes' height follows the window's: as tall as fits. A value typed or − / + leaves it",
        "行の高さを窓の高さに合わせて自動で決めます。値を入れるか − / + を押すと自動をやめます",
    ),
    ("rb.taller", "Taller", "高く"),
    ("rb.lower", "Lower", "低く"),
    // the start
    ("start.with", "Captures with {what}", "{what} で取り込みます"),
    ("start.choose_device", "Choose a device", "デバイスを選んでください"),
    (
        "start.open_device",
        "The device chosen is not open: choose it again",
        "選んだデバイスを開けていません。もう一度選んでください",
    ),
    (
        "start.not_opened",
        "The device could not be opened: {why}",
        "デバイスを開けませんでした: {why}",
    ),
    (
        "start.after_device",
        "Once a device is chosen",
        "デバイスを選ぶと決められます",
    ),
    (
        "start.trigger_lines",
        "Wait for a change of a line…",
        "線の変化を待ってから取り込む…",
    ),
    (
        "start.trigger_tip",
        "Each line taken, with the conditions the device can wait for: ↑ rising edge, ↓ falling edge, H high, L low. The device has one trigger: on another line it leaves the one before. Pressed again: off",
        "取り込む線ごとに、デバイスが待てる条件を選びます: ↑ 立ち上がり、↓ 立ち下がり、H High の間、L Low の間。デバイスのトリガーは 1 つで、別の線に付けると前の線から外れます。もう一度押すと外れます",
    ),
    ("start.other", "Or", "または"),
    // the trigger's mark
    ("trig.none", "No trigger on this line", "この線にトリガーなし"),
    ("trig.rise", "Rising edge", "立ち上がり"),
    ("trig.fall", "Falling edge", "立ち下がり"),
    ("trig.high", "High level", "High の間"),
    ("trig.low", "Low level", "Low の間"),
    ("trig.none_short", "None", "なし"),
    (
        "trig.not_here",
        "This device has no trigger of that kind as it is set",
        "このデバイスの今の設定では、その種類のトリガーは使えません",
    ),
    ("trig.mark", "Trigger of {line}: {mark}", "{line} のトリガー: {mark}"),
    (
        "trig.no_device",
        "The trigger is set once a device with one is open",
        "トリガーのあるデバイスを開くと決められます",
    ),
    // the line of results
    ("rl.add_bus", "Add a bus", "バスを足す"),
    ("rl.channels", "{n} channels", "{n} チャンネル"),
    ("rl.waiting", "Waiting for the trigger", "トリガー待ち"),
    (
        "wave.note_capturing",
        "Capturing from {device}… The waveform appears here as soon as samples arrive.",
        "{device} から取り込み中… サンプルが届くと、ここに波形が出ます。",
    ),
    (
        "wave.note_waiting",
        "Waiting for the trigger on {device}… The waveform appears here once it comes.",
        "{device} でトリガーを待っています… トリガーが来ると、ここに波形が出ます。",
    ),
    ("rl.taken", "taken", "受けた量"),
    ("rl.backlog", "backlog", "遅れ"),
    ("rl.lost", "{n} lost", "欠落 {n}"),
    ("rl.more_problems", "{n} more", "ほか {n} 件"),
    ("rl.trigger_now", "Trigger now", "今すぐトリガー"),
    // a lane's label
    ("ll.too_slow", "rate too low?", "レート不足？"),
    ("ll.noisy", "noise", "ノイズ"),
    ("ll.stopped", "stopped", "停止"),
    ("ll.oscillating", "oscillating", "発振"),
    ("ll.show", "Show {line}", "{line} を表示"),
    ("ll.hide", "Hide {line}", "{line} を隠す"),
    ("ll.drag", "Drag to reorder", "ドラッグで並べ替え"),
    // how a results list is told what to show (`listpick`)
    ("pick.sure", "Confirmed", "確定"),
    ("pick.candidates", "Candidates", "候補"),
    ("pick.more", "{n} more", "ほか {n} 件"),
    ("pick.filter", "Bus name", "バスの名前で絞り込み"),
    ("pick.buses", "Bus", "バス"),
    ("pick.layers", "Layer", "層"),
    ("pick.all", "Every bus", "すべてのバス"),
    ("pick.none", "No bus matches", "当てはまるバスはありません"),
    // lanes above or below what the view shows (`Session::lanes_more`)
    ("ll.more_above", "▲ {n} more", "▲ ほか {n} 行"),
    ("ll.more_below", "▼ {n} more", "▼ ほか {n} 行"),
    (
        "ll.more_above_said",
        "{n} more lanes above: show them",
        "上にほか {n} 行: 送って表示",
    ),
    (
        "ll.more_below_said",
        "{n} more lanes below: show them",
        "下にほか {n} 行: 送って表示",
    ),
    // the channels' table
    ("ct.look", "Look and role", "見た目・役割"),
    ("ct.role", "Role (correct it if wrong)", "役割（違えば直す）"),
    ("ct.use", "Use in the capture", "取り込みで使う"),
    ("ct.use_short", "Use", "使う"),
    ("ct.threshold", "Threshold", "しきい値"),
    ("ct.fixed", "fixed by the device", "この機材は固定"),
    ("ct.default", "the device's own", "デバイスの既定"),
    ("ct.glitch", "Hide short pulses", "短いパルスを隠す"),
    ("ct.digitised", "Digital at", "デジタル化のしきい値"),
    ("ct.count", "{n} channels", "{n} 本"),
    ("ct.count_of", "{n} of {m} channels", "{m} 本中 {n} 本"),
    (
        "ct.filter_tip",
        "Rows with these words in a name, a role or a group",
        "名前・役割・グループにこの言葉がある行だけ",
    ),
    ("ct.sort", "Sort by {col}", "{col} で並べ替え"),
    ("ct.sort_desc", "Sort by {col}, the other way", "{col} で逆順に並べ替え"),
    ("ct.sort_off", "Back to the lanes' order", "行の並び順に戻す"),
    (
        "ct.ticked",
        "{n} ticked: the row at the top changes them all",
        "{n} 本を選択中: 一番上の行で、まとめて変えられます",
    ),
    (
        "ct.before",
        "{n} lines taken: names and the trigger can be set before capturing",
        "{n} 本・取り込む前に名前とトリガーを決められます",
    ),
    (
        "ct.no_device",
        "No device open: its lines are listed here once one is",
        "デバイスを開くと、その線がここに並びます",
    ),
    (
        "ct.after_capture",
        "How a line looks is set once there is a recording",
        "見た目は、記録ができてから決められます",
    ),
    (
        "ct.no_line",
        "The device open has no line {line}",
        "開いているデバイスに {line} はありません",
    ),
    ("ct.pick", "Tick {line}", "{line} を選ぶ"),
    ("ct.pick_all", "Tick all", "すべて選ぶ"),
    ("ct.bulk", "The rows ticked", "選んだ行"),
    ("ct.filter", "name or role", "名前・役割で絞る"),
    (
        "ct.many_hint",
        "Ctrl, Shift or the ticks at the left for several",
        "Ctrl・Shift か左のチェックで複数",
    ),
    ("ct.of", "{what} of {line}", "{line} の{what}"),
    // the buses' table
    ("bt.title", "Buses", "バス"),
    ("bt.text", "Text", "文字"),
    ("bt.protocol", "Protocol", "プロトコル"),
    ("bt.lines", "Lines by role", "役割ごとの線"),
    ("bt.count", "Read", "読めた数"),
    ("bt.verdict", "How sure", "確かさ"),
    ("bt.settings", "Settings", "設定"),
    ("bt.not", "Not", "次ではない:"),
    ("bt.by_hand", "given by hand", "手で決めた"),
    ("bt.none", "No bus found", "バスは見つかっていません"),
    ("bt.tools", "With this bus", "このバスで"),
    // the lists below
    ("bottom.fold", "Fold", "たたむ"),
    ("bottom.unfold", "Unfold", "ひらく"),
    ("bottom.detail_of", "Chosen", "選んだもの"),
];

#[cfg(test)]
mod tests {
    #[test]
    fn listed() {
        assert_eq!(crate::text::tr("rb.capture", crate::Lang::Ja), "取り込み");
        assert_eq!(crate::text::tr("trig.rise", crate::Lang::En), "Rising edge");
    }
}
