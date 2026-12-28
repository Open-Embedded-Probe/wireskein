//! The strings of the start screen (`crate::start`) and of the capture's settings in four steps (`crate::plan`:
//! what to measure, the rate it wants, the pass conditions), in English and Japanese (`text::tr` looks in every
//! table). `{name}` is filled in.

/// (key, English, Japanese).
pub const TEXTS: &[(&str, &str, &str)] = &[
    // the start screen
    ("start.title", "WireSkein", "WireSkein"),
    ("start.new", "New capture", "新しく取り込む"),
    ("start.open", "Open a file", "ファイルを開く"),
    ("start.demo", "Try the demo", "デモで試す"),
    (
        "start.demo_hint",
        "No hardware needed: the demo device sends a UART, I2C and SPI",
        "実機なしで試せます（デモデバイスが UART・I2C・SPI を送ります）",
    ),
    ("start.devices", "Connected devices", "つながっているデバイス"),
    (
        "start.no_devices",
        "No device connected",
        "つながっているデバイスはありません",
    ),
    ("start.recent", "Recent files", "最近使ったファイル"),
    ("start.forget_recent", "Forget these", "一覧を消す"),
    ("start.no_recent", "None yet", "まだありません"),
    ("start.presets", "Presets", "プリセット"),
    ("start.no_presets", "None kept yet", "保存したプリセットはありません"),
    ("start.channels", "{n} channels", "{n} チャンネル"),
    ("start.up_to", "up to {rate}", "最大 {rate}"),
    // the devices' names in a list (`start::device_label`; the English as the drivers give them)
    (
        "dev.demo_buses",
        "the demo device (UART, I2C and SPI, no hardware)",
        "デモデバイス（UART・I2C・SPI、実機なし）",
    ),
    (
        "dev.demo_counter",
        "the demo device (a counter, no hardware)",
        "デモデバイス（カウンター、実機なし）",
    ),
    (
        "dev.demo_analog",
        "the demo device (voltages: UART, I2C and a sine, no hardware)",
        "デモデバイス（電圧: UART・I2C・正弦波、実機なし）",
    ),
    ("dev.oep", "OEP probe {unit}{product}", "OEP プローブ {unit}{product}"),
    ("dev.paren", " ({what})", "（{what}）"),
    (
        "dev.sigrok",
        "{model}{serial} ({n} lines, {cli})",
        "{model}{serial}（{n} 本、{cli}）",
    ),
    ("web.usb_add", "Add a USB probe…", "USB のプローブを追加…"),
    (
        "web.usb_add_tip",
        "Choose an OEP probe in the browser's list. It is asked once: from then on the probe is listed here whenever it \
         is plugged in",
        "ブラウザの一覧から OEP プローブを選びます。選ぶのは最初の 1 回だけで、次からはつなぐとここに表示されます",
    ),
    (
        "web.usb_ok",
        "An OEP probe on USB can be captured from in this browser. Other devices need the desktop app",
        "USB につないだ OEP プローブから、このブラウザで取り込めます（ほかの機器はデスクトップアプリで）",
    ),
    (
        "web.usb_no_usb",
        "This browser cannot reach USB devices (Chrome and Edge on a computer can). Use the demo device here, or the \
         desktop app for a real one",
        "このブラウザは USB 機器を使えません（パソコンの Chrome か Edge なら使えます）。ここではデモデバイスを、実機にはデスクトップアプリを使ってください",
    ),
    (
        "web.usb_no_wait",
        "This version of the browser cannot capture from a USB probe: update it, or use the desktop app",
        "このバージョンのブラウザでは USB のプローブから取り込めません。ブラウザを更新するか、デスクトップアプリを使ってください",
    ),
    (
        "web.usb_insecure",
        "A USB probe can be used only on a page opened over HTTPS or from this computer (localhost)",
        "USB のプローブは、HTTPS で開いたページか、このパソコン自身（localhost）のページでだけ使えます",
    ),
    // the capture's settings, step by step
    ("plan.step_device", "1. Device", "1. デバイス"),
    ("plan.step_measure", "2. What to measure", "2. 測るもの"),
    ("plan.step_settings", "3. Capture settings", "3. 取り込みの設定"),
    (
        "plan.step_conditions",
        "4. Pass conditions (optional)",
        "4. 合否の条件（任意）",
    ),
    ("plan.add", "+ Add", "＋ 追加"),
    ("plan.auto", "Automatic (find them)", "おまかせ（自動で探す）"),
    (
        "plan.auto_hint",
        "Choose the channels only: the analysis finds the buses after the capture",
        "チャンネルを選ぶだけで、取り込んだ後に解析が自動で探します",
    ),
    ("plan.protocol", "Protocol", "プロトコル"),
    ("plan.speed", "Speed", "速さ"),
    (
        "plan.speed_clock",
        "clock, Hz (empty: not known)",
        "クロック Hz（空欄: 不明）",
    ),
    ("plan.speed_bit", "bit/s (empty: not known)", "bit/s（空欄: 不明）"),
    ("plan.remove", "Remove", "削除"),
    ("plan.role_none", "—", "—"),
    (
        "plan.name_choice",
        "The line's name, by which way it goes (a UART: TX, the target sending; RX, the target receiving)",
        "線の名前（向き）: UART ならターゲットが送る線は TX、受ける線は RX",
    ),
    ("plan.wants", "wants {want} (10 / T)", "目安 {want}（10 / T）"),
    ("plan.rate_auto", "Set from what to measure", "測るものから決める"),
    ("plan.rate_by_hand", "set by hand", "手で設定"),
    (
        "plan.conditions_hint",
        "With conditions, the summary says Passed or Failed and which condition failed",
        "条件を付けると、結果の要約に合格か不合格と、外れた条件が出ます",
    ),
    (
        "plan.cond_all_found",
        "Everything to measure is found",
        "測るものがすべて見つかる",
    ),
    ("plan.cond_no_errors", "No decoding errors", "デコードのエラーがない"),
    ("plan.cond_no_loss", "No data lost", "データ欠落がない"),
    // problems and warnings
    (
        "plan.no_protocol",
        "not a protocol this version knows",
        "このバージョンが知らないプロトコルです",
    ),
    (
        "plan.no_line",
        "{bus}: {role} has no channel",
        "{bus}: {role} のチャンネルがありません",
    ),
    (
        "plan.no_such_line",
        "{line}: the device has no such channel",
        "{line}: デバイスにそのチャンネルはありません",
    ),
    (
        "plan.line_off",
        "{line} ({role}) is not taken",
        "{line}（{role}）が取り込む対象になっていません",
    ),
    (
        "plan.two_buses",
        "{line} is in two buses ({a}, {b})",
        "{line} が 2 つのバス（{a}、{b}）にあります",
    ),
    (
        "plan.short",
        "{bus} needs at least {least} (5 / T); the rate is {rate}",
        "{bus} には少なくとも {least}（5 / T）が要ります（今のレートは {rate}）",
    ),
    (
        "plan.short_device",
        "; the device gives {max} at most",
        "。デバイスの最大は {max} です",
    ),
    // the verdict's reasons
    ("plan.none_found", "no bus found", "バスが見つかりません"),
    ("plan.not_found", "{bus} not found", "{bus} が見つかりません"),
    ("plan.errors", "decoding errors: {buses}", "デコードのエラー: {buses}"),
    ("plan.lost", "data lost", "データ欠落があります"),
    (
        "plan.nothing_to_use",
        "Nothing to use: no bus given (It is…) or found",
        "使えるものがありません（指定したバスも検出したバスもありません）",
    ),
];
