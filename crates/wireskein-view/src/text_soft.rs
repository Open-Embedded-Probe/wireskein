//! The strings of a stream's software trigger in the capture panel (bench/notes/2026-11-25-gui-study.ja.md §18.21):
//! (key, English, Japanese), as `crate::text`'s.

pub const TEXTS: &[(&str, &str, &str)] = &[
    ("soft.trigger", "Software trigger", "ソフトウェアのトリガ"),
    (
        "soft.hint",
        "Decided on this computer from every sample the device streams: only the samples around each trigger are kept, each a segment of its own. The length is then the longest it runs (0: until the windows are taken or it is stopped).",
        "機材が流す全部のサンプルから、このコンピュータで決めます。トリガの前後だけを残し、それぞれを 1 つの区切りにします。長さは一番長く動く時間です（0 なら区切りを取り終えるか止めるまで）。",
    ),
    ("soft.none", "none", "なし"),
    ("soft.pattern", "Pattern", "パターン"),
    ("soft.uart", "UART byte", "UART のバイト"),
    ("soft.i2c", "I2C address", "I2C のアドレス"),
    ("soft.spi", "SPI word", "SPI の値"),
    ("soft.spec", "Written", "記法で書く"),
    ("soft.from_pattern", "From the pattern search", "パターン検索から"),
    (
        "soft.from_pattern_hint",
        "The pattern search's lines, width and stages, by the lines' names",
        "パターン検索の線・幅・段を、線の名前で使います",
    ),
    ("soft.value", "Value", "値"),
    ("soft.baud", "Baud", "ボーレート"),
    ("soft.mode", "Mode", "モード"),
    ("soft.before", "Before", "前"),
    ("soft.after", "After", "後"),
    ("soft.windows", "Windows", "区切りの数"),
    ("soft.windows_hint", "0: until stopped", "0 なら止めるまで"),
    (
        "soft.no_pattern",
        "The pattern search asks for nothing yet",
        "パターン検索がまだ何も指定していません",
    ),
    (
        "soft.spec_hint",
        "A=rise,B=1; pulse(A)>10us; uart(RX,115200)=0x55",
        "A=rise,B=1; pulse(A)>10us; uart(RX,115200)=0x55",
    ),
];
