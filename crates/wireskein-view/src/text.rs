//! The UI's strings. A frontend picks the language ([`Lang`], kept in the session and changed by
//! `Command::SetLang`) and asks for each string by its key ([`tr`]). The commands' own labels are in
//! [`crate::command`]; this is the rest (panel titles, column heads, statuses, messages).
//!
//! The languages are listed once, in [`LANGS`]: the settings' choices, the palette and the language taken from the
//! environment all read that list. English and Japanese are written side by side in the tables here; any other
//! language is a catalogue of its own (`lang/<code>.json`: `{"key": "text"}`, the commands under their ids, a
//! bus's settings under `setting.<key>`), added with one line in `LANGS`. A string a language does not hold is shown
//! in English, and a key no table holds comes back as itself, so a missing string shows as its key rather than
//! nothing.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A language the UI can be shown in.
pub struct LangInfo {
    /// its code as a locale names it, in lower case ("en", "ja", "pt-br")
    pub code: &'static str,
    /// its name in itself, as the settings list it
    pub name: &'static str,
    /// its catalogue (`lang/<code>.json`); None for the two written in the tables
    pub catalogue: Option<&'static str>,
}

/// Every language, English first (what is shown where another has no string). One more: its catalogue in `lang/`
/// and a line here (`catalogue: Some(include_str!("../lang/de.json"))`).
pub const LANGS: &[LangInfo] = &[
    LangInfo {
        code: "en",
        name: "English",
        catalogue: None,
    },
    LangInfo {
        code: "ja",
        name: "日本語",
        catalogue: None,
    },
];

/// The language the UI is shown in: one of [`LANGS`]. Written as its code ("ja"); "En" and "Ja", as it was written
/// before, are read too, and a code no longer listed is read as English.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Lang(u8);

#[allow(non_upper_case_globals)]
impl Lang {
    pub const En: Lang = Lang(0);
    pub const Ja: Lang = Lang(1);

    /// Every language, in the order the settings list them.
    pub fn all() -> impl Iterator<Item = Lang> {
        (0..LANGS.len()).map(|i| Lang(i as u8))
    }

    fn info(self) -> &'static LangInfo {
        &LANGS[self.0 as usize]
    }

    /// Its code ("ja").
    pub fn code(self) -> &'static str {
        self.info().code
    }

    /// Its name in itself ("日本語").
    pub fn name(self) -> &'static str {
        self.info().name
    }

    /// The language of a code or a locale name ("ja", "ja_JP.UTF-8", "pt-BR", "en-US"): the one listed under the
    /// whole name ("pt-br"), else under its first part ("pt"); None when neither is.
    pub fn find(s: &str) -> Option<Lang> {
        let s = s
            .split(['.', '@'])
            .next()
            .unwrap_or("")
            .replace('_', "-")
            .to_ascii_lowercase();
        let first = s.split('-').next().unwrap_or("");
        let by = |c: &str| Lang::all().find(|l| l.code() == c);
        by(&s).or_else(|| by(first))
    }

    /// Of a locale name: [`Lang::find`], English when it is not listed.
    pub fn of_locale(s: &str) -> Lang {
        Lang::find(s).unwrap_or_default()
    }

    /// Of the languages an environment asks for, most wanted first (a browser's `navigator.languages`, the
    /// first set of LC_ALL, LC_MESSAGES and LANG): the first one listed, else English.
    pub fn of_locales<S: AsRef<str>>(wanted: &[S]) -> Lang {
        wanted.iter().find_map(|s| Lang::find(s.as_ref())).unwrap_or_default()
    }

    /// The one of two strings written side by side, or this language's own under `key`; English when it has none.
    pub fn pick(self, key: &str, en: &'static str, ja: &'static str) -> &'static str {
        let s = match self {
            Lang::En => en,
            Lang::Ja => ja,
            _ => catalogue(self).get(key).copied().unwrap_or(en),
        };
        match STRETCH.load(std::sync::atomic::Ordering::Relaxed) {
            0 => s,
            by => stretched(s, by),
        }
    }
}

static STRETCH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Every string made longer by `percent` of its length from here on, in the whole process (0: as written): what a
/// screen is tried with for a language whose texts are longer than the two written here (a test of its own
/// process; what is in braces stays as it is).
pub fn stretch(percent: u32) {
    STRETCH.store(percent, std::sync::atomic::Ordering::Relaxed);
}

/// `s` with `percent` of its letters said once more after it, kept for the process.
fn stretched(s: &'static str, percent: u32) -> &'static str {
    // by the string's place, its length and the percent
    type Made = HashMap<(usize, usize, u32), &'static str>;
    static MADE: OnceLock<std::sync::Mutex<Made>> = OnceLock::new();
    let mut made = MADE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    made.entry((s.as_ptr() as usize, s.len(), percent)).or_insert_with(|| {
        let letters: Vec<char> = s.chars().filter(|c| c.is_alphanumeric()).collect();
        let more = (s.chars().count() * percent as usize).div_ceil(100);
        if letters.is_empty() || more == 0 {
            return s;
        }
        let mut out = String::from(s);
        out.extend(letters.iter().cycle().take(more));
        Box::leak(out.into_boxed_str())
    })
}

impl Serialize for Lang {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.code())
    }
}

impl<'de> Deserialize<'de> for Lang {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Lang, D::Error> {
        Ok(Lang::of_locale(&String::deserialize(d)?))
    }
}

/// A catalogue's text read: {key: text}; None when it is not one (not JSON, a value not a string).
pub fn read_catalogue(text: &str) -> Option<HashMap<String, String>> {
    serde_json::from_str(text).ok()
}

/// A language's own catalogue, read once (empty for the two in the tables, and for one that does not read).
fn catalogue(lang: Lang) -> &'static HashMap<&'static str, &'static str> {
    static ALL: OnceLock<Vec<HashMap<&'static str, &'static str>>> = OnceLock::new();
    &ALL.get_or_init(|| {
        LANGS
            .iter()
            .map(|l| {
                let m = l.catalogue.and_then(read_catalogue).unwrap_or_default();
                m.into_iter()
                    .map(|(k, v)| (&*Box::leak(k.into_boxed_str()), &*Box::leak(v.into_boxed_str())))
                    .collect()
            })
            .collect()
    })[lang.0 as usize]
}

/// The tables' rows by their keys.
fn rows() -> &'static HashMap<&'static str, (&'static str, &'static str)> {
    static ROWS: OnceLock<HashMap<&'static str, (&'static str, &'static str)>> = OnceLock::new();
    ROWS.get_or_init(|| all().map(|&(k, en, ja)| (k, (en, ja))).collect())
}

/// The string of `key` in `lang` where a table holds it.
pub fn find(key: &str, lang: Lang) -> Option<&'static str> {
    rows().get(key).map(|&(en, ja)| lang.pick(key, en, ja))
}

