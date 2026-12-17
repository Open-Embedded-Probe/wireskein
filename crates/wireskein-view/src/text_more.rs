//! The strings of the tools' bands on the waveform, the tables written out, a bus's value in the pattern search
//! and the measurements, in English and Japanese (`text::tr` looks in every table).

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
];
