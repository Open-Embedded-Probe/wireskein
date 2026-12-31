//! The strings of a tab in a window of its own and the view's image through the automation API, in English and
//! Japanese (`text::tr` looks in every table).

/// (key, English, Japanese).
pub const TEXTS: &[(&str, &str, &str)] = &[
    ("tab.detach", "Open in a new window", "新しいウィンドウで開く"),
    ("tab.attach", "Back into the main window", "メインウィンドウに戻す"),
    (
        "tab.waits_behind",
        "a file to save waits in this tab (asked when it is in front)",
        "このタブに保存の確認待ちがあります（前面に出すと確認します）",
    ),
    (
        "tab.in_window",
        "In a window of its own (click to bring it forward)",
        "別ウィンドウで開いています（クリックで前面へ）",
    ),
    (
        "tab.window_hint",
        "Closing this window puts its tabs back into the main one",
        "このウィンドウを閉じると、タブはメインウィンドウに戻ります",
    ),
    (
        "tab.window_drag_hint",
        "Drag onto another window to move it there, outside every window for a window of its own",
        "別のウィンドウへドラッグでそこへ移動、どのウィンドウの外へドラッグしても新しいウィンドウになります",
    ),
    (
        "tab.detach_no_url",
        "Only a recording opened from a URL opens in a new window",
        "新しいウィンドウで開けるのは、URL から開いた記録だけです",
    ),
    (
        "tab.detach_blocked",
        "The browser did not open a new window: allow pop-ups for this page",
        "ブラウザが新しいウィンドウを止めました。このページのポップアップを許可してください",
    ),
    (
        "tab.detach_unsaved",
        "Opened in a new window; this tab stays (something in it is not saved)",
        "新しいウィンドウで開きました。未保存の内容があるため、このタブは残しています",
    ),
];
