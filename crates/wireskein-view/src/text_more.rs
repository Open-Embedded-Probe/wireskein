//! The strings of the tools' bands on the waveform, the tables written out, a bus's value in the pattern search
//! and the measurements, and of the lanes' names and tips (`lane_info`), in English and Japanese (`text::tr` looks
//! in every table).

/// (key, English, Japanese).
pub const TEXTS: &[(&str, &str, &str)] = &[
    // bands
    ("bands.title", "Bands on the waveform", "波形上の帯"),
    ("bands.limits", "Limits' failures", "リミットの不合格"),
    ("bands.pattern", "Pattern's hits", "パターンの一致"),
    ("bands.delays", "Delays out of line", "リミット外の遅延"),
    (
        "bands.hint",
        "Click a band to show it; the menu here turns each kind on or off",
        "帯をクリックするとその箇所を表示します。このメニューで種類ごとに表示・非表示を切り替えます",
    ),
    // tables written out
    ("export.csv", "CSV", "CSV"),
    ("export.json", "JSON", "JSON"),
    ("export.table", "Export", "エクスポート"),
    ("export.fails", "Failures as CSV", "不合格を CSV で"),
    // a bus's value
    ("stats.value", "Value", "値"),
    ("stats.words", "Words", "ワード数"),
    ("stats.stretches", "Stretches", "区間数"),
    ("busval.bus", "Bus value", "バスの値"),
    ("busval.none", "No bus", "バスなし"),
    ("busval.add", "Measure a bus's value…", "バスの値を測定…"),
    ("busval.remove", "Stop measuring it", "測定をやめる"),
    (
        "busval.hint",
        "A value (0x50, 80, 0b101), not equal (!=5), a range (0x10..0x1f) or outside it (!16..31); empty: none",
        "値（0x50、80、0b101）、不一致（!=5）、範囲（0x10..0x1f）、範囲外（!16..31）。空欄なら条件なし",
    ),
    (
        "busval.sources_hint",
        "A parallel bus of the channels, or the values of an analysis's layer",
        "チャンネルを束ねたパラレルバス、または解析結果のレイヤーの値",
    ),
    // the annotation layers' names (`lane_info::layer_name`) and what their items are (`lane_info::layer_about`)
    ("layer.transactions", "transactions", "トランザクション"),
    ("layer.transfers", "transfers", "転送"),
    ("layer.frames", "frames", "フレーム"),
    ("layer.conditions", "START/STOP", "START/STOP"),
    ("layer.words", "words", "ワード"),
    ("layer.bits", "bits", "ビット"),
    ("layer.blocks", "bit time", "ビット幅"),
    ("layer.lines", "text lines", "テキスト行"),
    ("layer.bytes", "bytes", "バイト"),
    ("layer.chars", "characters", "文字"),
    ("layer.breaks", "breaks", "ブレーク"),
    ("layer.packets", "packets", "パケット"),
    ("layer.messages", "messages", "メッセージ"),
    (
        "layer_about.transactions",
        "Each exchange from a START to a STOP or a repeated START: R (read) or W (write), the address and the data bytes; NACK when the address was not acknowledged",
        "START から STOP（または繰り返し START）までの 1 回のやり取り。R（読み出し）か W（書き込み）、アドレス、データのバイト。アドレスに応答がなければ NACK",
    ),
    (
        "layer_about.transfers",
        "Each transfer while CS is active: every data line's bits in hex",
        "CS が有効な間の 1 回の転送。データ線ごとのビットを 16 進で",
    ),
    (
        "layer_about.frames",
        "Each frame the reading took on the clock, with its length in bits (how the bus framed its data, under what it carried)",
        "クロックで読み取ったフレームと、その長さ（ビット数）。運んだ中身ではなく、データの区切り方を示す補助の情報です",
    ),
    (
        "layer_about.conditions",
        "START (S), repeated START (Sr) and STOP (P): the data line changing while the clock is high, at an instant",
        "START（S）・繰り返し START（Sr）・STOP（P）。クロックが High の間にデータ線が変わった瞬間です",
    ),
    (
        "layer_about.words",
        "Each data line's words as sampled, in hex, a lane for each line (I2C: a byte and its acknowledge, ACK or NACK)",
        "データ線ごとに取り込んだワード（16 進）。線ごとに 1 段。I2C ではバイトとその応答（ACK / NACK）です",
    ),
    (
        "layer_about.bits",
        "Each bit sampled on the clock",
        "クロックで取り込んだ 1 ビットずつ",
    ),
    (
        "layer_about.blocks",
        "Stretches the UART was read at one bit time: the bit time and the baud it gives (how the characters were timed, not what they say)",
        "同じビット幅で UART を読んだ区間。ビット幅と、それに当たるボーレート（文字の中身ではなく、読み取りの時間の基準です）",
    ),
    (
        "layer_about.lines",
        "The text, a line up to each newline",
        "改行ごとに区切ったテキスト",
    ),
    (
        "layer_about.bytes",
        "Each character's data in hex, from its start bit to its stop bit",
        "各文字のデータ（16 進）。スタートビットからストップビットまで",
    ),
    (
        "layer_about.chars",
        "Each character as text ('H'; hex when it cannot be printed), an error when its stop bit was wrong",
        "各文字（表示できない文字は 16 進）。ストップビットが合わない文字はエラー",
    ),
    (
        "layer_about.breaks",
        "Breaks: the line held low for longer than a character",
        "ブレーク（1 文字より長く Low に保たれた区間）",
    ),
    ("layer_about.packets", "Each packet", "パケットごと"),
    ("layer_about.messages", "Each message", "メッセージごと"),
    // a lane's tip (`Session::lane_tip`)
    ("lane.items", "{n} items", "{n} 件"),
    (
        "lane.i2c_row",
        "This row follows the zoom: each word (the address with W or R, a byte, NAK when not acknowledged) with S, Sr and P at START, repeated START and STOP where the words have room; a transaction as one box where not",
        "この行は拡大率に合わせて変わります: ワードに幅があればワードごと（アドレスは W か R 付き、ほかはバイト、応答なしは NAK）と、START・繰り返し START・STOP の位置に S・Sr・P。幅がなければトランザクションごとの箱",
    ),
    (
        "lane.spi_row",
        "This row follows the zoom: each word this data line carried where the words have room; what it carried in a transfer as one box where not",
        "この行は拡大率に合わせて変わります: ワードに幅があれば、このデータ線のワードごと。幅がなければ、転送ごとに、この線が運んだ値を 1 つの箱",
    ),
    (
        "lane.uart_row",
        "This row follows the zoom: each character where the characters have room; a text line as one box where not",
        "この行は拡大率に合わせて変わります: 文字に幅があれば 1 文字ずつ。幅がなければ、テキスト行ごとに 1 つの箱",
    ),
    ("rows.hide", "Hide {row}", "{row} を隠す"),
    (
        "rows.more",
        "Rows hidden: {n}. Press to show",
        "{n} 行を隠しています。押すと表示",
    ),
    (
        "rows.last",
        "A bus's last row is not hidden: untick \"On the waveform\" to hide the bus",
        "バスの最後の 1 行は隠せません。バスごと消すには「波形に表示」のチェックを外してください",
    ),
    ("rows.title", "Rows on the waveform", "波形に出す行"),
    (
        "lane.bits_room",
        "Drawn at a zoom where each bit has room; zoom in to see them",
        "1 ビットずつに幅がある拡大率でだけ出ます。見るには拡大してください",
    ),
    ("lane.recorded_as", "recorded as", "記録での名前"),
    ("lane.analog", "Analog channel", "アナログチャンネル"),
    (
        "lane.no_bus",
        "No bus was found on this channel",
        "このチャンネルではバスが見つかっていません",
    ),
    ("lane.not_analysed", "Not analysed yet", "まだ解析していません"),
    ("lane.changes", "{n} changes in this part", "この区画での変化 {n} 回"),
    (
        "lane.measured",
        "{freq} · duty {duty}% (as last measured)",
        "{freq} · デューティ {duty}%（直近の測定）",
    ),
    // the list's heads of a result's terse fields (`text::field_title`)
    ("field.kind", "Event", "イベント"),
    ("field.unit_samples", "Bit time (ticks)", "ビット幅（tick）"),
    ("field.bits", "Bits", "ビット数"),
    ("field.pin", "Line", "チャンネル"),
    ("field.high_ns", "Clock high (ns)", "クロック High（ns）"),
    ("field.period_ns", "Clock period (ns)", "クロック周期（ns）"),
    ("field.scl_low_ticks", "SCL low (ticks)", "SCL Low（tick）"),
];
