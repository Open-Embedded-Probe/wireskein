//! Why a command was refused, in the user's language: the reasons this crate gives in English (`Err("no hits")`), each
//! with its key. `text::said` finds one by its English; one that is not here is shown as it is. "{t}" at the end stands
//! for what the user typed.

pub const TEXTS: &[(&str, &str, &str)] = &[
    (
        "err.no_recording_open",
        "no recording open",
        "開いている記録がありません",
    ),
    ("err.no_range_selected", "no range selected", "範囲が選択されていません"),
    ("err.an_empty_range", "an empty range", "範囲の長さが 0 です"),
    ("err.no_hits", "no hits", "見つかった場所がありません"),
    ("err.not_searched", "not searched", "まだ検索していません"),
    (
        "err.no_range_to_search",
        "no range to search",
        "検索する範囲がありません",
    ),
    (
        "err.the_pattern_asks_for_nothing",
        "the pattern asks for nothing",
        "パターンに条件がありません",
    ),
    ("err.no_more_edges", "no more edges", "この先にエッジはありません"),
    (
        "err.no_edge_to_snap_to",
        "no edge to snap to",
        "合わせられるエッジがありません",
    ),
    ("err.no_more_markers", "no more markers", "この先にマーカーはありません"),
    (
        "err.no_more_glitches",
        "no more glitches",
        "この先にグリッチはありません",
    ),
    ("err.no_more_errors", "no more errors", "この先にエラーはありません"),
    ("err.no_more_ng", "no more NG", "この先に NG はありません"),
    (
        "err.no_more_outliers",
        "no more outliers",
        "この先に外れた周期はありません",
    ),
    (
        "err.no_view_to_go_back_to",
        "no view to go back to",
        "戻る表示がありません",
    ),
    (
        "err.the_last_view_stays",
        "the last view stays",
        "最後のビューは閉じられません",
    ),
    ("err.no_analysis_yet", "no analysis yet", "解析結果がまだありません"),
    ("err.no_analysis", "no analysis", "解析結果がありません"),
    ("err.nothing_measured", "nothing measured", "測定した値がありません"),
    (
        "err.no_periods_choose_a_line",
        "no periods (choose a line)",
        "周期がありません（チャンネルを選んでください）",
    ),
    (
        "err.no_delays_choose_two_lines",
        "no delays (choose two lines)",
        "遅延がありません（チャンネルを 2 本選んでください）",
    ),
    (
        "err.nothing_found_on_the_bus",
        "nothing found on the bus",
        "このバスには何も見つかっていません",
    ),
    (
        "err.the_bus_has_no_items",
        "the bus has no items",
        "このバスには項目がありません",
    ),
    ("err.no_differences", "no differences", "差分がありません"),
    (
        "err.this_column_has_no_order",
        "this column has no order",
        "この列では並べ替えられません",
    ),
    (
        "err.a_limit_is_a_number",
        "a limit is a number",
        "上限・下限には数値を入れてください",
    ),
    (
        "err.the_minimum_is_above_the_maximum",
        "the minimum is above the maximum",
        "下限が上限より大きくなっています",
    ),
    (
        "err.two_different_levels",
        "two different levels",
        "2 つの異なるレベルを入れてください",
    ),
    (
        "err.levels_as_shares_are_0_to_1",
        "levels as shares are 0 to 1",
        "割合のレベルは 0 から 1 で入れてください",
    ),
    (
        "err.a_time_is_a_number_of_seconds",
        "a time is a number of seconds above 0",
        "時間には 0 より大きい秒数を入れてください",
    ),
    (
        "err.a_tolerance_of_0_s_or_more",
        "a tolerance of 0 s or more",
        "許容差には 0 秒以上を入れてください",
    ),
    (
        "err.a_width_is_a_number_of_seconds",
        "a width is a number of seconds",
        "幅には秒数を入れてください",
    ),
    (
        "err.an_offset_in_seconds",
        "an offset in seconds",
        "ずらす時間を秒で入れてください",
    ),
    (
        "err.an_item_needs_a_name",
        "an item needs a name",
        "名前を入れてください",
    ),
    (
        "err.a_preset_without_a_name",
        "a preset without a name",
        "プリセットに名前を付けてください",
    ),
    ("err.an_empty_note", "an empty note", "メモが空です"),
    (
        "err.markers_are_kept_in_a_wireskein_file",
        "markers are kept in a WireSkein file only",
        "マーカーは WireSkein ファイルにだけ保存できます",
    ),
    (
        "err.notes_are_kept_in_a_wireskein_file",
        "notes are kept in a WireSkein file only",
        "メモは WireSkein ファイルにだけ保存できます",
    ),
    (
        "err.annotations_are_kept_in_a_wireskein_file",
        "annotations are kept in a WireSkein file (save the recording as one first)",
        "注釈は WireSkein ファイルに保存します（先に WireSkein ファイルとして保存してください）",
    ),
    (
        "err.an_alignment_is_kept_in_a_wireskein",
        "an alignment is kept in a WireSkein file only (convert it to one)",
        "位置合わせは WireSkein ファイルにだけ保存できます（WireSkein ファイルに変換してください）",
    ),
    (
        "err.an_alignment_is_kept_in_a_file",
        "an alignment is kept in a file (save the recording first)",
        "位置合わせはファイルに保存します（先に記録を保存してください）",
    ),
    (
        "err.not_taken_on_the_same_probe_clock",
        "not taken on the same probe clock (boot_id)",
        "同じプローブのクロックで取り込まれていません（boot_id）",
    ),
    ("err.not_a_value", "not a value: {t}", "値として読めません: {t}"),
    (
        "err.not_a_value_or_a_range",
        "not a value or a range: {t}",
        "値か範囲として読めません: {t}",
    ),
];
