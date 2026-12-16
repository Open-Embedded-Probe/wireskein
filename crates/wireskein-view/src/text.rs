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
    (
        "notes.withdrawn",
        "Withdrawn (an undone note: notes are never removed)",
        "取り消したメモ（メモは消さない）",
    ),
    ("panel.capture", "Capture", "取り込み"),
    // list columns
    ("col.index", "#", "#"),
    ("field.a", "Register (A[3:2])", "レジスタ（A[3:2]）"),
    ("field.rnw", "R/W", "読み/書き"),
    ("field.apndp", "AP/DP", "AP/DP"),
    ("field.ack", "ACK", "ACK"),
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
    ("job.verify", "Verify the run", "run の確かめ"),
    ("job.compare", "Compare the recordings", "記録を比べる"),
    // the recording compared (a reference beside the main one)
    ("panel.compare", "Compare", "比べる"),
    ("ref.title", "Compared:", "比べる記録:"),
    (
        "ref.none",
        "No recording to compare is open",
        "比べる記録を開いていません",
    ),
    (
        "ref.hint",
        "Open a second recording to see its lines under these, on the same time: aligned by the files' alignment, the probe's clock or the wall clock when both have it, else by a marker in each or by hand",
        "2 つ目の記録を開くと、その線がこの下に同じ時刻で出ます。両方にあればファイルの合わせ込み・プローブの時計・壁時計で、なければそれぞれのマーカーか手で合わせます",
    ),
    ("ref.by_none", "not aligned", "合わせていない"),
    ("ref.by_file", "by the files' alignment", "ファイルの合わせ込みで"),
    ("ref.by_clock", "by the probe's clock", "プローブの時計で"),
    ("ref.by_wall", "by the wall clock", "壁時計で"),
    ("ref.by_markers", "by a marker in each", "それぞれのマーカーで"),
    ("ref.by_offset", "by hand", "手で"),
    ("ref.align", "Align", "合わせる"),
    ("ref.auto", "As both allow", "両方にあるもので"),
    ("ref.offset", "Its start on this time (s)", "この時刻での始まり（秒）"),
    ("ref.main_marker", "Marker here", "こちらのマーカー"),
    ("ref.ref_marker", "Its marker", "比べる記録のマーカー"),
    ("ref.nudge", "Move by", "ずらす"),
    (
        "ref.between",
        "Its lines between the cursors",
        "カーソルの間の比べる記録の線",
    ),
    ("ref.open", "Open…", "開く…"),
    ("ref.close", "Close", "閉じる"),
    // the differences of the two
    // the file open changed on its disk
    (
        "disk.changed",
        "The file changed on disk since it was read",
        "読んだ後にファイルがディスクで変わりました",
    ),
    ("disk.reload", "Reload", "読み直す"),
    ("disk.keep", "Keep this one", "このままにする"),
    ("disk.auto", "Read again when it changes", "変わったら読み直す"),
    (
        "disk.not_a_file",
        "The recording open is not a file on a disk",
        "開いている記録はディスクのファイルではありません",
    ),
    ("ref.diffs", "Differences", "違い"),
    (
        "ref.diff_hint",
        "Where a line here and the compared recording's line paired with it (by default the one of the same name) are at other levels for longer than the tolerance, after alignment",
        "合わせた後、こちらの線と組にした比べる記録の線（既定は同じ名前の線）のレベルが許す長さより長く違う所",
    ),
    ("ref.diff_tol", "Tolerance (s)", "許す長さ（秒）"),
    ("ref.diff_default", "Default", "既定"),
    (
        "ref.math_own",
        "Its own math lines (else the main recording's)",
        "自分の演算の線（でなければ主の記録の式）",
    ),
    ("ref.math_own_short", "Own math", "自分の演算"),
    ("ref.derived_own_short", "Own thresholds", "自分の閾値"),
    (
        "ref.derived_own",
        "Its own threshold lines (else the main recording's)",
        "自分の閾値の線（でなければ主の記録の閾値）",
    ),
    ("ref.diff_finding", "Looking for the differences", "違いを探しています"),
    ("ref.no_diffs", "No differences", "違いはありません"),
    (
        "ref.no_common",
        "No line paired: none of the same name in both, none paired by hand",
        "組にした線がありません（同じ名前の線がなく、手でも組にしていません）",
    ),
    (
        "ref.no_overlap",
        "The two do not overlap in time",
        "2 つの時刻が重なりません",
    ),
    ("ref.diffs_more", "more not looked for", "その先は探していません"),
    ("ref.no_more_diffs", "No more differences", "違いはもうありません"),
    ("ref.prev_diff", "◀ Previous", "◀ 前へ"),
    ("ref.pairs", "Lines compared", "比べる線"),
    (
        "ref.pairs_hint",
        "Each line here and the compared recording's line its differences are found against: by default the one of the same name",
        "こちらの各線と、違いを探す相手の比べる記録の線。既定は同じ名前の線",
    ),
    ("ref.pair_none", "(not compared)", "（比べない）"),
    ("ref.pair_by_name", "by name", "名前で"),
    ("ref.pairs_reset", "All by name", "すべて名前で"),
    ("ref.claims", "The compared recording's analysis", "比べる記録の解析"),
    (
        "ref.analysing",
        "Analysing the compared recording",
        "比べる記録を解析しています",
    ),
    ("ref.next_diff", "Next ▶", "次へ ▶"),
    ("web.ref_open", "Open a recording to compare", "比べる記録を開く"),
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
    ("range.cut", "cut", "切り出し"),
    (
        "msg.glitch_width",
        "Not a width for the glitch filter",
        "グリッチの除去の幅になりません",
    ),
    (
        "msg.analog_range",
        "Not a vertical scale (low..high, or the top)",
        "縦の範囲になりません（下..上、または上だけ）",
    ),
    ("ui.analog_range", "Vertical scale", "縦の範囲"),
    ("ui.analog_range_short", "auto", "自動"),
    (
        "ui.analog_range_hint",
        "The values at the lane's foot and top, in the line's unit (0..3.3; one value: from 0); empty: the data's least and most. On the lane: Alt and a drag moves it, Alt and the wheel scales it",
        "レーンの下端と上端の値、線の単位で（0..3.3。1 つなら 0 から）。空でデータの最小と最大。レーンの上で Alt を押してドラッグで動かし、Alt とホイールで拡大縮小",
    ),
    ("ui.analog_fit", "Fit", "合わせる"),
    (
        "ui.analog_fit_hint",
        "The vertical scale fitted to the data in view",
        "縦の範囲を表示しているデータに合わせる",
    ),
    ("ui.glitch", "Hide pulses under", "これより短いパルスを隠す"),
    ("ui.glitch_short", "glitch <", "グリッチ <"),
    (
        "ui.glitch_hint",
        "Display only: pulses shorter than this are not drawn (the data, measurements and decoding are unchanged); empty: off",
        "表示だけ: これより短いパルスを描かない（データ・測定・復号は変わらない）。空で切る",
    ),
    (
        "msg.no_cut",
        "Nothing to delete there: select a range or put a cursor inside the recording",
        "そこには消すものがありません。記録の中に範囲を選ぶかカーソルを置いてください",
    ),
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
    ("a11y.time_base", "Times from", "時刻の基準"),
    (
        "a11y.compare_path",
        "The path of the recording to compare",
        "比べる記録のパス",
    ),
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
    ("panel.verdicts", "Verdicts", "記録の合否"),
    // menus and layouts of panels
    ("menu.file", "File", "ファイル"),
    ("menu.view", "View", "表示"),
    ("menu.analysis", "Analysis", "解析"),
    ("menu.panels", "Panels", "パネル"),
    ("menu.help", "Help", "ヘルプ"),
    ("panel.decode", "Decode by hand", "手で解析"),
    ("panel.perf", "Frame times", "描画の速さ"),
    ("layout.standard", "Standard", "標準"),
    ("layout.list", "Results below", "一覧を下に"),
    ("layout.two", "Two waveforms", "波形を 2 つ"),
    ("ui.layouts", "Layouts", "並べ方"),
    ("ui.layout", "Layout", "並べ方"),
    ("ui.keep_layout", "Keep this layout", "今の並べ方を残す"),
    // opening and saving
    ("ui.open", "Open", "開く"),
    ("ui.save", "Save", "保存"),
    ("ui.browse", "Browse…", "参照…"),
    ("ui.cancel", "Cancel", "取り消す"),
    ("ui.recent", "Recent", "最近のもの"),
    ("ui.synth", "Made-up recording", "合成の記録"),
    (
        "ui.open_hint",
        "A recording (.wireskein, .sr, .vcd) or a test run (its folder or run.json); files can be dropped on the window",
        "記録（.wireskein・.sr・.vcd）か試験の run（フォルダか run.json）。窓にファイルを落としても開けます",
    ),
    ("ui.open_run", "Open a test run…", "試験の run を開く…"),
    ("ui.export", "Export", "書き出す"),
    ("ui.detach", "In a window of its own", "別の窓へ"),
    ("msg.saved", "Saved", "保存しました"),
    (
        "msg.no_range",
        "Select a range first (Shift+drag)",
        "先に範囲を選んでください（Shift+ドラッグ）",
    ),
    ("ui.commands", "Commands", "コマンド"),
    (
        "ui.palette_hint",
        "A command, in English or Japanese",
        "コマンドの名前（英語でも日本語でも）",
    ),
    // the waveform
    ("ui.linked", "Linked", "連動"),
    (
        "ui.linked_tip",
        "Follow the other linked views' time",
        "連動する他のビューと同じ時間を見る",
    ),
    ("ui.close_view", "Close this view", "このビューを閉じる"),
    (
        "ui.span_marker",
        "A marker over the selection",
        "選んだ範囲にマーカーを置く",
    ),
    // measure
    ("ui.pointer", "Under the pointer", "ポインタの所"),
    ("ui.line", "Line", "線"),
    ("ui.level", "Level", "水準"),
    ("ui.cursors", "Cursors", "カーソル"),
    (
        "ui.cursor_hint",
        "Keys 1 and 2 put cursor A and B at the pointer; drag them on the ruler",
        "1 と 2 のキーでポインタの所に A・B。目盛りの上でドラッグして動かす",
    ),
    ("ui.clear", "Clear", "消す"),
    ("ui.selection", "Selected range", "選んだ範囲"),
    // markers
    ("ui.add_marker", "Add a marker", "マーカーを置く"),
    ("ui.snap", "Snap to edges", "エッジに吸い付く"),
    ("ui.snap_now", "Snap to the nearest edge", "いちばん近いエッジへ"),
    ("ui.keep_markers", "Keep in the file", "ファイルに残す"),
    (
        "ui.keep_markers_tip",
        "Write the markers into the recording's markers/ (WireSkein files)",
        "マーカーを記録の markers/ に書く（WireSkein のファイル）",
    ),
    (
        "ui.marker_hint",
        "M puts a marker at the pointer; drag one on the ruler; t=0 measures time from it",
        "M でポインタの所に置く。目盛りの上でドラッグして動かす。t=0 でそこからの時刻",
    ),
    ("ui.jump", "Go to it", "そこへ"),
    ("ui.remove", "Remove", "消す"),
    ("ui.note", "Note", "メモ"),
    // channels
    ("ui.radix", "Values in", "値の表し方"),
    ("ui.radix_default", "As set", "既定"),
    ("ui.ann_layers", "Layers shown of each bus", "バスごとに出す層"),
    (
        "ui.channels_hint",
        "Drag a line's name on the waveform to move it; tick lines to group them or read them as a bus",
        "波形の線の名前をドラッグで並べ替え。線に印を付けてグループかバス（値の列）にする",
    ),
    ("ui.height", "Height", "高さ"),
    ("ui.shown", "Shown", "表示"),
    ("ui.picked", "Ticked", "印"),
    ("ui.make_group", "Group them", "グループにする"),
    ("ui.make_bus", "Read as a bus", "バスとして読む"),
    (
        "ui.make_bus_tip",
        "The ticked lines read together as a value (the first the most significant bit)",
        "印の線をまとめて値として読む（最初の線が最上位ビット）",
    ),
    ("ui.group", "Group", "グループ"),
    ("ui.bus", "Bus", "バス"),
    ("ui.folded", "Folded", "畳む"),
    // buses found
    ("ui.as_group", "Lines as a group", "線をグループに"),
    ("ui.on_wave", "On the waveform", "波形に出す"),
    ("ui.in_list", "In the list", "一覧に出す"),
    ("ui.analyze_again", "Analyze again", "解析し直す"),
    (
        "ui.manual_note",
        "Showing the buses decoded by hand (Decode by hand); Analyze again goes back to the automatic analysis",
        "手で足したバスを表示中（手で解析）。解析し直すと自動の解析に戻る",
    ),
    // search
    ("ui.hits", "hits", "件"),
    ("ui.next", "Next", "次"),
    ("ui.prev", "Previous", "前"),
    (
        "ui.search_help",
        "Words all to match: addr=0x50, addr>0x40, nack, error / エラー, 疑わしい, write / 書き込み, read / 読み出し, or text in an item. Enter searches",
        "すべての言葉に合う項目: addr=0x50、addr>0x40、nack、error / エラー、疑わしい、write / 書き込み、read / 読み出し、または項目の文字。Enter で検索",
    ),
    ("ui.filter", "Filter", "絞り込み"),
    ("ui.columns", "Columns", "列"),
    ("ui.rows", "rows", "行"),
    // jobs
    ("ui.no_jobs", "Nothing running", "動いている仕事はありません"),
    // the recording
    ("ui.file", "File", "ファイル"),
    ("ui.rate", "Sample rate", "サンプルの速さ"),
    ("ui.lines", "Lines (digital + analog)", "線（デジタル + アナログ）"),
    ("ui.changes", "Changes", "変化の数"),
    ("ui.length", "Length", "長さ"),
    (
        "ui.note_hint",
        "A note kept in the recording (notes/ are added, never rewritten)",
        "記録に残すメモ（notes/ は足すだけで書き換えない）",
    ),
    ("ui.add_note", "Add the note", "メモを足す"),
    // a test run
    (
        "ui.no_run",
        "No test run open. A run's results show here and its sections along the time axis",
        "試験の run を開いていません。開くと結果がここに、区間が時間軸に出ます",
    ),
    ("ui.close_run", "Close the run", "run を閉じる"),
    (
        "ui.run_verifying",
        "Verifying the run: its results and sections come when it is done",
        "run を確かめています。終わると結果と区間が出ます",
    ),
    ("ui.run_judged", "sections judged", "確かめた区間"),
    (
        "ui.run_failed",
        "The run could not be verified",
        "run を確かめられませんでした",
    ),
    ("ui.section", "Section", "区間"),
    ("ui.check", "Check", "確かめ"),
    ("ui.reason", "Why", "理由"),
    ("ui.ng_only", "NG only", "NG だけ"),
    (
        "ui.sort_hint",
        "Click: sort by this column; again: descending; again: in their order",
        "押す: この列で並べる。もう一度: 逆順。もう一度: 元の順",
    ),
    ("ui.analog_probe", "Probe", "プローブ"),
    (
        "ui.analog_probe_hint",
        "The probe's attenuation: the samples times this (10 for a ×10 probe; empty: 1), in the waveform, the measurements and CSV",
        "プローブの減衰比: サンプルにこれを掛ける（×10 のプローブなら 10、空なら 1）。波形・測定・CSV に効く",
    ),
    ("ui.analog_offset", "Offset", "オフセット"),
    (
        "ui.analog_offset_hint",
        "Added after the probe's factor, in the line's unit (empty: 0)",
        "プローブの比を掛けた後に足す。線の単位で（空なら 0）",
    ),
    (
        "msg.analog_probe",
        "A probe's attenuation is a number above 0",
        "プローブの減衰比は 0 より大きい数",
    ),
    ("msg.analog_offset", "An offset is a number", "オフセットは数"),
    ("ui.analog_unit", "Unit", "単位"),
    (
        "ui.analog_unit_hint",
        "The unit shown instead of the line's own (A for a current probe, with its factor; empty: its own), in the waveform, the measurements and CSV",
        "線の単位の代わりに見せる単位（電流プローブなら A。比と一緒に。空なら線のもの）。波形・測定・CSV に効く",
    ),
    (
        "msg.analog_unit",
        "A unit is up to 16 characters, without spaces or brackets",
        "単位は 16 文字まで、空白と括弧なしで",
    ),
    (
        "msg.levels",
        "Levels are LO..HI% (of the amplitude), LO..HI% view (of the scale shown) or LO..HI (values)",
        "レベルは LO..HI%（振幅の割合）、LO..HI% view（表示の縦の割合）か LO..HI（値）で",
    ),
    (
        "stats.levels_edit_hint",
        "This line's levels: 10..90% of the amplitude, 10..90% view of the scale shown, 0.2..0.8 values; empty: as every line",
        "この線のレベル: 振幅の 10..90%、表示の縦の 10..90% view、値の 0.2..0.8。空で全部の線と同じに",
    ),
    ("run.compare", "Beside the recording's verdicts", "記録の合否と比べる"),
    ("run.differ", "differ:", "違う:"),
    ("run.differ_only", "Only where they differ", "違うものだけ"),
    ("run.in_run", "This run", "この run"),
    ("run.in_recording", "The recording's", "記録の"),
    ("run.compare_show", "a click shows the section", "押すとその区間を表示"),
    ("ui.analysis_range", "Analyzed", "解析した範囲"),
    ("ui.analysis_whole", "all of the part", "区画の全体"),
    ("ui.threshold", "Threshold", "閾値"),
    (
        "ui.threshold_hint",
        "a digital line made from this one: 1.65, or 1.4..1.9 with hysteresis (empty: none). Analysis, the pattern search, the measurements and CSV read it",
        "この線から作るデジタルの線: 1.65、ヒステリシス付きは 1.4..1.9（空で無し）。解析・パターン検索・測定・CSV が読む",
    ),
    ("ui.derived_from", "made from", "元の線"),
    (
        "msg.threshold",
        "A threshold is a number, or LO..HI",
        "閾値は数か LO..HI で",
    ),
    ("ui.math", "Math line", "演算の線"),
    (
        "ui.math_hint",
        "an analog line made from others: A0 - A1, A0 * A1, A0 * 2 + 0.1 (+ - * /, brackets and abs(x), sqrt(x), integ(x), deriv(x), avg(x, W seconds), lowpass(x, F Hz), highpass(x, F Hz), median(x, W seconds); the lines by name, as shown: probe and offset applied; empty: none). The measurements, CSV and a threshold read it",
        "ほかのアナログの線から作る線: A0 - A1、A0 * A1、A0 * 2 + 0.1（+ - * /・括弧・abs(x)・sqrt(x)・integ(x) 積分・deriv(x) 微分・avg(x, W 秒) 移動平均・lowpass(x, F Hz) 低域・highpass(x, F Hz) 高域（一次）・median(x, W 秒) 移動中央値。線は名前で、表示の値: プローブとオフセット込み。空で無し）。測定・CSV・閾値が読む",
    ),
    ("ui.math_add", "Add", "足す"),
    ("ui.picked_up", "The picked lines up a place", "選んだ線を 1 つ上へ"),
    ("ui.callout_new", "Note", "注記"),
    ("ui.callouts", "Callouts", "注記"),
    (
        "ui.callouts_hint",
        "Boxes of text over the waves with an arrow to a time on a line, or to a range of it (a band): Shift+M or the waveform's menu puts one at the pointer, on the line under it, or over the selection; drag the box to move it, its lower right corner to make it larger, the arrow's tip to point it elsewhere; double-click the box to change its text there; ↗ adds an arrow to each line picked (Ctrl+click on the names); kept with the markers",
        "波形の上の、線の時刻（または範囲: 帯）を矢印で指す文字の箱: Shift+M か波形のメニューでポインタの所（その下の線）、または選んだ範囲に置く。箱をドラッグで動かし、右下の角のドラッグで大きさを変え、矢印の先をドラッグで指す所を変える。箱をダブルクリックでその場で文字を直す。↗ で選んだ線（名前の Ctrl+クリック）それぞれへ矢印を足す。マーカーと一緒に残る",
    ),
    (
        "ui.callout_arrows",
        "An arrow to each line picked too",
        "選んだ線それぞれへも矢印を",
    ),
    (
        "ui.callout_fit",
        "Its box as large as its text",
        "箱を文字の大きさに戻す",
    ),
    (
        "msg.callout_pick",
        "Pick the lines to point at (Ctrl+click on their names) that it does not point at yet",
        "まだ指していない線を選んでください（名前の Ctrl+クリック）",
    ),
    ("ui.callout_axis", "time axis", "時間軸"),
    ("ui.add_callout", "Add a callout", "注記を置く"),
    ("ui.callout_range", "Add one over the selection", "選んだ範囲に置く"),
    (
        "ui.callout_to_range",
        "Point it at the selection (a band)",
        "選んだ範囲を指す（帯）",
    ),
    (
        "ui.callout_to_tick",
        "Point it at one time again",
        "1 つの時刻を指すように戻す",
    ),
    ("ui.callout_color", "Its colour", "注記の色"),
    ("ui.callout_arrow_color", "This arrow's colour", "この矢印の色"),
    (
        "msg.autoset_none",
        "No line shown to set by",
        "合わせる線が出ていません",
    ),
    (
        "msg.autoset_no_period",
        "No period near the view's middle",
        "表示の真ん中の近くに周期がありません",
    ),
    (
        "ui.callout_arrow_color_off",
        "The callout's colour again",
        "注記の色に戻す",
    ),
    ("ui.callout_text", "A callout's text", "注記の文字"),
    (
        "ui.drag_row",
        "Drag to move the line (the picked lines go with a picked one)",
        "ドラッグで線を動かす（選んだ線なら選んだ線を全部）",
    ),
    ("ui.picked_down", "The picked lines down a place", "選んだ線を 1 つ下へ"),
    ("ui.math_name", "name", "名前"),
    ("msg.math", "The expression is not read", "式を読めない"),
    ("ui.csv_every", "CSV: a row every", "CSV: 行の間隔"),
    (
        "ui.csv_every_hint",
        "Save the lines as CSV writes a row at each such interval (rounded to whole ticks) with each line's level and value there; empty: a row where any line changes",
        "「線を CSV で保存」がこの間隔ごとに 1 行（刻みに丸める）、その時の各線のレベルと値を書く。空なら線が変わる所ごと",
    ),
    ("msg.csv_every", "A CSV row's interval", "CSV の行の間隔"),
    (
        "ui.verdicts_hint",
        "No test run open: the verdicts this recording keeps (wireskein verify --mark). A click shows the section",
        "試験の run は開いていません。この記録が持つ合否（wireskein verify --mark）です。押すとその区間を表示",
    ),
    // decode by hand
    (
        "ui.decode_hint",
        "Choose a protocol, a line for each role and its settings; the buses asked for are decoded together in place of the automatic analysis",
        "方式・役ごとの線・設定を選ぶ。足したバスはまとめて読まれ、自動の解析の代わりに出ます",
    ),
    ("ui.protocol", "Protocol", "方式"),
    ("ui.roles", "Roles", "役"),
    ("ui.add_decode", "Decode this bus", "このバスを読む"),
    ("ui.manual_buses", "Buses asked for", "足したバス"),
    (
        "ui.auto_analysis",
        "None: the automatic analysis is shown",
        "なし: 自動の解析を表示中",
    ),
    // keys
    (
        "ui.keys_hint",
        "Every command with its keys; Bind waits for the key to give it",
        "すべてのコマンドとキー。「割り当て」を押してからキーを押す",
    ),
    ("ui.command", "Command", "コマンド"),
    ("ui.key", "Keys", "キー"),
    ("ui.bind", "Bind", "割り当て"),
    ("ui.press_key", "Press the key for", "キーを押してください:"),
    ("ui.run", "Run it", "実行"),
    ("ui.default_keys", "Default keys", "既定のキーに戻す"),
    // capture
    ("cap.devices", "Devices", "機材"),
    ("ui.lanes", "Lanes", "行の高さ"),
    ("ui.lanes_fit", "Fit", "合わせる"),
    ("ui.capture_button", "● Capture", "● 取り込み"),
    ("cap.refresh", "List again", "一覧し直す"),
    ("cap.listing", "Looking for devices…", "機材を探しています…"),
    ("cap.none_found", "No device found", "機材が見つかりません"),
    ("cap.kind_failed", "could not look", "探せませんでした"),
    ("cap.source", "Source", "取り込み元"),
    (
        "cap.source_hint",
        "KIND:ADDRESS, e.g. demo:buses, demo:counter?lines=8&drop=3, sigrok:fx2lafw",
        "種類:アドレス。例: demo:buses、demo:counter?lines=8&drop=3、sigrok:fx2lafw",
    ),
    ("cap.open", "Open", "開く"),
    ("cap.sigrok_tools", "sigrok-cli programs", "sigrok-cli のプログラム"),
    (
        "cap.sigrok_none",
        "None: install sigrok-cli or add a fork by its path",
        "ありません。sigrok-cli を入れるか、フォークをパスで足してください",
    ),
    ("cap.sigrok_on_path", "on PATH", "PATH 上"),
    ("cap.sigrok_added", "added here", "ここで追加"),
    ("cap.sigrok_env", "WIRESKEIN_SIGROK_CLI", "WIRESKEIN_SIGROK_CLI"),
    ("cap.sigrok_remove", "Take it out", "外す"),
    ("cap.sigrok_path", "Program", "プログラム"),
    (
        "cap.sigrok_path_hint",
        "the full path of a sigrok-cli or a fork of it",
        "sigrok-cli かそのフォークのフルパス",
    ),
    ("cap.sigrok_name", "Name", "名前"),
    ("cap.sigrok_name_hint", "its file's name", "ファイル名"),
    ("cap.sigrok_add", "Add", "追加"),
    ("cap.sigrok_added_msg", "sigrok-cli added", "sigrok-cli を追加しました"),
    (
        "cap.sigrok_no_config",
        "No config is kept (--no-config): add one to the tools file or WIRESKEIN_SIGROK_CLI",
        "設定を保存しない起動です（--no-config）。ツールのファイルか WIRESKEIN_SIGROK_CLI で足してください",
    ),
    (
        "cap.sigrok_help",
        "A device found by one of them is listed above as sigrok:DRIVER?cli=NAME. The command lines and Python see \
         these too.",
        "見つかった機材は上の一覧に sigrok:ドライバ?cli=名前 で出ます。コマンドラインと Python でも同じものを使います。",
    ),
    (
        "cap.sigrok_auto",
        "the first with its driver",
        "ドライバを持つ最初のもの",
    ),
    ("cap.opening", "Opening the device…", "機材を開いています…"),
    ("cap.facts", "The device", "機材"),
    ("cap.hold", "Held by", "押さえ方"),
    (
        "cap.hold_none",
        "nothing (no other user)",
        "なし（ほかに使う人がいない）",
    ),
    ("cap.hold_lease", "a lease kept by the device", "機材が持つ lease"),
    ("cap.hold_lock", "a lock on the host", "host のロック"),
    ("cap.firmware", "Needs at each open", "開くたびに要るもの"),
    ("cap.lines", "Lines", "線"),
    ("cap.line_id", "Device's id", "機材の id"),
    ("cap.line_name", "Name", "名前"),
    ("cap.all", "All", "すべて"),
    ("cap.none", "None", "なし"),
    ("cap.rate", "Rate", "速さ"),
    ("cap.rate_max", "at most", "最大"),
    ("cap.length", "Length", "長さ"),
    ("cap.samples", "samples", "サンプル"),
    ("cap.seconds", "seconds", "秒"),
    ("cap.max_samples", "the memory keeps at most", "メモリに入るのは最大"),
    ("cap.mode", "Mode", "取り方"),
    ("cap.mode_oneshot", "One-shot", "1 回"),
    ("cap.mode_repeat", "Repeat (segments)", "繰り返し（区切って）"),
    ("cap.mode_stream", "Stream", "流し"),
    ("cap.mode_ring", "Ring (the last kept)", "輪（最後だけ残す）"),
    ("live.ring_kept", "Kept if stopped now →", "今止めたらここから残る →"),
    (
        "cap.ring_hint",
        "Streams until stopped, shown as it comes; only the last of this length is kept",
        "止めるまで流し、来るそばから見せる。最後のこの長さだけを残す",
    ),
    ("cap.segments", "Segments", "区切りの数"),
    ("cap.trigger", "Trigger", "トリガ"),
    ("cap.trigger_none", "none (at once)", "なし（すぐ取る）"),
    ("cap.pretrigger", "Before the trigger", "トリガの前"),
    ("cap.threshold", "Threshold", "閾値"),
    ("cap.threshold_device", "the device's own", "機材の既定"),
    ("cap.reductions", "Reduced lines", "間引く線"),
    ("cap.every", "every", "ごと"),
    ("cap.on_loss", "On a loss", "データ落ちのとき"),
    ("cap.on_loss_stop", "stop (keep what came)", "止める（取れた所は残す）"),
    ("cap.on_loss_continue", "go on to the end", "最後まで続ける"),
    ("cap.save_to", "Write to", "書き出し先"),
    (
        "cap.save_hint",
        "empty: kept in memory until saved",
        "空なら保存するまでメモリに置く",
    ),
    ("cap.start", "Start", "始める"),
    ("cap.stop", "Stop", "止める"),
    ("cap.force", "Trigger now", "今すぐトリガ"),
    (
        "cap.no_force",
        "No capture waiting for a trigger it can be given now (a software trigger, or a device that can)",
        "今すぐトリガをかけられる取り込みがありません（ソフトウェアのトリガか、できる機材のトリガで待っているもの）",
    ),
    ("cap.repeat", "Again as last time", "前回と同じに"),
    ("cap.state_queued", "Waiting", "待ち"),
    ("cap.state_running", "Capturing", "取り込み中"),
    ("cap.state_done", "Done", "終わり"),
    ("cap.state_failed", "Failed", "失敗"),
    ("cap.stopping", "stopping…", "止めています…"),
    ("cap.stage_taking", "taking", "取っている"),
    ("cap.stage_reading", "reading out", "読み出している"),
    ("cap.elapsed", "Elapsed", "経過"),
    ("cap.bytes", "Received", "受けた量"),
    ("cap.backlog", "Waiting to be written", "書き出し待ち"),
    ("cap.backlog_max", "most", "最大"),
    ("cap.losses", "Losses", "データ落ち"),
    (
        "cap.lost",
        "Data was lost: the capture is a failure (what came is kept)",
        "データが落ちました: 取り込みは失敗です（取れた所は残しています）",
    ),
    ("cap.saved_to", "Written to", "書き出した先"),
    (
        "cap.in_memory",
        "In memory (not saved yet)",
        "メモリの中（まだ保存していません）",
    ),
    ("cap.save_as", "Save as…", "名前を付けて保存…"),
    ("cap.presets", "Presets", "設定の保存"),
    ("cap.preset_save", "Keep the form as", "この設定を残す:"),
    ("cap.load", "Load", "読む"),
    ("cap.presets_export", "Export…", "ファイルに書き出す…"),
    ("cap.presets_import", "Import…", "ファイルから読み込む…"),
    (
        "cap.live_next",
        "The waveform grows as the device sends; the numbers above are what the device tells as it goes.",
        "波形は機材が送るそばから描きます。上の数字は機材が取り込み中に知らせるものです。",
    ),
    (
        "cap.native_only",
        "Capturing from a device needs the native app (no device's driver runs in a browser yet).",
        "機材からの取り込みにはネイティブのアプリが要ります（ブラウザで動く機材のドライバはまだありません）。",
    ),
    (
        "cap.no_kinds",
        "No kind of capture device is known here.",
        "取り込みの機材の種類がありません。",
    ),
    ("cap.open_first", "Open a device first", "先に機材を開いてください"),
    (
        "cap.no_lines",
        "Choose at least one line",
        "線を 1 本以上選んでください",
    ),
    (
        "cap.empty_name",
        "Every line taken needs a name",
        "取る線にはすべて名前が要ります",
    ),
    (
        "cap.same_name",
        "Two lines have the same name",
        "同じ名前の線があります",
    ),
    (
        "cap.trigger_volts",
        "A trigger on an analog line needs its volts",
        "アナログの線のトリガには電圧が要ります",
    ),
    ("cap.analog", "Analog lines", "アナログの線"),
    ("cap.volts", "at", "電圧"),
    ("cap.options", "The device's settings", "機材の設定"),
    ("cap.option_default", "default", "既定"),
    // the request's own settings a device may declare (`Caps::options`): their names in both languages; a device's
    // own settings keep the label it gives
    ("opt.arm_now", "Arm at once", "すぐ構える"),
    ("opt.timeout_s", "Trigger timeout", "トリガを待つ長さ"),
    ("opt.glitch_filter_ns", "Glitch filter", "グリッチの除去"),
    ("opt.input_hysteresis", "Input hysteresis", "入力のヒステリシス"),
    ("opt.fast", "UART link speeds", "UART のリンクの速さ"),
    ("opt.analog_rate_hz", "Analog rate", "アナログの速さ"),
    ("opt.analog_samples", "Analog samples", "アナログのサンプル数"),
    ("cap.no_rate", "Give a rate", "速さを決めてください"),
    ("cap.no_length", "Give a length", "長さを決めてください"),
    (
        "cap.trigger_off",
        "The trigger's line is not taken",
        "トリガの線を取っていません",
    ),
    (
        "cap.pretrigger_alone",
        "Samples before the trigger need a trigger",
        "トリガの前を取るにはトリガが要ります",
    ),
    (
        "cap.reduction_off",
        "A reduced line is not taken",
        "間引く線を取っていません",
    ),
    ("cap.running", "A capture is running", "取り込み中です"),
    ("cap.no_last", "No capture started yet", "まだ取り込んでいません"),
    ("cap.preset_name", "Give the preset a name", "名前を付けてください"),
    ("cap.no_preset", "No such preset", "その設定はありません"),
    ("cap.presets_bad", "Not a presets file", "設定のファイルではありません"),
    (
        "cap.save_memory_only",
        "Only a capture taken here (in memory) is saved this way",
        "この保存はここで取り込んだ（メモリの中の）記録だけです",
    ),
    ("cap.follow", "Follow the end", "終わりに付いていく"),
    (
        "cap.live_missed",
        "skipped while drawing (the drawing fell behind; the capture keeps everything)",
        "描くのが追い付かず飛ばした分（取り込みは全部残します）",
    ),
    // a recording not saved
    ("unsaved.title", "Not saved", "保存していません"),
    (
        "unsaved.capture",
        "This capture is held in memory only: it was never written to a file.",
        "この取り込みはメモリの中だけにあり、まだファイルに書いていません。",
    ),
    (
        "unsaved.markers",
        "Its markers were changed and not written back.",
        "マーカーを変えて、まだファイルに書き戻していません。",
    ),
    (
        "unsaved.ask",
        "Save it before it is let go?",
        "手放す前に保存しますか？",
    ),
    ("unsaved.save", "Save", "保存する"),
    ("unsaved.discard", "Discard", "保存しない"),
    (
        "unsaved.need_path",
        "Give a file to save the capture to",
        "保存先のファイルを決めてください",
    ),
    (
        "unsaved.captured",
        "A capture has ended: its recording opens in place of this one once you answer.",
        "取り込みが終わりました。答えると、この記録に代わって取り込みの記録を開きます。",
    ),
    (
        "unsaved.no_cancel",
        "A capture's recording waits to be opened: save or discard the one open",
        "取り込みの記録が開くのを待っています。開いている記録を保存するか、保存しないかを選んでください",
    ),
    (
        "unsaved.answer_first",
        "Answer the question about the recording open first",
        "先に開いている記録についての問いに答えてください",
    ),
    ("ui.font", "Japanese font", "日本語のフォント"),
    // radix
    ("radix.hex", "Hex", "16 進"),
    ("radix.dec", "Decimal", "10 進"),
    ("radix.bin", "Binary", "2 進"),
    ("radix.ascii", "ASCII", "ASCII"),
    // the web app (no disk: files come as bytes and leave as downloads)
    (
        "web.open_hint",
        "A recording (.wireskein, .sr, .vcd): choose it, or drop it on the window",
        "記録（.wireskein・.sr・.vcd）を選ぶか、窓に落としてください",
    ),
    ("web.drop", "Drop a recording to open it", "落とすと記録を開きます"),
    (
        "web.markers_kept",
        "In the browser the markers are kept by saving the recording with them (Ctrl+S): served by wireskein gui, \
         written back to its file; otherwise a download. A range saved as a recording takes its markers too",
        "ブラウザでは、マーカーを入れて記録を保存して残します（Ctrl+S）。wireskein gui から開いたときはそのファイルに書き戻し、\
         ほかはダウンロードです。範囲を記録として保存しても一緒に入ります",
    ),
    (
        "web.save_download",
        "Save downloads the recording with its markers written in.",
        "「保存する」で、マーカーを書き込んだ記録をダウンロードします。",
    ),
    (
        "web.save_in_place",
        "Save writes the recording back to its file, with its markers, notes and channel layout (wireskein gui).",
        "「保存する」で、マーカー・メモ・チャンネルの並びを入れて、記録を元のファイルに書き戻します（wireskein gui）。",
    ),
    ("web.saved", "Saved to", "保存しました:"),
    (
        "web.save_failed",
        "Could not write it back, so it was downloaded instead",
        "書き戻せなかったので、代わりにダウンロードしました",
    ),
    (
        "web.notes_kept",
        "A note goes into the recording and is kept by saving it (served by wireskein gui: back to its file; \
         otherwise a download); notes are added, never rewritten",
        "メモは記録に書き込み、記録を保存して残します（wireskein gui から開いたときは元のファイルへ、ほかはダウンロード）。\
         メモは足すだけで書き換えません",
    ),
    (
        "unsaved.notes",
        "Notes were added and not written back.",
        "メモを足して、まだファイルに書き戻していません。",
    ),
    // a save that would write over a file another tool changed (`Reason::Changed`)
    ("unsaved.changed_title", "The file changed", "ファイルが変わっています"),
    (
        "unsaved.changed",
        "The file was changed by something else after it was opened here (a note added, a capture written over it). \
         Nothing has been written yet.",
        "ここで開いた後に、ほかのものがファイルを変えています（メモの追加、取り込みの上書きなど）。まだ何も書いていません。",
    ),
    (
        "unsaved.changed_ask",
        "Overwrite it, losing that change, or keep this one elsewhere?",
        "その変更を消して上書きしますか、それともこちらを別に残しますか？",
    ),
    ("unsaved.overwrite", "Overwrite anyway", "それでも上書きする"),
    ("unsaved.save_download", "Save as a download", "ダウンロードで保存する"),
    ("unsaved.save_copy", "Save a copy", "コピーに保存する"),
    (
        "unsaved.save_copy_hint",
        "A copy of the file as it is now, with these markers written in; the file stays as the other tool wrote it",
        "今のファイルのコピーにこのマーカーを書き込みます。ファイルはほかのものが書いたままです",
    ),
    (
        "unsaved.changed_gone",
        "The file changed where it is and the recording from there is no longer open: it was downloaded instead",
        "元のファイルが変わっていて、その記録はもう開いていないので、代わりにダウンロードしました",
    ),
    (
        "web.capture_native",
        "Capturing from a device runs in the desktop app and the command line, not in the browser yet.",
        "機材からの取り込みはデスクトップのアプリとコマンドラインで行います（ブラウザではまだできません）。",
    ),
    (
        "web.webusb",
        "A device reached over WebUSB is for later.",
        "WebUSB で機材につなぐのは後の段です。",
    ),
    (
        "web.run_native",
        "A test run opens when the app is served by wireskein gui (wireskein gui RUN_DIR; it reads the run's \
         folder), or in the desktop app",
        "試験の run は、wireskein gui から開いたときに開けます（wireskein gui RUN_DIR。run のフォルダを読むため）。\
         デスクトップのアプリでも開けます",
    ),
    (
        "web.run_browse",
        "The recordings and runs served here",
        "ここで開ける記録と run の一覧",
    ),
];

