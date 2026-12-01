//! The UI's strings in English and Japanese. A frontend picks the language ([`Lang`], kept in the session and
//! changed by `Command::SetLang`) and asks for each string by its key ([`tr`]). The commands' own labels are in
//! [`crate::command`]; this is the rest (panel titles, column heads, statuses, messages).
//!
//! A key no table holds comes back as itself, so a missing string shows as its key rather than nothing.

use serde::{Deserialize, Serialize};

/// The language the UI is shown in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Lang {
    #[default]
    En,
    Ja,
}

impl Lang {
    /// Of a locale name ("ja", "ja_JP.UTF-8", "en-US"): Japanese for "ja...", else English.
    pub fn of_locale(s: &str) -> Lang {
        if s.to_ascii_lowercase().starts_with("ja") {
            Lang::Ja
        } else {
            Lang::En
        }
    }
}

/// (key, English, Japanese).
pub const TEXTS: &[(&str, &str, &str)] = &[
    // panels
    ("panel.wave", "Waveform", "波形"),
    ("panel.list", "Results", "結果の一覧"),
    ("panel.measure", "Measure", "測定"),
    ("panel.search", "Search", "検索"),
    ("panel.markers", "Markers", "マーカー"),
    ("panel.claims", "Buses found", "見つけたバス"),
    ("panel.info", "Recording", "記録"),
    ("panel.jobs", "Background work", "裏の仕事"),
    ("panel.palette", "Commands", "コマンド"),
    ("panel.keys", "Keys", "キーの一覧"),
    ("panel.channels", "Channels", "線"),
    ("panel.notes", "Notes", "メモ"),
    ("panel.capture", "Capture", "取り込み"),
    // list columns
    ("col.index", "#", "#"),
    ("col.time", "Time", "時刻"),
    ("col.duration", "Duration", "長さ"),
    ("col.status", "Status", "状態"),
    ("col.text", "Text", "内容"),
    // statuses of an item
    ("status.ok", "OK", "正常"),
    ("status.note", "Note", "注意"),
    ("status.warn", "Doubtful", "疑わしい"),
    ("status.error", "Error", "誤り"),
    ("status.unread", "Unread", "読めない"),
    // confidence of a claim
    ("verdict.confirmed", "confirmed", "確定"),
    ("verdict.likely", "likely", "おそらく"),
    ("verdict.ambiguous", "ambiguous", "あいまい"),
    ("verdict.declared", "as declared", "指定どおり"),
    ("flag.unread", "activity not read", "読めなかった活動"),
    ("flag.restored", "clock restored", "クロックを戻して読んだ"),
    ("flag.repaired", "glitches removed", "グリッチを除いた"),
    ("flag.incomplete", "cut short", "途中で切れた"),
    // the recording
    ("doc.none", "No recording open", "記録を開いていません"),
    (
        "doc.lost",
        "Data was lost while capturing: this recording is a failure",
        "取り込み中にデータが落ちました: この記録は失敗です",
    ),
    ("doc.part", "Part", "区画"),
    ("doc.gap", "Gap", "隙間"),
    ("doc.loss", "Loss", "データ落ち"),
    ("doc.segments", "Separate captures", "別々の取り込み"),
    ("doc.trigger", "Trigger", "トリガ"),
    // jobs
    ("job.summary", "Summaries", "要約"),
    ("job.analysis", "Analysis", "解析"),
    ("job.decode", "Decode", "デコード"),
    ("job.pending", "waiting", "待ち"),
    ("job.running", "running", "実行中"),
    ("job.done", "done", "完了"),
    ("job.cancelled", "cancelled", "取り消し"),
    ("job.failed", "failed", "失敗"),
    // messages
    (
        "msg.analysing",
        "Analysing… the list appears when it ends",
        "解析中…（終わると一覧が出ます）",
    ),
    ("msg.no_analysis", "No analysis yet", "解析の結果はまだありません"),
    ("msg.no_claims", "No bus read", "読めたバスがありません"),
    (
        "msg.hover_measure",
        "Hover a digital line to measure its pulse",
        "デジタルの線にマウスを載せると、幅・周期・周波数・デューティを測る",
    ),
    (
        "msg.search_hint",
        "e.g. 0x48 write / addr=0x50 nack / error",
        "例: 0x48 書き込み / addr=0x50 nack / エラー",
    ),
    (
        "msg.native_only",
        "Not available here (needs a file on a disk)",
        "ここではできません（ディスクの上のファイルが要る）",
    ),
    ("msg.follow", "Follow the waveform", "波形と連動"),
    // measure
    ("m.width", "width", "幅"),
    ("m.period", "period", "周期"),
    ("m.freq", "frequency", "周波数"),
    ("m.duty", "duty", "デューティ"),
    ("m.edges", "edges", "エッジ"),
    ("m.rising", "rising", "立ち上がり"),
    ("m.falling", "falling", "立ち下がり"),
    ("m.high", "high", "H の時間"),
    ("m.delta", "Δt", "Δt"),
    // time bases
    ("tb.start", "From the start", "先頭から"),
    ("tb.trigger", "From the trigger", "トリガから"),
    ("tb.marker", "From a marker", "マーカーから"),
    ("tb.clock", "Probe clock", "プローブの時計"),
    ("tb.wall", "Wall clock (UTC)", "壁時計（UTC）"),
    (
        "msg.no_wall",
        "This recording has no wall-clock reading (meta.probe.clock's unix_ns)",
        "この記録には壁時計の読み（meta.probe.clock の unix_ns）がありません",
    ),
    // a test run
    ("run.none", "no check", "確かめなし"),
    ("run.measured", "measured", "測っただけ"),
    ("run.ok", "OK", "OK"),
    ("run.unchecked", "unchecked", "確かめられず"),
    ("run.ng", "NG", "NG"),
    ("panel.run", "Test run", "試験の run"),
    // radix
    ("radix.hex", "Hex", "16 進"),
    ("radix.dec", "Decimal", "10 進"),
    ("radix.bin", "Binary", "2 進"),
    ("radix.ascii", "ASCII", "ASCII"),
];

/// The string of `key` in `lang` (the key itself when no table holds it).
pub fn tr(key: &str, lang: Lang) -> &str {
    match TEXTS.iter().find(|(k, _, _)| *k == key) {
        Some((_, en, ja)) => match lang {
            Lang::En => en,
            Lang::Ja => ja,
        },
        None => key,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_unique_and_both_languages_given() {
        let mut seen = std::collections::BTreeSet::new();
        for (k, en, ja) in TEXTS {
            assert!(seen.insert(*k), "{k} twice");
            assert!(!en.is_empty() && !ja.is_empty(), "{k}");
        }
        assert_eq!(tr("panel.wave", Lang::Ja), "波形");
        assert_eq!(tr("panel.wave", Lang::En), "Waveform");
        assert_eq!(tr("no.such", Lang::Ja), "no.such");
        assert_eq!(Lang::of_locale("ja_JP.UTF-8"), Lang::Ja);
    }
}
