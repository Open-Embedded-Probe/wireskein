//! The strings of a stream's software trigger in the capture panel (bench/notes/2026-11-25-gui-study.ja.md §18.21):
//! (key, English, Japanese), as `crate::text`'s.

pub const TEXTS: &[(&str, &str, &str)] = &[
    (
        "cap.marks_not_kept",
        "Markers placed while capturing are not on it (where they lie in what was kept is not known)",
        "取り込み中に置いたマーカーは付けていません（残した範囲の中での位置が決まりません）",
    ),
    ("soft.trigger", "Software trigger", "ソフトウェアトリガー"),
    (
        "soft.hint",
        "Decided on this computer from every sample the device streams: only the samples around each trigger are kept, each a segment of its own. The length is then the longest it runs (0: until the windows are taken or it is stopped).",
        "デバイスがストリーミングする全サンプルを、このコンピューターで判定します。トリガーの前後だけを残し、それぞれを 1 つのセグメントにします。このとき取り込み長は最大の実行時間になります（0 ならセグメント数に達するか停止するまで）。",
    ),
    ("soft.none", "none", "なし"),
    ("soft.pattern", "Pattern", "パターン"),
    ("soft.uart", "UART byte", "UART のバイト"),
    ("soft.i2c", "I2C address", "I2C のアドレス"),
    ("soft.spi", "SPI word", "SPI のワード"),
    ("soft.spec", "Written", "式で指定"),
    ("soft.from_pattern", "From the pattern search", "パターン検索から"),
    (
        "soft.from_pattern_hint",
        "The pattern search's lines, width and stages, by the lines' names",
        "パターン検索のチャンネル・幅・ステージを、チャンネル名で使います",
    ),
    ("soft.value", "Value", "値"),
    ("soft.baud", "Baud", "ボーレート"),
    ("soft.mode", "Mode", "モード"),
    ("soft.before", "Before", "前"),
    ("soft.after", "After", "後"),
    ("soft.windows", "Windows", "セグメント数"),
    ("soft.windows_hint", "0: until stopped", "0 なら停止するまで"),
    (
        "soft.no_pattern",
        "The pattern search asks for nothing yet",
        "パターン検索にまだ条件が指定されていません",
    ),
    (
        "soft.spec_hint",
        "A=rise,B=1; pulse(A)>10us; uart(RX,115200)=0x55",
        "A=rise,B=1; pulse(A)>10us; uart(RX,115200)=0x55",
    ),
];