/// (key, English, Japanese).
pub const TEXTS: &[(&str, &str, &str)] = &[
    // between the items of a list in a sentence
    ("list.sep", ", ", "、"),
    // panels
    ("panel.wave", "Waveform", "波形"),
    ("panel.list", "Results", "結果一覧"),
    ("panel.measure", "Measure", "測定"),
    ("panel.search", "Search", "検索"),
    ("panel.markers", "Markers", "マーカー"),
    ("panel.claims", "Buses found", "検出したバス"),
    ("panel.info", "Recording", "記録の情報"),
    ("panel.jobs", "Background work", "バックグラウンド処理"),
    ("panel.palette", "Commands", "コマンド"),
    ("panel.keys", "Keys", "キー割り当て"),
    ("panel.channels", "Channels", "チャンネル"),
    ("panel.notes", "Notes", "メモ"),
    (
        "notes.withdrawn",
        "Withdrawn (an undone note: notes are never removed)",
        "取り消したメモ（メモは削除されません）",
    ),
    ("panel.capture", "Capture", "取り込み"),
    // list columns
    ("col.index", "#", "#"),
    ("field.a", "Register (A[3:2])", "レジスター（A[3:2]）"),
    ("field.rnw", "R/W", "R/W"),
    ("field.apndp", "AP/DP", "AP/DP"),
    ("field.ack", "ACK", "ACK"),
    ("col.time", "Time", "時刻"),
    ("col.duration", "Duration", "長さ"),
    ("col.status", "Status", "状態"),
    ("col.text", "Text", "内容"),
    // statuses of an item
    ("status.ok", "OK", "正常"),
    ("status.note", "Note", "注意"),
    ("status.warn", "Doubtful", "要確認"),
    ("status.error", "Error", "エラー"),
    ("status.unread", "Unread", "未解読"),
    // confidence of a claim
    ("verdict.confirmed", "confirmed", "確定"),
    ("verdict.likely", "likely", "有力"),
    ("verdict.ambiguous", "ambiguous", "あいまい"),
    ("verdict.declared", "as declared", "指定どおり"),
    ("verdict.named", "as named", "指定・名前から"),
    ("flag.unread", "activity not read", "未解読の信号あり"),
    ("flag.restored", "clock restored", "クロックを補って解読"),
    ("flag.repaired", "glitches removed", "グリッチを除去"),
    ("flag.incomplete", "cut short", "途中で終了"),
    // the recording
    ("doc.none", "No recording open", "記録が開かれていません"),
    (
        "doc.lost",
        "Data was lost while capturing: this recording is a failure",
        "取り込み中にデータが欠落しました。この記録は失敗です",
    ),
    ("doc.part", "Part", "区画"),
    ("doc.gap", "Gap", "ギャップ"),
    ("doc.loss", "Loss", "データ欠落"),
    ("doc.segments", "Separate captures", "別々の取り込み"),
    ("doc.trigger", "Trigger", "トリガー"),
    // jobs
    ("job.summary", "Summaries", "要約"),
    ("job.analysis", "Analysis", "解析"),
    ("job.decode", "Decode", "デコード"),
    ("job.verify", "Verify the run", "テスト実行の検証"),
    ("job.compare", "Compare the recordings", "記録の比較"),
    // the recording compared (a reference beside the main one)
    (
        "beside.none",
        "No such recording captured with this one",
        "同時に取り込んだ記録が見つかりません",
    ),
    (
        "beside.not_with",
        "{name} holds no alignment to the recording open: compare it with that one instead",
        "{name} には、開いている記録との位置合わせがありません。「別の記録と比べる」で開いてください",
    ),
    (
        "beside.changed",
        "{name} was changed by another tool since it was opened: the file with its new place was downloaded instead",
        "{name} は、開いたあとに別のツールで変更されています。直した位置を入れたファイルは、代わりにダウンロードしました",
    ),
    (
        "beside.close",
        "Stop showing it (its file stays)",
        "表示をやめる（ファイルは残ります）",
    ),
    ("panel.compare", "Compare", "比較"),
    ("ref.title", "Compared:", "比較対象:"),
    (
        "ref.none",
        "No recording to compare is open",
        "比較対象の記録が開かれていません",
    ),
    (
        "ref.hint",
        "Open a second recording to see its lines under these, on the same time: aligned by the files' alignment, the probe's clock or the wall clock when both have it, else by a marker in each or by hand",
        "2 つ目の記録を開くと、そのチャンネルがこの下に同じ時間軸で表示されます。位置合わせには、両方にあればファイルの位置合わせ情報・プローブ時刻・実時刻を使い、なければそれぞれのマーカーか手動で合わせます",
    ),
    ("ref.by_none", "not aligned", "位置合わせなし"),
    ("ref.by_file", "by the files' alignment", "ファイルの位置合わせ情報"),
    ("ref.by_clock", "by the probe's clock", "プローブ時刻"),
    ("ref.by_wall", "by the wall clock", "実時刻"),
    ("ref.by_markers", "by a marker in each", "両方のマーカー"),
    ("ref.by_offset", "by hand", "手動"),
    ("ref.align", "Align", "位置合わせ"),
    ("ref.auto", "As both allow", "自動（両方にある情報）"),
    ("ref.offset", "Its start on this time (s)", "比較対象の開始位置（秒）"),
    ("ref.main_marker", "Marker here", "この記録のマーカー"),
    ("ref.ref_marker", "Its marker", "比較対象のマーカー"),
    ("ref.nudge", "Move by", "ずらす量"),
    (
        "ref.drag",
        "Drag left or right to line it up in time",
        "左右にドラッグして時刻を合わせる",
    ),
    ("ref.save", "Keep in its file", "ファイルに保存"),
    (
        "ref.save_hint",
        "Its place on this time kept in the compared recording's file: opened together again, they are aligned so. \
         No sample is changed.",
        "この位置合わせを比較対象のファイルに保存します。次に一緒に開いたときも同じ位置になります。サンプルは変わりません。",
    ),
    (
        "ref.save_no_id",
        "The main recording has no id to be named by (save it as a WireSkein file first)",
        "メインの記録に ID がないので保存できません（先に WireSkein ファイルとして保存してください）",
    ),
    (
        "ref.between",
        "Its lines between the cursors",
        "カーソル間の比較対象のチャンネル",
    ),
    ("ref.open", "Open…", "開く…"),
    ("ref.close", "Close", "閉じる"),
    // the differences of the two
    // the file open changed on its disk
    (
        "disk.changed",
        "The file changed on disk since it was read",
        "読み込んだ後にファイルがディスク上で変更されました",
    ),
    ("disk.reload", "Reload", "再読み込み"),
    ("disk.keep", "Keep this one", "このまま"),
    (
        "disk.auto",
        "Read again when it changes",
        "変更されたら自動で再読み込み",
    ),
    (
        "disk.not_a_file",
        "The recording open is not a file on a disk",
        "開いている記録はディスク上のファイルではありません",
    ),
    ("ref.diffs", "Differences", "差分"),
    (
        "ref.diff_hint",
        "Where a line here and the compared recording's line paired with it (by default the one of the same name) are at other levels for longer than the tolerance, after alignment",
        "位置合わせ後、この記録のチャンネルと対応する比較対象のチャンネル（既定は同名のチャンネル）のレベルが、許容幅より長く食い違っている箇所",
    ),
    ("ref.diff_tol", "Tolerance (s)", "許容幅（秒）"),
    ("ref.diff_default", "Default", "既定"),
    (
        "ref.math_own",
        "Its own math lines (else the main recording's)",
        "比較対象独自の演算チャンネル（なければこの記録の式を使用）",
    ),
    ("ref.math_own_short", "Own math", "独自の演算"),
    ("ref.derived_own_short", "Own thresholds", "独自のしきい値"),
    (
        "ref.derived_own",
        "Its own threshold lines (else the main recording's)",
        "比較対象独自のしきい値チャンネル（なければこの記録のしきい値を使用）",
    ),
    ("ref.diff_finding", "Looking for the differences", "差分を検索中"),
    ("ref.no_diffs", "No differences", "差分はありません"),
    (
        "ref.no_common",
        "No line paired: none of the same name in both, none paired by hand",
        "対応するチャンネルがありません（同名のチャンネルがなく、手動の対応付けもありません）",
    ),
    (
        "ref.no_overlap",
        "The two do not overlap in time",
        "2 つの記録の時間が重なっていません",
    ),
    ("ref.diffs_more", "more not looked for", "以降は未検索"),
    ("ref.no_more_diffs", "No more differences", "これ以上の差分はありません"),
    ("ref.prev_diff", "◀ Previous", "◀ 前へ"),
    ("ref.pairs", "Lines compared", "比較するチャンネル"),
    (
        "ref.pairs_hint",
        "Each line here and the compared recording's line its differences are found against: by default the one of the same name",
        "この記録の各チャンネルと、差分を調べる相手の比較対象のチャンネル。既定は同名のチャンネルです",
    ),
    ("ref.pair_none", "(not compared)", "（比較しない）"),
    ("ref.pair_by_name", "by name", "同名"),
    ("ref.pairs_reset", "All by name", "すべて同名で対応"),
    ("ref.claims", "The compared recording's analysis", "比較対象の解析"),
    ("ref.analysing", "Analysing the compared recording", "比較対象を解析中"),
    ("ref.next_diff", "Next ▶", "次へ ▶"),
    ("web.ref_open", "Open a recording to compare", "比較対象の記録を開く"),
    ("job.pending", "waiting", "待機中"),
    ("job.running", "running", "実行中"),
    ("job.done", "done", "完了"),
    ("job.cancelled", "cancelled", "キャンセル済み"),
    ("job.failed", "failed", "失敗"),
    // messages
    (
        "msg.analysing",
        "Analysing… the list appears when it ends",
        "解析中…（完了すると一覧が表示されます）",
    ),
    ("msg.no_analysis", "No analysis yet", "解析結果はまだありません"),
    ("msg.no_claims", "No bus read", "解読できたバスはありません"),
    (
        "msg.hover_measure",
        "Hover a digital line to measure its pulse",
        "デジタルチャンネルにマウスを重ねると、パルスの幅・周期・周波数・デューティ比を測定します",
    ),
    (
        "msg.search_hint",
        "e.g. 0x48 write / addr=0x50 nack / error",
        "例: 0x48 書き込み / addr=0x50 nack / エラー",
    ),
    (
        "msg.native_only",
        "Not available here (needs a file on a disk)",
        "ここでは使えません（ディスク上のファイルが必要です）",
    ),
    ("msg.follow", "Follow the waveform", "波形に連動"),
    ("range.cut", "cut", "切り出し"),
    (
        "msg.glitch_width",
        "Not a width for the glitch filter",
        "グリッチフィルターの幅として正しくありません",
    ),
    (
        "msg.analog_range",
        "Not a vertical scale (low..high, or the top)",
        "縦軸の範囲として正しくありません（下限..上限、または上限のみ）",
    ),
    ("ui.analog_range", "Vertical scale", "縦軸の範囲"),
    ("ui.analog_range_short", "auto", "自動"),
    (
        "ui.analog_range_hint",
        "The values at the lane's foot and top, in the line's unit (0..3.3; one value: from 0); empty: the data's least and most. On the lane: Alt and a drag moves it, Alt and the wheel scales it",
        "レーンの下端と上端の値をチャンネルの単位で指定します（例: 0..3.3。1 つだけなら 0 から）。空欄ならデータの最小値〜最大値。レーン上では Alt+ドラッグで移動、Alt+ホイールで拡大・縮小します",
    ),
    ("ui.analog_fit", "Fit", "フィット"),
    (
        "ui.analog_fit_hint",
        "The vertical scale fitted to the data in view",
        "縦軸の範囲を表示中のデータに合わせます",
    ),
    ("ui.glitch", "Hide pulses under", "非表示にするパルス幅"),
    ("ui.glitch_short", "glitch <", "グリッチ <"),
    (
        "ui.glitch_hint",
        "Display only: pulses shorter than this are not drawn (the data, measurements and decoding are unchanged); empty: off",
        "表示のみ: これより短いパルスを描画しません（データ・測定・デコードには影響しません）。空欄でオフ",
    ),
    (
        "msg.no_cut",
        "Nothing to delete there: select a range or put a cursor inside the recording",
        "削除する範囲がありません。記録内で範囲を選択するか、カーソルを置いてください",
    ),
    // measure
    ("m.width", "width", "幅"),
    ("m.period", "period", "周期"),
    ("m.freq", "frequency", "周波数"),
    ("m.duty", "duty", "デューティ比"),
    ("m.edges", "edges", "エッジ"),
    ("m.rising", "rising", "立ち上がり"),
    ("m.falling", "falling", "立ち下がり"),
    ("m.high", "high", "High 時間"),
    ("m.delta", "Δt", "Δt"),
    // time bases
    ("tb.start", "From the start", "先頭から"),
    ("a11y.time_base", "Times from", "時刻の基準"),
    (
        "a11y.compare_path",
        "The path of the recording to compare",
        "比較対象の記録のパス",
    ),
    ("tb.trigger", "From the trigger", "トリガーから"),
    ("tb.marker", "From a marker", "マーカーから"),
    ("tb.clock", "Probe clock", "プローブ時刻"),
    ("tb.wall", "Wall clock (UTC)", "実時刻（UTC）"),
    (
        "msg.no_wall",
        "This recording has no wall-clock reading (meta.probe.clock's unix_ns)",
        "この記録には実時刻の情報（meta.probe.clock の unix_ns）がありません",
    ),
    // a test run
    ("run.none", "no check", "チェックなし"),
    ("run.measured", "measured", "測定のみ"),
    ("run.ok", "OK", "OK"),
    ("run.unchecked", "unchecked", "未チェック"),
    ("run.ng", "NG", "NG"),
    ("panel.run", "Test run", "テスト実行"),
    ("panel.verdicts", "Verdicts", "記録の合否"),
    // menus and layouts of panels
    ("menu.file", "File", "ファイル"),
    ("menu.view", "View", "表示"),
    ("menu.analysis", "Analysis", "解析"),
    ("menu.panels", "Panels", "パネル"),
    ("menu.help", "Help", "ヘルプ"),
    ("panel.decode", "Add a bus", "バスを足す"),
    ("panel.perf", "Frame times", "描画時間"),
    ("layout.standard", "Standard", "標準"),
    ("layout.list", "Results below", "結果一覧を下に"),
    ("layout.two", "Two waveforms", "波形 2 段"),
    ("ui.layouts", "Layouts", "レイアウト"),
    ("ui.layout", "Layout", "レイアウト"),
    ("ui.keep_layout", "Keep this layout", "現在のレイアウトを保存"),
    // opening and saving
    ("ui.open", "Open", "開く"),
    ("ui.save", "Save", "保存"),
    ("ui.browse", "Browse…", "参照…"),
    ("ui.browse_folder", "Folder…", "フォルダ…"),
    ("ui.cancel", "Cancel", "キャンセル"),
    ("ui.recent", "Recent", "最近使ったファイル"),
    ("ui.synth", "Made-up recording", "合成データ"),
    (
        "ui.open_hint",
        "A recording (.wireskein, .sr, .vcd, .csv, .isf, .trc, .bin), a test run (its folder or run.json) or a folder of recordings; they can be dropped on the window too",
        "記録（.wireskein・.sr・.vcd・.csv・.isf・.trc・.bin）、テスト実行（フォルダか run.json）、記録の入ったフォルダ。ウィンドウにドロップしても開けます",
    ),
    ("ui.open_run", "Open a test run…", "テスト実行を開く…"),
    ("ui.export", "Export", "エクスポート"),
    ("ui.detach", "In a window of its own", "別ウィンドウで開く"),
    ("msg.saved", "Saved", "保存しました"),
    (
        "msg.no_range",
        "Select a range first (Shift+drag)",
        "先に範囲を選択してください（Shift+ドラッグ）",
    ),
    ("ui.commands", "Commands", "コマンド"),
    (
        "ui.palette_hint",
        "A command, in English or Japanese",
        "コマンド名（英語でも日本語でも可）",
    ),
    // the waveform
    ("ui.linked", "Linked", "連動"),
    (
        "ui.linked_tip",
        "Follow the other linked views' time",
        "連動している他のビューと同じ時間範囲を表示します",
    ),
    (
        "ui.focus_tip",
        "The view that the keys and the ribbon act on",
        "キーとリボンが効くビュー",
    ),
    ("ui.close_view", "Close this view", "このビューを閉じる"),
    (
        "ui.span_marker",
        "A marker over the selection",
        "選択範囲にマーカーを置く",
    ),
    // measure
    ("ui.pointer", "Under the pointer", "ポインター位置"),
    ("ui.line", "Line", "チャンネル"),
    ("ui.level", "Level", "レベル"),
    ("ui.cursors", "Cursors", "カーソル"),
    (
        "ui.cursor_hint",
        "Keys 1 and 2 put cursor A and B at the pointer; drag them on the ruler",
        "1・2 キーでポインター位置にカーソル A・B を置きます。目盛り上でドラッグして移動できます",
    ),
    ("ui.clear", "Clear", "クリア"),
    ("ui.selection", "Selected range", "選択範囲"),
    // markers
    ("ui.add_marker", "Add a marker", "マーカーを追加"),
    ("ui.snap", "Snap to edges", "エッジにスナップ"),
    ("ui.snap_now", "Snap to the nearest edge", "最寄りのエッジにスナップ"),
    ("ui.keep_markers", "Keep in the file", "ファイルに保存"),
    (
        "ui.keep_markers_tip",
        "Write the markers into the recording's file (Ctrl+S; a .sr, a VCD or a CSV is saved as a WireSkein file)",
        "マーカーを記録のファイルに書き込みます（Ctrl+S。.sr・VCD・CSV は WireSkein のファイルとして保存します）",
    ),
    (
        "ui.marker_hint",
        "M puts a marker at the pointer; drag one on the ruler; t=0 measures time from it",
        "M キーでポインター位置に置きます。目盛り上でドラッグして移動。t=0 でそこを時刻の基準にします",
    ),
    ("ui.jump", "Go to it", "移動"),
    ("ui.remove", "Remove", "削除"),
    ("ui.note", "Note", "メモ"),
    // channels
    ("ui.radix", "Values in", "表示形式"),
    ("ui.ann_layers", "Layers shown of each bus", "バスごとの表示レイヤー"),
    (
        "ui.channels_hint",
        "Drag a line's name on the waveform to move it; tick lines to group them or read them as a bus",
        "波形のチャンネル名をドラッグして並べ替えます。チャンネルにチェックを付けると、グループにしたりバス（値の列）として読んだりできます",
    ),
    ("ui.height", "Height", "高さ"),
    ("ui.shown", "Shown", "表示"),
    ("ui.picked", "Ticked", "選択"),
    ("ui.make_group", "Group them", "グループ化"),
    ("ui.make_bus", "Read as a bus", "バスとして読む"),
    (
        "ui.make_bus_tip",
        "The ticked lines read together as a value (the first the most significant bit)",
        "チェックしたチャンネルをまとめて 1 つの値として読みます（先頭のチャンネルが最上位ビット）",
    ),
    ("ui.group", "Group", "グループ"),
    ("ui.bus", "Bus", "バス"),
    ("ui.folded", "Folded", "折りたたむ"),
    // buses found
    ("ui.as_group", "Lines as a group", "チャンネルをグループ化"),
    ("ui.on_wave", "On the waveform", "波形に表示"),
    ("ui.in_list", "In the list", "一覧に表示"),
    ("ui.analyze_again", "Analyze again", "再解析"),
    (
        "ui.manual_note",
        "With buses added by hand; Analyze again lets them go and analyzes every line",
        "手で足したバスがあります。「再解析」を押すと外し、全部の線を自動で解析します",
    ),
    // search
    ("ui.hits", "hits", "件"),
    ("ui.next", "Next", "次へ"),
    ("ui.prev", "Previous", "前へ"),
    (
        "ui.search_help",
        "Words all to match: addr=0x50, addr>0x40, nack, error / エラー, 疑わしい, write / 書き込み, read / 読み出し, or text in an item. Enter searches",
        "すべての語に一致する項目を探します: addr=0x50、addr>0x40、nack、error / エラー、要確認、write / 書き込み、read / 読み出し、または項目内の文字列。Enter で検索",
    ),
    ("ui.filter", "Filter", "フィルター"),
    ("ui.columns", "Columns shown", "表示する列"),
    ("list.radix", "Values in", "値の表し方"),
    (
        "list.radix_tip",
        "How this table writes its values and bytes: 0x19, 25, 0b00011001 or as characters",
        "この表の値とバイトの書き方です（16 進・10 進・2 進・文字）",
    ),
    (
        "list.radix_none",
        "No column of this table holds a value or bytes to write otherwise",
        "この表には、書き方を変えられる値やバイトの列がありません",
    ),
    ("list.copy_short", "Copy", "コピー"),
    (
        "list.copy_tip",
        "Copy the rows as shown (filtered, sorted, these columns) as text; pasted into a spreadsheet each cell has its own",
        "いま出ている行（絞り込み・並び・列のまま）をテキストでコピーします。表計算に貼るとセルに分かれます",
    ),
    ("list.copied", "{n} rows copied", "{n} 行をコピーしました"),
    ("ui.rows", "rows", "行"),
    // jobs
    ("ui.no_jobs", "Nothing running", "実行中の処理はありません"),
    // the recording
    ("ui.file", "File", "ファイル"),
    ("ui.rate", "Sample rate", "サンプリングレート"),
    (
        "ui.lines",
        "Lines (digital + analog)",
        "チャンネル（デジタル + アナログ）",
    ),
    ("ui.changes", "Changes", "変化点の数"),
    ("ui.length", "Length", "長さ"),
    (
        "ui.note_hint",
        "A note kept in the recording (notes/ are added, never rewritten)",
        "記録に残すメモ（notes/ には追記のみで、書き換えません）",
    ),
    ("ui.add_note", "Add the note", "メモを追加"),
    // a test run
    (
        "ui.no_run",
        "No test run open. A run's results show here and its sections along the time axis",
        "テスト実行が開かれていません。開くと結果がここに、区間が時間軸に表示されます",
    ),
    ("ui.close_run", "Close the run", "テスト実行を閉じる"),
    (
        "ui.run_verifying",
        "Verifying the run: its results and sections come when it is done",
        "テスト実行を検証中です。完了すると結果と区間が表示されます",
    ),
    ("ui.run_judged", "sections judged", "判定済みの区間"),
    (
        "ui.run_failed",
        "The run could not be verified",
        "テスト実行を検証できませんでした",
    ),
    ("ui.section", "Section", "区間"),
    ("ui.check", "Check", "チェック"),
    ("ui.reason", "Why", "理由"),
    ("ui.ng_only", "NG only", "NG のみ"),
    (
        "ui.sort_hint",
        "Click: sort by this column; again: descending; again: in their order",
        "クリック: この列で並べ替え。もう一度: 降順。さらにもう一度: 元の順序",
    ),
    ("ui.analog_probe", "Probe", "プローブ"),
    (
        "ui.analog_probe_hint",
        "The probe's attenuation: the samples times this (10 for a ×10 probe; empty: 1), in the waveform, the measurements and CSV",
        "プローブの減衰比: サンプル値にこの値を掛けます（×10 プローブなら 10、空欄なら 1）。波形・測定・CSV に反映されます",
    ),
    ("ui.analog_offset", "Offset", "オフセット"),
    (
        "ui.analog_offset_hint",
        "Added after the probe's factor, in the line's unit (empty: 0)",
        "プローブの倍率を掛けた後に加える値（チャンネルの単位、空欄なら 0）",
    ),
    (
        "msg.analog_probe",
        "A probe's attenuation is a number above 0",
        "プローブの減衰比には 0 より大きい数値を指定してください",
    ),
    (
        "msg.analog_offset",
        "An offset is a number",
        "オフセットには数値を指定してください",
    ),
    ("ui.analog_unit", "Unit", "単位"),
    (
        "ui.analog_unit_hint",
        "The unit shown instead of the line's own (A for a current probe, with its factor; empty: its own), in the waveform, the measurements and CSV",
        "チャンネル本来の単位の代わりに表示する単位（電流プローブなら A。倍率と合わせて指定。空欄なら本来の単位）。波形・測定・CSV に反映されます",
    ),
    (
        "msg.analog_unit",
        "A unit is up to 16 characters, without spaces or brackets",
        "単位は空白と括弧を含まない 16 文字以内で指定してください",
    ),
    (
        "msg.levels",
        "Levels are LO..HI% (of the amplitude), LO..HI% view (of the scale shown) or LO..HI (values)",
        "レベルは LO..HI%（振幅に対する割合）、LO..HI% view（表示中の縦軸に対する割合）、LO..HI（値）のいずれかで指定してください",
    ),
    (
        "stats.levels_edit_hint",
        "This line's levels: 10..90% of the amplitude, 10..90% view of the scale shown, 0.2..0.8 values; empty: as every line",
        "このチャンネルのレベル: 10..90%（振幅に対する割合）、10..90% view（表示中の縦軸に対する割合）、0.2..0.8（値）。空欄なら全チャンネル共通の設定",
    ),
    ("run.compare", "Beside the recording's verdicts", "記録の合否と比較"),
    ("run.differ", "differ:", "相違:"),
    ("run.differ_only", "Only where they differ", "相違のみ"),
    ("run.in_run", "This run", "テスト実行"),
    ("run.in_recording", "The recording's", "記録"),
    (
        "run.compare_show",
        "a click shows the section",
        "クリックでその区間を表示",
    ),
    ("ui.analysis_range", "Analyzed", "解析範囲"),
    ("ui.analysis_whole", "all of the part", "区画全体"),
    ("ui.threshold", "Threshold", "しきい値"),
    (
        "ui.threshold_hint",
        "a digital line made from this one: 1.65, or 1.4..1.9 with hysteresis (auto: found from the samples; empty: none). Analysis, the pattern search, the measurements and CSV read it",
        "このチャンネルからデジタルチャンネルを作ります: 1.65、ヒステリシス付きなら 1.4..1.9（「自動」でサンプルから決める。空欄でなし）。解析・パターン検索・測定・CSV で使われます",
    ),
    ("ui.derived_from", "made from", "元のチャンネル"),
    (
        "msg.no_auto_threshold",
        "not a digital signal's two levels, so there is no threshold to find (type one, as 1.65)",
        "2 つの高さに分かれた信号ではないので、しきい値を決められません（1.65 のように入れてください）",
    ),
    ("ui.threshold_auto", "Digital: find the threshold", "デジタル化（自動）"),
    (
        "ui.threshold_auto_tip",
        "Finds the threshold between the signal's two levels and puts the digital line under this one, read like any line",
        "信号の 2 つの高さの間にしきい値を決めて、すぐ下にデジタルの線を出します。ほかの線と同じように解析します",
    ),
    (
        "msg.threshold",
        "A threshold is a number, or LO..HI",
        "しきい値は数値か LO..HI で指定してください",
    ),
    ("ui.math", "Math line", "演算チャンネル"),
    (
        "ui.math_hint",
        "an analog line made from others: A0 - A1, A0 * A1, A0 * 2 + 0.1 (+ - * /, brackets and abs(x), sqrt(x), integ(x), deriv(x), avg(x, W seconds), lowpass(x, F Hz), highpass(x, F Hz), median(x, W seconds); the lines by name, as shown: probe and offset applied; empty: none). The measurements, CSV and a threshold read it",
        "他のアナログチャンネルから作るチャンネル: A0 - A1、A0 * A1、A0 * 2 + 0.1（+ - * /・括弧・abs(x)・sqrt(x)・integ(x) 積分・deriv(x) 微分・avg(x, W 秒) 移動平均・lowpass(x, F Hz) ローパス・highpass(x, F Hz) ハイパス（一次）・median(x, W 秒) 移動中央値。チャンネルは名前で指定し、値はプローブ倍率とオフセットを反映した表示値。空欄でなし）。測定・CSV・しきい値で使われます",
    ),
    ("ui.math_add", "Add", "追加"),
    (
        "ui.picked_up",
        "The picked lines up a place",
        "選択したチャンネルを 1 つ上へ",
    ),
    ("ui.callout_new", "Note", "注記"),
    ("ui.callouts", "Callouts", "吹き出し"),
    (
        "ui.callouts_hint",
        "Boxes of text over the waves with an arrow to a time on a line, or to a range of it (a band): Shift+M or the waveform's menu puts one at the pointer, on the line under it, or over the selection; drag the box to move it, its lower right corner to make it larger, the arrow's tip to point it elsewhere; double-click the box to change its text there; ↗ adds an arrow to each line picked (Ctrl+click on the names); kept with the markers",
        "波形の上に置く、矢印でチャンネルの時刻（または範囲: 帯）を指すテキストボックスです。Shift+M か波形のメニューで、ポインター位置（その下のチャンネル）または選択範囲に置きます。ボックスをドラッグで移動、右下の角をドラッグでサイズ変更、矢印の先をドラッグで指す位置を変更、ダブルクリックでその場で文字を編集できます。↗ で選択したチャンネル（名前を Ctrl+クリック）それぞれに矢印を追加します。マーカーと一緒に保存されます",
    ),
    (
        "ui.callout_arrows",
        "An arrow to each line picked too",
        "選択したチャンネルそれぞれにも矢印を追加",
    ),
    (
        "ui.callout_fit",
        "Its box as large as its text",
        "ボックスを文字に合わせる",
    ),
    (
        "msg.callout_pick",
        "Pick the lines to point at (Ctrl+click on their names) that it does not point at yet",
        "まだ指していないチャンネルを選択してください（名前を Ctrl+クリック）",
    ),
    ("ui.callout_axis", "time axis", "時間軸"),
    ("ui.add_callout", "Add a callout", "吹き出しを追加"),
    ("ui.callout_range", "Add one over the selection", "選択範囲に追加"),
    (
        "ui.callout_to_range",
        "Point it at the selection (a band)",
        "選択範囲を指す（帯）",
    ),
    (
        "ui.callout_to_tick",
        "Point it at one time again",
        "1 点を指すように戻す",
    ),
    ("ui.callout_color", "Its colour", "吹き出しの色"),
    ("ui.callout_arrow_color", "This arrow's colour", "この矢印の色"),
    (
        "msg.autoset_none",
        "No line shown to set by",
        "合わせる対象のチャンネルが表示されていません",
    ),
    (
        "msg.autoset_no_period",
        "No period near the view's middle",
        "表示範囲の中央付近に周期が見つかりません",
    ),
    (
        "ui.callout_arrow_color_off",
        "The callout's colour again",
        "吹き出しの色に戻す",
    ),
    ("ui.callout_text", "A callout's text", "吹き出しの文字"),
    (
        "ui.drag_row",
        "Drag to move the line (the picked lines go with a picked one)",
        "ドラッグでチャンネルを移動（選択中のチャンネルなら選択したもの全部）",
    ),
    (
        "ui.picked_down",
        "The picked lines down a place",
        "選択したチャンネルを 1 つ下へ",
    ),
    ("ui.math_name", "name", "名前"),
    ("msg.math", "The expression is not read", "式を解釈できません"),
    ("ui.csv_every", "CSV: a row every", "CSV の出力間隔"),
    (
        "ui.csv_every_hint",
        "Save the lines as CSV writes a row at each such interval (rounded to whole ticks) with each line's level and value there; empty: a row where any line changes",
        "「チャンネルを CSV で保存」で、この間隔ごと（サンプル単位に丸め）に各チャンネルのレベルと値を 1 行ずつ書き出します。空欄ならいずれかのチャンネルが変化するたびに 1 行",
    ),
    (
        "msg.csv_every",
        "A CSV row's interval",
        "CSV の出力間隔として正しくありません",
    ),
    (
        "ui.verdicts_hint",
        "No test run open: the verdicts this recording keeps (wireskein verify --mark). A click shows the section",
        "テスト実行は開かれていません。この記録に保存されている合否（wireskein verify --mark）を表示しています。クリックでその区間を表示",
    ),
    // decode by hand
    (
        "ui.decode_hint",
        "Choose a protocol, a line for each role and its settings. The bus is read as given; the other lines are still analyzed automatically",
        "プロトコル・役割ごとのチャンネル・設定を選びます。このバスは指定どおりに読み、ほかの線はこれまでどおり自動で解析します",
    ),
    ("ui.protocol", "Protocol", "プロトコル"),
    ("ui.roles", "Roles", "役割"),
    ("ui.add_decode", "Add this bus", "このバスを足す"),
    ("ui.manual_buses", "Buses added by hand", "手で足したバス"),
    ("ui.optional", "(optional)", "（省略可）"),
    (
        "ui.auto_analysis",
        "None: every line is analyzed automatically",
        "なし: 全部の線を自動で解析しています",
    ),
    // keys
    (
        "ui.keys_hint",
        "Every command with its keys; Bind waits for the key to give it",
        "すべてのコマンドとキーの一覧です。「割り当て」を押してから、割り当てるキーを押してください",
    ),
    ("ui.command", "Command", "コマンド"),
    ("ui.key", "Keys", "キー"),
    ("ui.bind", "Bind", "割り当て"),
    ("ui.press_key", "Press the key for", "キーを押してください:"),
    ("ui.run", "Run it", "実行"),
    ("ui.default_keys", "Default keys", "既定に戻す"),
    // capture
    ("cap.devices", "Devices", "デバイス"),
    ("ui.lanes", "Lanes", "行の高さ"),
    ("ui.lanes_fit", "Auto", "自動"),
    ("ui.capture_button", "● Capture", "● 取り込み"),
    ("cap.refresh", "List again", "再検索"),
    ("cap.listing", "Looking for devices…", "デバイスを検索中…"),
    ("cap.none_found", "No device found", "デバイスが見つかりません"),
    ("cap.kind_failed", "could not look", "検索できませんでした"),
    ("cap.source", "Source", "ソース"),
    (
        "cap.source_hint",
        "KIND:ADDRESS, e.g. demo:buses, demo:counter?lines=8&drop=3, sigrok:fx2lafw, scope:192.168.1.50",
        "種類:アドレス（例: demo:buses、demo:counter?lines=8&drop=3、sigrok:fx2lafw、scope:192.168.1.50）",
    ),
    ("cap.open", "Open", "開く"),
    ("cap.sigrok_tools", "sigrok-cli programs", "sigrok-cli のプログラム"),
    (
        "cap.sigrok_none",
        "None: install sigrok-cli or add a fork by its path",
        "見つかりません。sigrok-cli をインストールするか、フォークをパスで追加してください",
    ),
    ("cap.sigrok_on_path", "on PATH", "PATH 上"),
    ("cap.sigrok_usual", "where it is installed", "標準のインストール先"),
    ("cap.sigrok_added", "added here", "ここで追加"),
    ("cap.sigrok_env", "WIRESKEIN_SIGROK_CLI", "WIRESKEIN_SIGROK_CLI"),
    ("cap.sigrok_remove", "Take it out", "削除"),
    ("cap.sigrok_path", "Program", "プログラム"),
    (
        "cap.sigrok_path_hint",
        "the full path of a sigrok-cli or a fork of it",
        "sigrok-cli またはそのフォークのフルパス",
    ),
    ("cap.sigrok_name", "Name", "名前"),
    ("cap.sigrok_name_hint", "its file's name", "ファイル名"),
    ("cap.sigrok_add", "Add", "追加"),
    ("cap.sigrok_added_msg", "sigrok-cli added", "sigrok-cli を追加しました"),
    (
        "cap.sigrok_no_config",
        "No config is kept (--no-config): add one to the tools file or WIRESKEIN_SIGROK_CLI",
        "設定を保存しないモードで起動しています（--no-config）。ツールのファイルか WIRESKEIN_SIGROK_CLI で追加してください",
    ),
    (
        "cap.sigrok_help",
        "A device found by one of them is listed above as sigrok:DRIVER?cli=NAME. The command lines and Python see \
         these too.",
        "これらで見つかったデバイスは、上の一覧に sigrok:ドライバー?cli=名前 として表示されます。コマンドラインと Python からも同じものが使われます。",
    ),
    (
        "cap.sigrok_auto",
        "the first with its driver",
        "そのドライバーを持つ最初のもの",
    ),
    ("cap.opening", "Opening the device…", "デバイスを開いています…"),
    ("cap.facts", "The device", "デバイス情報"),
    ("cap.hold", "Held by", "排他方法"),
    ("cap.hold_none", "nothing (no other user)", "なし（他に使用者がいない）"),
    ("cap.hold_lease", "a lease kept by the device", "デバイス側のリース"),
    ("cap.hold_lock", "a lock on the host", "ホストのロック"),
    ("cap.firmware", "Needs at each open", "開くたびに必要"),
    ("cap.lines", "Lines", "チャンネル"),
    ("cap.line_id", "Device's id", "デバイス上の ID"),
    ("cap.line_name", "Name", "名前"),
    ("cap.all", "All", "すべて"),
    ("cap.none", "None", "なし"),
    ("cap.rate", "Rate", "サンプリングレート"),
    ("cap.rate_max", "at most", "最大"),
    ("cap.length", "Length", "取り込み長"),
    ("cap.samples", "samples", "サンプル"),
    ("cap.seconds", "seconds", "秒"),
    ("cap.max_samples", "the memory keeps at most", "メモリーの上限"),
    ("cap.mode", "Mode", "モード"),
    ("cap.mode_oneshot", "One-shot", "ワンショット"),
    ("cap.mode_repeat", "Repeat (segments)", "繰り返し（セグメント）"),
    ("cap.mode_stream", "Stream", "ストリーミング"),
    ("cap.mode_ring", "Ring (the last kept)", "リング（最新分を保持）"),
    ("live.ring_kept", "Kept if stopped now →", "今停止するとここから保持 →"),
    (
        "cap.ring_hint",
        "Streams until stopped, shown as it comes; only the last of this length is kept",
        "停止するまでストリーミングし、届いた分から表示します。保持するのは最新のこの長さ分だけです",
    ),
    ("cap.segments", "Segments", "セグメント数"),
    ("cap.trigger", "Trigger", "トリガー"),
    ("cap.trigger_none", "none (at once)", "なし（すぐに開始）"),
    ("cap.pretrigger", "Before the trigger", "プリトリガー"),
    ("cap.threshold", "Threshold", "しきい値"),
    ("cap.threshold_device", "the device's own", "デバイスの既定値"),
    ("cap.reductions", "Reduced lines", "間引くチャンネル"),
    ("cap.every", "every", "間隔"),
    ("cap.on_loss", "On a loss", "データ欠落時"),
    (
        "cap.on_loss_stop",
        "stop (keep what came)",
        "停止（取り込めた分は保持）",
    ),
    ("cap.on_loss_continue", "go on to the end", "最後まで続行"),
    ("cap.save_to", "Write to", "保存先"),
    (
        "cap.save_hint",
        "empty: kept in memory until saved",
        "空欄なら保存するまでメモリーに保持します",
    ),
    ("cap.also", "At the same time", "同時に取り込む"),
    (
        "cap.also_tip",
        "Other devices, each kept as a preset, taken together with this one. Each goes into a file of its own beside \
         this one's, laid onto its time by the clock; all are shown under this one's",
        "プリセットに保存した別のデバイスを、このデバイスと同時に取り込みます。デバイスごとに別のファイルになり、時刻を合わせて保存します。取り込みが終わると、全部が同じ時間軸に並びます",
    ),
    (
        "cap.also_empty",
        "Keep another device's settings as a preset first",
        "先に、別のデバイスの設定をプリセットに保存してください",
    ),
    (
        "cap.also_file",
        "Devices taken at the same time are written to files: give a .wireskein file to write to",
        "同時に取り込むデータはファイルに保存します。保存先に .wireskein のファイルを指定してください",
    ),
    (
        "cap.also_same",
        "this device is taken already",
        "このデバイスは、すでに取り込む対象です",
    ),
    ("cap.also_got", "Taken at the same time", "同時に取り込んだデータ"),
    ("cap.start", "Start", "開始"),
    ("cap.stop", "Stop", "停止"),
    ("cap.force", "Trigger now", "強制トリガー"),
    (
        "cap.no_force",
        "No capture waiting for a trigger it can be given now (a software trigger, or a device that can)",
        "今すぐトリガーをかけられる取り込みがありません（ソフトウェアトリガー、または強制トリガーに対応したデバイスでトリガー待ちのもの）",
    ),
    (
        "cap.repeat",
        "Capture with the last capture's settings",
        "前回の設定に戻して取り込む",
    ),
    ("cap.state_queued", "Waiting", "待機中"),
    ("cap.state_running", "Capturing", "取り込み中"),
    ("cap.state_done", "Done", "完了"),
    ("cap.state_failed", "Failed", "失敗"),
    ("cap.stopping", "stopping…", "停止中…"),
    ("cap.stage_taking", "taking", "取り込み中"),
    ("cap.stage_reading", "reading out", "読み出し中"),
    ("cap.elapsed", "Elapsed", "経過"),
    ("cap.bytes", "Received", "受信量"),
    ("cap.backlog", "Waiting to be written", "書き込み待ち"),
    ("cap.backlog_max", "most", "最大"),
    ("cap.losses", "Losses", "データ欠落"),
    (
        "cap.lost",
        "Data was lost: the capture is a failure (what came is kept)",
        "データが欠落しました。この取り込みは失敗です（取り込めた分は保持しています）",
    ),
    ("cap.saved_to", "Written to", "保存先"),
    ("cap.in_memory", "In memory (not saved yet)", "メモリー上（未保存）"),
    ("cap.save_as", "Save as…", "名前を付けて保存…"),
    ("cap.report", "Save what the device said…", "機器とのやり取りを保存…"),
    (
        "cap.report_tip",
        "Does it look wrong? A file to send, with what was sent to the device and the beginning of what it answered \
         (docs/device-report.md)",
        "値がおかしいときに送るファイルです。機器に送ったものと、届いた応答の先頭が入ります（docs/device-report.ja.md）",
    ),
    (
        "cap.no_report",
        "No capture from a device yet",
        "機器からの取り込みがまだありません",
    ),
    ("cap.presets", "Presets", "プリセット"),
    ("cap.preset_save", "Keep the form as", "現在の設定を保存:"),
    ("cap.load", "Load", "読み込む"),
    ("cap.presets_export", "Export…", "エクスポート…"),
    ("cap.presets_import", "Import…", "インポート…"),
    (
        "cap.live_next",
        "The waveform grows as the device sends; the numbers above are what the device tells as it goes.",
        "波形はデバイスからデータが届くたびに描画されます。上の数値は取り込み中にデバイスから報告される値です。",
    ),
    (
        "cap.native_only",
        "Capturing from a device is not possible here; the desktop app can.",
        "ここではデバイスから取り込めません。デスクトップ版なら取り込めます。",
    ),
    (
        "cap.broke",
        "WireSkein stopped on an error of its own while it used the device ({why}). Load the page again before the next \
         capture",
        "デバイスを使っている間に、WireSkein 自身のエラーで止まりました（{why}）。次の取り込みの前に、ページを読み込み直してください",
    ),
    (
        "cap.no_kinds",
        "No kind of capture device is known here.",
        "利用できる取り込みデバイスの種類がありません。",
    ),
    ("cap.open_first", "Open a device first", "先にデバイスを開いてください"),
    (
        "cap.no_lines",
        "Choose at least one line",
        "チャンネルを 1 つ以上選択してください",
    ),
    (
        "cap.empty_name",
        "Every line taken needs a name",
        "取り込むチャンネルにはすべて名前が必要です",
    ),
    (
        "cap.same_name",
        "Two lines have the same name",
        "同じ名前のチャンネルがあります",
    ),
    (
        "cap.trigger_external",
        "The device's trigger input (EXT)",
        "デバイスのトリガー入力（EXT）",
    ),
    (
        "cap.trigger_external_tip",
        "A signal on the device's EXT connector starts the capture. It is not recorded, so it takes no channel",
        "デバイスの EXT に来た信号で取り込みを始めます。記録には残らないので、チャンネルを使いません",
    ),
    (
        "cap.trigger_volts",
        "A trigger on an analog line needs its volts",
        "アナログチャンネルのトリガーには電圧の指定が必要です",
    ),
    ("cap.analog", "Analog lines", "アナログチャンネル"),
    ("cap.volts", "at", "電圧"),
    ("cap.options", "The device's settings", "デバイスの設定"),
    ("cap.option_default", "default", "既定"),
    // the request's own settings a device may declare (`Caps::options`): their names in both languages, and those
    // of WireSkein's own drivers; any other keeps the label its device gives
    ("cap.no_rate", "Give a rate", "サンプリングレートを指定してください"),
    ("cap.no_length", "Give a length", "取り込み長を指定してください"),
    (
        "cap.trigger_off",
        "The trigger's line is not taken",
        "トリガーのチャンネルが取り込み対象になっていません",
    ),
    (
        "cap.pretrigger_alone",
        "Samples before the trigger need a trigger",
        "プリトリガーを使うにはトリガーの設定が必要です",
    ),
    (
        "cap.reduction_off",
        "A reduced line is not taken",
        "間引くチャンネルが取り込み対象になっていません",
    ),
    ("cap.running", "A capture is running", "取り込み中です"),
    ("cap.no_last", "No capture started yet", "まだ取り込みを行っていません"),
    (
        "cap.preset_name",
        "Give the preset a name",
        "プリセット名を入力してください",
    ),
    ("cap.no_preset", "No such preset", "そのプリセットはありません"),
    (
        "cap.presets_bad",
        "Not a presets file",
        "プリセットのファイルではありません",
    ),
    (
        "cap.save_memory_only",
        "It is in a WireSkein file already: save it there",
        "すでに WireSkein の記録です。そのまま保存してください",
    ),
    (
        "save.same_file",
        "it is the file the recording was opened from: give another name",
        "開いた元のファイルです。別の名前にしてください",
    ),
    (
        "save.cannot_hold",
        "Only a .wireskein file holds markers and notes: give a name that ends in .wireskein",
        "マーカーとメモを保存できるのは .wireskein だけです。.wireskein で終わる名前にしてください",
    ),
    (
        "save.as_wireskein_first",
        "Annotations are kept in a WireSkein file: save the recording as one first (Ctrl+S)",
        "注釈は WireSkein のファイルに保存します。先に記録を保存（Ctrl+S）してください",
    ),
    (
        "note.nothing_to_keep",
        "There is nothing to keep a note with yet: the capture still runs, or the recording is a made-up one",
        "まだメモを保存する記録がありません（取り込みの途中か、作り物の記録です）",
    ),
    ("cap.follow", "Follow the end", "末尾を追従"),
    (
        "cap.live_missed",
        "skipped while drawing (the drawing fell behind; the capture keeps everything)",
        "描画が追いつかずに省略した分（取り込んだデータはすべて保持しています）",
    ),
    // a recording not saved
    ("unsaved.title", "Not saved", "未保存"),
    (
        "unsaved.capture",
        "This capture is held in memory only: it was never written to a file.",
        "この取り込みはメモリー上にしかなく、まだファイルに保存されていません。",
    ),
    (
        "unsaved.markers",
        "Its markers were changed and not written back.",
        "マーカーが変更されていますが、まだファイルに保存されていません。",
    ),
    (
        "unsaved.ask",
        "Save it before it is let go?",
        "閉じる前に保存しますか？",
    ),
    (
        "unsaved.new_file",
        "The file it was opened from cannot hold them, and stays as it is: the recording is saved with them as a \
         WireSkein file.",
        "元のファイルには書き込めない形式です。元のファイルはそのままにして、記録と一緒に WireSkein のファイルとして保存します。",
    ),
    (
        "save.exists",
        "There is a file of this name: it will be written over",
        "同じ名前のファイルがあります。上書きされます",
    ),
    ("unsaved.save", "Save", "保存"),
    (
        "unsaved.capturing",
        "A capture is running. Closing stops it, and what it has taken so far is lost.",
        "取り込みの途中です。閉じると取り込みを止め、ここまでに取った記録は残りません。",
    ),
    ("unsaved.stop_close", "Stop and close", "止めて閉じる"),
    (
        "cap.unwritten",
        "Not written to {path} ({why}): the recording is held in memory here, not saved yet",
        "{path} に書き込めませんでした（{why}）。記録は、まだ保存されていない状態でここに残っています",
    ),
    (
        "cap.no_dir",
        "There is no such folder to write to",
        "保存先のフォルダがありません",
    ),
    (
        "ui.config_unread",
        "Some of the settings could not be read and were left out; the file as it was is kept as {path}",
        "設定の一部を読めなかったので、その分は既定に戻しました。元のファイルは {path} に残しています",
    ),
    ("unsaved.discard", "Discard", "保存しない"),
    (
        "unsaved.need_path",
        "Give a file to save it to",
        "保存先のファイルを指定してください",
    ),
    (
        "unsaved.captured",
        "A capture has ended: its recording opens in place of this one once you answer.",
        "取り込みが完了しました。回答すると、この記録の代わりに取り込んだ記録を開きます。",
    ),
    (
        "unsaved.no_cancel",
        "A capture's recording waits to be opened: save or discard the one open",
        "取り込んだ記録が開くのを待っています。開いている記録を保存するか、保存しないかを選んでください",
    ),
    (
        "unsaved.answer_first",
        "Answer the question about the recording open first",
        "先に、開いている記録についての確認に回答してください",
    ),
    ("ui.font", "Japanese font", "日本語フォント"),
    // radix
    ("radix.hex", "Hex", "16 進"),
    ("radix.dec", "Decimal", "10 進"),
    ("radix.bin", "Binary", "2 進"),
    ("radix.ascii", "ASCII", "ASCII"),
    // the web app (no disk: files come as bytes and leave as downloads)
    (
        "web.open_hint",
        "A recording (.wireskein, .sr, .vcd, .csv, .isf, .trc, .bin): choose it, or drop it on the window",
        "記録（.wireskein・.sr・.vcd・.csv・.isf・.trc・.bin）を選択するか、ウィンドウにドロップしてください",
    ),
    ("web.drop", "Drop a recording to open it", "ドロップして記録を開く"),
    (
        "web.markers_kept",
        "In the browser the markers are kept by saving the recording with them (Ctrl+S): written back to its file \
         where the browser can (Chrome and Edge; wireskein gui), otherwise a download. A range saved as a recording \
         takes its markers too",
        "ブラウザでは、マーカーは記録と一緒に保存して残します（Ctrl+S）。Chrome・Edge と wireskein gui では元のファイルに書き戻し、それ以外はダウンロードになります。範囲を記録として保存した場合もマーカーが含まれます",
    ),
    (
        "web.save_download",
        "Save downloads the recording with its markers written in.",
        "「保存」で、マーカーを書き込んだ記録をダウンロードします。",
    ),
    (
        "web.save_in_place",
        "Save writes the recording back to its file, with its markers, notes and channel layout.",
        "「保存」で、マーカー・メモ・チャンネルの並びを含めて記録を元のファイルに書き戻します。",
    ),
    ("web.saved", "Saved to", "保存しました:"),
    (
        "web.kept_in",
        "This browser, for this address",
        "このブラウザ（このアドレスごと）",
    ),
    (
        "web.core_stopped",
        "This tab has stopped (out of memory, or a fault in the app): close it, or load the page again. Captures not \
         saved in it are lost",
        "このタブは止まりました（メモリー不足、またはアプリの不具合）。タブを閉じるか、ページを読み込み直してください。このタブの保存していない取り込みは失われます",
    ),
    (
        "web.save_failed",
        "Could not write it back, so it was downloaded instead",
        "書き戻せなかったため、代わりにダウンロードしました",
    ),
    (
        "web.notes_kept",
        "A note goes into the recording and is kept by saving it (back to its file in Chrome, Edge and wireskein \
         gui; otherwise a download); notes are added, never rewritten",
        "メモは記録に書き込まれ、記録を保存すると残ります（Chrome・Edge と wireskein gui では元のファイルへ、それ以外はダウンロード）。メモは追記のみで、書き換えません",
    ),
    (
        "unsaved.notes",
        "Notes were added and not written back.",
        "メモが追加されていますが、まだファイルに保存されていません。",
    ),
    (
        "unsaved.settings",
        "The measurements' setup or limits, or the analysis hints, were changed and not written back.",
        "測定の設定・上限・下限か、解析のヒントが変更されていますが、まだファイルに保存されていません。",
    ),
    (
        "unsaved.moved",
        "A recording captured with it was moved in time, and its file does not have it yet.",
        "同時に取り込んだ記録の位置が変更されていますが、まだファイルに保存されていません。",
    ),
    // a save that would write over a file another tool changed (`Reason::Changed`)
    (
        "unsaved.changed_title",
        "The file changed",
        "ファイルが変更されています",
    ),
    (
        "unsaved.changed",
        "The file was changed by something else after it was opened here (a note added, a capture written over it). \
         Nothing has been written yet.",
        "ここで開いた後に、ファイルが他から変更されています（メモの追加、取り込みによる上書きなど）。まだ何も書き込んでいません。",
    ),
    (
        "unsaved.changed_ask",
        "Overwrite it, losing that change, or keep this one elsewhere?",
        "その変更を破棄して上書きしますか？ それとも、こちらを別に保存しますか？",
    ),
    ("unsaved.overwrite", "Overwrite anyway", "上書きする"),
    ("unsaved.save_download", "Save as a download", "ダウンロードとして保存"),
    ("unsaved.save_copy", "Save a copy", "コピーを保存"),
    (
        "unsaved.save_copy_hint",
        "A copy of the file as it is now, with these markers written in; the file stays as the other tool wrote it",
        "現在のファイルのコピーにこのマーカーを書き込みます。元のファイルは他のツールが書いたままになります",
    ),
    (
        "unsaved.changed_gone",
        "The file changed where it is and the recording from there is no longer open: it was downloaded instead",
        "元のファイルが変更されており、その記録はもう開かれていないため、代わりにダウンロードしました",
    ),
    (
        "web.run_native",
        "A test run is a folder: run.json and its recordings. Choose it, or drop it on the window. It is read and \
         verified in this browser; nothing is sent",
        "テスト実行は、run.json と記録が入ったフォルダです。選ぶか、ウィンドウにドロップしてください。読み込みも検証もこのブラウザの中で行い、どこにも送信しません",
    ),
    (
        "web.run_browse",
        "The recordings and runs served here",
        "ここで開ける記録とテスト実行",
    ),
];

