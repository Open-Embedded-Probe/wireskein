//! The strings of a tab in a window of its own and the view's image through the automation API, in English and
//! Japanese (`text::tr` looks in every table).

/// (key, English, Japanese).
pub const TEXTS: &[(&str, &str, &str)] = &[
    ("tab.detach", "Open in a new window", "新しいウィンドウで開く"),
    ("tab.attach", "Back into the main window", "メインのウィンドウに戻す"),
    (
        "tab.waits_behind",
        "a file to save waits in this tab (asked when it is in front)",
        "このタブで保存を待つものがあります（前に出すと問います）",
    ),
    (
        "tab.in_window",
        "In a window of its own (click to bring it forward)",
        "別のウィンドウで開いている（クリックで前に）",
    ),
    (
        "tab.window_hint",
        "Closing this window puts its tabs back into the main one",
        "このウィンドウを閉じるとタブはメインのウィンドウに戻る",
    ),
    (
        "tab.window_drag_hint",
        "Drag onto another window to move it there, outside every window for a window of its own",
        "別のウィンドウへドラッグでそこへ移す・どのウィンドウの外でも新しいウィンドウに",
    ),
    (
        "tab.detach_no_url",
        "Only a recording opened from a URL opens in a new window",
        "新しいウィンドウで開けるのは URL から開いた記録だけ",
    ),
    (
        "tab.detach_unsaved",
        "Opened in a new window; this tab stays (something in it is not saved)",
        "新しいウィンドウで開いた。保存していないものがあるのでこのタブは残す",
    ),
];