/// The strings of the analysis steered (hints, definitions), its terminals and its export.
pub const TEXTS_ANALYSIS: &[(&str, &str, &str)] = &[
    ("hint.not", "≠ not", "≠ 違う"),
    ("hint.is", "= it is", "= これ"),
    ("hint.group", "⊂ one bus:", "⊂ 1 つのバス:"),
    ("ui.hints", "Hints", "ヒント"),
    (
        "ui.hints_none",
        "No hints: the reading is automatic",
        "ヒントなし（自動で読む）",
    ),
    (
        "ui.hints_waiting",
        "The hints wait while buses asked for by hand are decoded",
        "手で足したバスを読む間、ヒントは使いません",
    ),
    ("ui.clear_hints", "Clear the hints", "ヒントを消す"),
    ("ui.not_this", "Not this", "違う"),
    (
        "ui.not_this_tip",
        "Read the part again without this reading",
        "この読みを外して読み直す",
    ),
    ("ui.hint_is", "It is…", "これは…"),
    (
        "ui.hint_is_tip",
        "Say which protocol, lines and settings it is, then read again",
        "方式・線・設定を指定して読み直す",
    ),
    ("ui.one_bus", "One bus", "1 つのバス"),
    (
        "ui.one_bus_tip",
        "Its lines are one bus: read again with no reading across their edge",
        "この線は 1 つのバス: 外の線にまたがる読みを外して読み直す",
    ),
    (
        "ui.lines_one_bus",
        "Marked lines are one bus (hint)",
        "印の線を 1 つのバスとして読み直す",
    ),
    ("ui.hint_add", "Read again with this as a hint", "ヒントにして読み直す"),
    (
        "ui.hint_note",
        "A hint narrows what the automatic reading tries (of the settings it takes the baud rate); a decode by hand \
         reads the bus as given",
        "ヒントは自動の読みが試すものを絞ります（設定はボーレートだけ使います）。手で足す解析は指定どおりに読みます",
    ),
    ("panel.terminal", "Terminal", "端末"),
    ("ui.terminal", "Terminal", "端末"),
    (
        "term.none",
        "No characters read on a bus",
        "バスで読んだ文字がありません",
    ),
    ("term.auto", "As the bytes are", "バイトに合わせる"),
    ("term.text", "Text (lines)", "文字（行で）"),
    ("term.hex", "Hex (silences)", "16 進（間で）"),
    ("term.copy", "Copy", "写す"),
    ("term.copied", "Copied", "写しました"),
    ("term.lines", "lines", "行"),
    ("term.cut", "cut short", "途中まで"),
    ("job.export", "Export", "書き出し"),
    (
        "ui.export_analysis",
        "Export the analysis (JSON)",
        "解析を書き出す（JSON）",
    ),
    (
        "ui.save_annotations",
        "Keep as annotations in the file",
        "注釈としてファイルに残す",
    ),
    (
        "msg.annotations_saved",
        "The annotations are kept in the file (decode/annotations.json)",
        "注釈をファイルに残しました（decode/annotations.json）",
    ),
    ("panel.analysis_settings", "Analysis settings", "解析の設定"),
    ("ui.definitions", "Definitions directories", "定義のディレクトリ"),
    (
        "ui.definitions_hint",
        "The analysis here reads each directory's device packs (devices/), runs its protocol tables \
         (protocols/*.toml) and reads the marker lines on the UART buses with its marker dialects (markers/*.toml), \
         each table and dialect with what it did under it; analyzing again reads the directory again.",
        "ここでの解析は各ディレクトリのデバイスの定義（devices/）を読み、方式の表（protocols/*.toml）を回し、マーカーの\
         方言（markers/*.toml）で UART のバスのマーカーの行を読みます（表と方言ごとに結果を下に）。解析し直すとディレクトリを\
         読み直します。",
    ),
    ("ui.definitions_add", "Add a directory", "ディレクトリを足す"),
    ("ui.drafts", "Written here", "ここで書く"),
    (
        "ui.drafts_hint",
        "Write a definition here and apply it: it is put on the recording at once, as a definitions directory's file \
         at its place is (docs/extending.md): a device pack, a protocol table, or a marker dialect (its segments a layer \
         of the UART bus the marker lines are on). Tables, not code. Kept with the app's settings, for every recording.",
        "ここで定義を書いて当てると、すぐ今の記録に効きます（定義のディレクトリのその場所にファイルを置いたのと同じ、\
         docs/extending.ja.md）: デバイスの定義、方式の表、マーカーの方言（区間はマーカーの行のある UART のバスの層に）。\
         書けるのは表で、コードではありません。アプリの設定に残り、どの記録にも効きます。",
    ),
    ("ui.draft_path", "Place", "場所"),
    ("ui.draft_text", "Definition", "定義"),
    ("ui.draft_template", "Start from", "ひな形"),
    ("ui.draft_frame", "Protocol: frames", "方式: 枠"),
    (
        "ui.draft_lines",
        "Protocol: lines on a UART pair",
        "方式: UART の組の行",
    ),
    ("ui.draft_device", "Device pack", "デバイスの定義"),
    ("ui.draft_apply", "Apply", "当てる"),
    ("ui.draft_complete", "Complete (Ctrl+Space)", "補完（Ctrl+Space）"),
    ("ui.draft_edit", "Edit", "直す"),
    ("ui.draft_write", "Write into a directory…", "ディレクトリに書き出す…"),
    ("ui.draft_dialect", "Marker dialect", "マーカーの方言"),
    ("ui.segments", "segments", "区間"),
    ("ui.marker_lines", "marker lines", "マーカーの行"),
    (
        "ui.segments_other",
        "the marker lines here are another dialect's",
        "この記録のマーカーの行はほかの方言のもの",
    ),
    (
        "ui.segments_none",
        "no marker lines of it on this recording",
        "この記録にこの方言のマーカーの行は無い",
    ),
    (
        "ui.segment_problems",
        "problems in the segments (not closed, an end of another's)",
        "区間の問題（閉じていない、ほかの区間の終わり）",
    ),
    ("ui.marker_segments", "Marker segments", "マーカーの区間"),
    (
        "ui.marker_segments_hint",
        "The segments the marker lines of a UART mark (docs/markers.md): choose the line and the dialect of the marker \
         stream, or leave them to be found; analyse one segment (the buses found over all of the part, their items \
         those within it), or write the segments out as `wireskein segments --results --events` does. Not kept in \
         the recording.",
        "UART のマーカーの行で区切った区間（docs/markers.ja.md）: マーカーの流れの線と方言を選ぶか、自動で見つけます。\
         一つの区間を解析する（バスは区画の全体で見つけ、項目は区間の中のものだけ）か、区間を書き出します（\
         `wireskein segments --results --events` と同じ形）。記録には残しません。",
    ),
    ("ui.marker_line", "Line", "線"),
    ("ui.marker_dialect", "Dialect", "方言"),
    ("ui.marker_found", "Found", "自動"),
    (
        "ui.marker_none",
        "no marker stream on this recording",
        "この記録にマーカーの流れは無い",
    ),
    ("ui.segment_analyze", "Analyze", "解析"),
    ("ui.segment_whole", "Back to all of the part", "区間を外して全体を解析"),
    ("ui.segment_in_view", "Analysing the segment", "解析している区間"),
    ("ui.segments_export", "Write the segments out…", "区間を書き出す…"),
    (
        "ui.draft_waiting",
        "not analysed with it yet",
        "まだこれで解析していない",
    ),
    (
        "ui.draft_nothing",
        "on no bus of this recording",
        "この記録のどのバスにも当たらない",
    ),
    ("ui.draft_found", "found on", "見つかった所"),
    (
        "ui.draft_hidden",
        "below the score shown (0.3)",
        "出す点数（0.3）より下",
    ),
    ("ui.draft_raised", "bus's score", "バスの点数"),
    (
        "msg.drafts_written",
        "The definitions written here are written into the directory",
        "ここで書いた定義をディレクトリに書き出しました",
    ),
    ("ui.devices_read", "devices/ read", "devices/ を読む"),
    ("ui.no_devices", "no devices/", "devices/ なし"),
    (
        "web.definitions",
        "Choose a definitions directory, or device packs alone, from this computer: their device packs (devices/) are \
         read, their protocol tables (protocols/*.toml) and marker dialects (markers/*.toml) run here, as the desktop \
         app reads a directory, and kept in this browser for the next time.",
        "このコンピュータの定義のディレクトリか、デバイスの定義だけを選びます: デバイスの定義（devices/）を読み、方式の表\
         （protocols/*.toml）とマーカーの方言（markers/*.toml）を回し（デスクトップのアプリがディレクトリを読むのと同じ）、\
         次のためにこのブラウザに残します。",
    ),
    (
        "web.definitions_files",
        "Add device packs (.toml)",
        "デバイスの定義を足す（.toml）",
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
}

/// The string of `key` in `lang` (the key itself when no table holds it).
/// A result field's title in a list's head where its key is terse (`a`, `rnw`, `apndp`): None for the others,
/// shown by their keys.
pub fn field_title(key: &str, lang: Lang) -> Option<&'static str> {
    let k = format!("field.{key}");
    all().find(|(x, _, _)| *x == k).map(|&(_, en, ja)| match lang {
        Lang::En => en,
        Lang::Ja => ja,
    })
}

pub fn tr(key: &str, lang: Lang) -> &str {
    match all().find(|(k, _, _)| *k == key) {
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
        for (k, en, ja) in all() {
            assert!(seen.insert(*k), "{k} twice");
            assert!(!en.is_empty() && !ja.is_empty(), "{k}");
        }
        assert_eq!(tr("panel.wave", Lang::Ja), "波形");
        assert_eq!(tr("panel.wave", Lang::En), "Waveform");
        assert_eq!(tr("no.such", Lang::Ja), "no.such");
        assert_eq!(Lang::of_locale("ja_JP.UTF-8"), Lang::Ja);
    }
}