/// The strings of the analysis steered (hints, definitions), its terminals and its export.
pub const TEXTS_ANALYSIS: &[(&str, &str, &str)] = &[
    ("hint.not", "≠ not", "≠ 違う"),
    ("hint.is", "= it is", "= 指定"),
    ("hint.group", "⊂ one bus:", "⊂ 1 つのバス:"),
    ("ui.hints", "Hints", "ヒント"),
    (
        "ui.hints_none",
        "No hints: the reading is automatic",
        "ヒントなし（自動で解読）",
    ),
    (
        "ui.hints_waiting",
        "Hints on the lines of the buses added by hand are not used",
        "手で足したバスの線についてのヒントは使われません",
    ),
    ("ui.clear_hints", "Clear the hints", "ヒントをクリア"),
    ("ui.use_for_capture", "Use for the next capture", "次の取り込みに使う"),
    ("ui.not_this", "Not this", "これではない"),
    (
        "ui.not_this_tip",
        "Read the part again without this reading",
        "この解読結果を除外して、区画を再解析します",
    ),
    ("ui.hint_is", "It is…", "指定…"),
    (
        "ui.hint_is_tip",
        "Say which protocol, lines and settings it is, then read again",
        "プロトコル・チャンネル・設定を指定して再解析します",
    ),
    ("ui.one_bus", "One bus", "1 つのバス"),
    (
        "ui.one_bus_tip",
        "Its lines are one bus: read again with no reading across their edge",
        "これらのチャンネルを 1 つのバスとして扱い、他のチャンネルにまたがる解読を除外して再解析します",
    ),
    (
        "ui.lines_one_bus",
        "Marked lines are one bus (hint)",
        "チェックしたチャンネルを 1 つのバスとして再解析（ヒント）",
    ),
    (
        "ui.hint_add",
        "Read again with this as a hint",
        "これをヒントにして再解析",
    ),
    (
        "ui.hint_note",
        "A hint narrows what the automatic analysis tries (of the settings it takes the baud rate); a bus added is \
         read as given",
        "ヒントは自動解析が試す候補を絞り込みます（設定のうち使うのはボーレートだけです）。足したバスは指定どおりに読みます",
    ),
    ("panel.terminal", "Terminal", "ターミナル"),
    ("ui.terminal", "Terminal", "ターミナル"),
    (
        "term.none",
        "No characters read on a bus",
        "バスから読み取った文字はありません",
    ),
    ("term.auto", "As the bytes are", "自動（バイト列から判断）"),
    ("term.text", "Text (lines)", "テキスト（行ごと）"),
    ("term.hex", "Hex (silences)", "16 進（無信号で区切る）"),
    ("term.copy", "Copy", "コピー"),
    ("term.copied", "Copied", "コピーしました"),
    ("term.lines", "lines", "行"),
    ("term.cut", "cut short", "途中で終了"),
    ("job.export", "Export", "エクスポート"),
    (
        "ui.export_analysis",
        "Export the analysis (JSON)",
        "解析結果をエクスポート（JSON）",
    ),
    (
        "ui.save_annotations",
        "Keep as annotations in the file",
        "注釈としてファイルに保存",
    ),
    (
        "msg.annotations_saved",
        "The annotations are kept in the file (decode/annotations.json)",
        "注釈をファイルに保存しました（decode/annotations.json）",
    ),
    ("panel.analysis_settings", "What is analyzed", "解析する範囲"),
    ("ui.definitions", "Definitions directories", "定義ディレクトリ"),
    (
        "ui.definitions_hint",
        "The analysis here reads each directory's device packs (devices/), runs its protocol tables \
         (protocols/*.toml) and reads the marker lines on the UART buses with its marker dialects (markers/*.toml), \
         each table and dialect with what it did under it; analyzing again reads the directory again.",
        "ここでの解析では、各ディレクトリのデバイス定義（devices/）を読み込み、プロトコル表（protocols/*.toml）を実行し、マーカー書式（markers/*.toml）で UART バス上のマーカー行を解読します。表と書式ごとの結果はその下に表示されます。再解析するとディレクトリを読み直します。",
    ),
    ("ui.definitions_add", "Add a directory", "ディレクトリを追加"),
    ("ui.drafts", "Written here", "ここで書く"),
    (
        "ui.drafts_hint",
        "Write a definition here and apply it: it is put on the recording at once, as a definitions directory's file \
         at its place is (docs/extending.md): a device pack, a protocol table, or a marker dialect (its segments a layer \
         of the UART bus the marker lines are on). Tables, not code. Kept with the app's settings, for every recording.",
        "ここで定義を書いて適用すると、すぐに現在の記録に反映されます（定義ディレクトリの該当する場所にファイルを置いたのと同じです。docs/extending.ja.md）。書けるのはデバイス定義・プロトコル表・マーカー書式（区間はマーカー行がある UART バスのレイヤーになります）で、コードではなく表です。アプリの設定に保存され、どの記録にも適用されます。",
    ),
    ("ui.draft_path", "Place", "場所"),
    ("ui.draft_text", "Definition", "定義"),
    ("ui.draft_template", "Start from", "テンプレート"),
    ("ui.draft_frame", "Protocol: frames", "プロトコル: フレーム"),
    (
        "ui.draft_lines",
        "Protocol: lines on a UART pair",
        "プロトコル: UART ペア上の行",
    ),
    ("ui.draft_device", "Device pack", "デバイス定義"),
    ("ui.draft_apply", "Apply", "適用"),
    ("ui.draft_complete", "Complete (Ctrl+Space)", "補完（Ctrl+Space）"),
    ("ui.draft_edit", "Edit", "編集"),
    ("ui.draft_write", "Write into a directory…", "ディレクトリに保存…"),
    ("ui.draft_dialect", "Marker dialect", "マーカー書式"),
    ("ui.segments", "segments", "区間"),
    ("ui.marker_lines", "marker lines", "マーカー行"),
    (
        "ui.segments_other",
        "the marker lines here are another dialect's",
        "この記録のマーカー行は別の書式です",
    ),
    (
        "ui.segments_none",
        "no marker lines of it on this recording",
        "この記録にはこの書式のマーカー行がありません",
    ),
    (
        "ui.segment_problems",
        "problems in the segments (not closed, an end of another's)",
        "区間の問題（閉じていない、別の区間の終わりと対応している）",
    ),
    ("ui.marker_segments", "Marker segments", "マーカー区間"),
    (
        "ui.marker_segments_hint",
        "The segments the marker lines of a UART mark (docs/markers.md): choose the line and the dialect of the marker \
         stream, or leave them to be found; analyse one segment (the buses found over all of the part, their items \
         those within it), or write the segments out as `wireskein segments --results --events` does. Not kept in \
         the recording.",
        "UART のマーカー行で区切られた区間です（docs/markers.ja.md）。マーカーのストリームのチャンネルと書式を選ぶか、自動検出に任せます。1 つの区間だけを解析する（バスは区画全体から検出し、項目は区間内のものだけを表示）か、区間を書き出します（`wireskein segments --results --events` と同じ形式）。記録には保存されません。",
    ),
    ("ui.marker_line", "Line", "チャンネル"),
    ("ui.marker_dialect", "Dialect", "書式"),
    ("ui.marker_found", "Found", "自動"),
    (
        "ui.marker_none",
        "no marker stream on this recording",
        "この記録にはマーカーのストリームがありません",
    ),
    ("ui.segment_analyze", "Analyze", "解析"),
    ("ui.segment_whole", "Back to all of the part", "区画全体の解析に戻す"),
    ("ui.segment_in_view", "Analysing the segment", "解析中の区間"),
    ("ui.segments_export", "Write the segments out…", "区間をエクスポート…"),
    (
        "ui.draft_waiting",
        "not analysed with it yet",
        "まだこの定義で解析していません",
    ),
    (
        "ui.draft_nothing",
        "on no bus of this recording",
        "この記録のどのバスにも一致しません",
    ),
    ("ui.draft_found", "found on", "検出先"),
    (
        "ui.draft_hidden",
        "below the score shown (0.3)",
        "表示するスコア（0.3）未満",
    ),
    ("ui.draft_raised", "bus's score", "バスのスコア"),
    (
        "msg.drafts_written",
        "The definitions written here are written into the directory",
        "ここで書いた定義をディレクトリに保存しました",
    ),
    ("ui.devices_read", "devices/ read", "devices/ を読み込み済み"),
    ("ui.no_devices", "no devices/", "devices/ なし"),
    (
        "web.definitions",
        "Choose a definitions directory, or device packs alone, from this computer: their device packs (devices/) are \
         read, their protocol tables (protocols/*.toml) and marker dialects (markers/*.toml) run here, as the desktop \
         app reads a directory, and kept in this browser for the next time.",
        "このコンピュータの定義ディレクトリ、またはデバイス定義だけを選択します。デバイス定義（devices/）を読み込み、プロトコル表（protocols/*.toml）とマーカー書式（markers/*.toml）をここで実行し（デスクトップ版がディレクトリを読むのと同じです）、次回のためにこのブラウザに保存します。",
    ),
    (
        "web.definitions_files",
        "Add device packs (.toml)",
        "デバイス定義を追加（.toml）",
    ),
];

