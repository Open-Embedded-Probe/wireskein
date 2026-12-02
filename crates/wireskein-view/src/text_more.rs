//! The strings of the tools' bands on the waveform, the tables written out, a bus's value in the pattern search
//! and the measurements, in English and Japanese (`text::tr` looks in every table).

/// (key, English, Japanese).
pub const TEXTS: &[(&str, &str, &str)] = &[
    // bands
    ("bands.title", "Bands on the waveform", "波形の帯"),
    ("bands.limits", "Limits' failures", "限界の外れ"),
    ("bands.pattern", "Pattern's hits", "パターンの当たり"),
    ("bands.delays", "Delays out of line", "外れた遅れ"),
    (
        "bands.hint",
        "Click a band to show it; the menu here turns each kind on or off",
        "帯をクリックでそこを表示。ここのメニューで種類ごとに出す・出さない",
    ),
    // tables written out
    ("export.csv", "CSV", "CSV"),
    ("export.json", "JSON", "JSON"),
    ("export.table", "Export", "書き出す"),
    ("export.fails", "Failures as CSV", "外れを CSV で"),
    // a bus's value
    ("stats.value", "Value", "値"),
    ("stats.words", "Words", "語"),
    ("stats.stretches", "Stretches", "区間"),
    ("busval.bus", "Bus value", "バスの値"),
    ("busval.none", "No bus", "バスなし"),
    ("busval.add", "Measure a bus's value…", "バスの値を測る…"),
    ("busval.remove", "Stop measuring it", "測るのをやめる"),
    (
        "busval.hint",
        "A value (0x50, 80, 0b101), not equal (!=5), a range (0x10..0x1f) or outside it (!16..31); empty: none",
        "値（0x50、80、0b101）、等しくない（!=5）、範囲（0x10..0x1f）、その外（!16..31）。空なら条件なし",
    ),
    (
        "busval.sources_hint",
        "A parallel bus of the channels, or the values of an analysis's layer",
        "線を束ねたバス、または解析の層の値",
    ),
];