/// Every string: this table's, the waveform tools' (`crate::text_tools`) and the analysis steered's.
pub fn all() -> impl Iterator<Item = &'static (&'static str, &'static str, &'static str)> {
    TEXTS
        .iter()
        .chain(crate::text_tools::TEXTS)
        .chain(TEXTS_ANALYSIS)
        .chain(crate::text_checks::TEXTS)
        .chain(crate::text_more::TEXTS)
        .chain(crate::text_windows::TEXTS)
        .chain(crate::text_soft::TEXTS)
        .chain(crate::text_summary::TEXTS)
        .chain(crate::text_setup::TEXTS)
        .chain(crate::text_shell::TEXTS)
        .chain(crate::text_ribbon::TEXTS)
        .chain(crate::text_tips::TEXTS)
        .chain(crate::text_range::TEXTS)
        .chain(crate::text_findings::TEXTS)
        .chain(crate::text_errors::TEXTS)
}

/// A result field's title in a list's head where its key is terse (`a`, `rnw`, `apndp`): None for the others,
/// shown by their keys.
pub fn field_title(key: &str, lang: Lang) -> Option<&'static str> {
    find(&format!("field.{key}"), lang)
}

/// The string of `key` in `lang` (the key itself when no table holds it).
pub fn tr(key: &str, lang: Lang) -> &str {
    find(key, lang).unwrap_or(key)
}

/// A command's refusal in `lang` (`text_errors`); one not in that table as it is.
pub fn said(why: &str, lang: Lang) -> String {
    if lang == Lang::En {
        return why.into();
    }
    for (k, en, _) in crate::text_errors::TEXTS {
        match en.strip_suffix("{t}") {
            None if *en == why => return tr(k, lang).into(),
            Some(head) => {
                if let Some(t) = why.strip_prefix(head) {
                    return tr(k, lang).replace("{t}", t);
                }
            }
            None => {}
        }
    }
    why.into()
}

/// Every key a catalogue can hold with its English: the tables', the commands' (their ids) and the bus settings'
/// (`setting.<key>`). What a new language's catalogue starts from.
pub fn template() -> std::collections::BTreeMap<String, String> {
    let mut m: std::collections::BTreeMap<String, String> = all().map(|&(k, en, _)| (k.into(), en.into())).collect();
    for c in crate::command::CATALOGUE {
        m.insert(c.id.into(), c.en.into());
    }
    for (k, en) in crate::protocols::setting_texts() {
        m.insert(format!("setting.{k}"), en.into());
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_unique_and_both_languages_given() {
        let mut seen = std::collections::BTreeSet::new();
        for (k, en, ja) in all() {
            assert!(seen.insert(*k), "{k} twice");
            assert!(!en.is_empty() && !ja.is_empty(), "{k}");
        }
        assert_eq!(tr("panel.wave", Lang::Ja), "波形");
        assert_eq!(tr("panel.wave", Lang::En), "Waveform");
        assert_eq!(tr("no.such", Lang::Ja), "no.such");
        assert_eq!(Lang::of_locale("ja_JP.UTF-8"), Lang::Ja);
    }

    #[test]
    fn a_refusal_is_said_in_the_language() {
        assert_eq!(said("no hits", Lang::Ja), "見つかった場所がありません");
        assert_eq!(said("no hits", Lang::En), "no hits");
        assert_eq!(said("not a value: 3x", Lang::Ja), "値として読めません: 3x");
        assert_eq!(said("PA1: no such line", Lang::Ja), "PA1: no such line");
    }

    #[test]
    fn languages_are_a_list() {
        // the environment's language, English for one not listed
        assert_eq!(Lang::of_locale("en-US"), Lang::En);
        assert_eq!(Lang::of_locale("JA"), Lang::Ja);
        assert_eq!(Lang::of_locale("de_DE.UTF-8"), Lang::En);
        assert_eq!(Lang::of_locale(""), Lang::En);
        assert_eq!(Lang::find("de"), None);
        assert_eq!(Lang::of_locales(&["de-DE", "ja", "en"]), Lang::Ja);
        assert_eq!(Lang::of_locales(&["de-DE", "fr"]), Lang::En);
        assert_eq!(Lang::of_locales::<&str>(&[]), Lang::En);
        // written as its code; as it was written before read too, an unknown one as English
        assert_eq!(serde_json::to_string(&Lang::Ja).unwrap(), "\"ja\"");
        for (text, l) in [
            ("\"ja\"", Lang::Ja),
            ("\"Ja\"", Lang::Ja),
            ("\"En\"", Lang::En),
            ("\"xx\"", Lang::En),
        ] {
            assert_eq!(serde_json::from_str::<Lang>(text).unwrap(), l, "{text}");
        }
        // the list: codes in lower case and once each, a name each, English first
        assert_eq!(LANGS[0].code, "en");
        let mut seen = std::collections::BTreeSet::new();
        for l in Lang::all() {
            assert!(seen.insert(l.code()) && l.code() == l.code().to_ascii_lowercase() && !l.name().is_empty());
            assert_eq!(Lang::find(l.code()), Some(l));
        }
    }

    /// Every catalogue reads and holds only keys there are (a key renamed leaves its old string behind, shown
    /// nowhere); what it does not hold is listed by `cargo test -p wireskein-view missing -- --nocapture`.
    #[test]
    fn catalogues_hold_only_known_keys() {
        let known = template();
        for l in LANGS {
            let Some(text) = l.catalogue else { continue };
            let m = read_catalogue(text).unwrap_or_else(|| panic!("lang/{}.json does not read", l.code));
            for k in m.keys() {
                assert!(known.contains_key(k), "lang/{}.json: {k} is no key", l.code);
            }
            let missing: Vec<&String> = known.keys().filter(|k| !m.contains_key(*k)).collect();
            println!("{}: {} of {} missing {:?}", l.code, missing.len(), known.len(), missing);
        }
        assert!(read_catalogue("{\"panel.wave\": \"Wellenform\"}").unwrap()["panel.wave"] == "Wellenform");
        assert!(read_catalogue("{\"panel.wave\": 1}").is_none() && read_catalogue("no").is_none());
        // the template a new language starts from: the tables, the commands, the bus settings
        assert_eq!(known["panel.wave"], "Waveform");
        assert!(known.contains_key("view.zoom_in") && known.keys().any(|k| k.starts_with("setting.")));
    }

    /// `cargo test -p wireskein-view template -- --ignored --nocapture` prints the template.
    #[test]
    #[ignore]
    fn print_template() {
        println!("{}", serde_json::to_string_pretty(&template()).unwrap());
    }
}
