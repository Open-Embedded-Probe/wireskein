//! The strings of the waveform tools (the measurements table, every period, the pattern search, a time span typed,
//! the tabs) in English and Japanese, as [`crate::text::TEXTS`] holds the rest: `text::tr` looks in both.

/// (key, English, Japanese).
pub const TEXTS: &[(&str, &str, &str)] = &[
    // panels and jobs
    ("panel.stats", "Measurements", "測定の表"),
    ("panel.periods", "Every period", "全周期"),
    ("panel.spectrum", "Spectrum", "スペクトル"),
    ("panel.xy", "XY", "XY"),
    ("panel.persist", "Persistence", "残光"),
    ("panel.pattern", "Pattern search", "パターン検索"),
    ("job.measure", "Measurements", "測定の表"),
    ("job.periods", "Every period", "全周期"),
    ("job.pattern", "Pattern search", "パターン検索"),
    // what is measured over
    ("stats.scope", "Over", "範囲"),
    ("stats.scope_view", "The view", "表示中"),
    ("stats.scope_selection", "The selection", "選んだ範囲"),
    ("stats.scope_whole", "The whole part", "区画全体"),
    (
        "stats.no_range",
        "No range to measure (select one)",
        "測る範囲がありません（範囲を選んでください）",
    ),
    ("stats.range", "Range", "範囲"),
    ("stats.busy", "Measuring…", "測定中…"),
    ("stats.lines", "Lines", "線"),
    ("stats.all", "All", "すべて"),
    ("stats.none", "None", "なし"),
    ("stats.empty", "No line chosen", "線を選んでいません"),
    // what is measured
    ("stats.edges", "Edges", "エッジ"),
    ("stats.frequency", "Frequency", "周波数"),
    ("stats.high_share", "Time high", "High の割合"),
    ("stats.period", "Period", "周期"),
    ("stats.high", "High width", "High の幅"),
    ("stats.low", "Low width", "Low の幅"),
    ("stats.duty", "Duty", "デューティ"),
    ("stats.samples", "Samples", "サンプル数"),
    ("stats.min", "Min", "最小"),
    ("stats.max", "Max", "最大"),
    ("stats.mean", "Mean", "平均"),
    ("stats.sd", "σ", "σ"),
    ("stats.n", "n", "数"),
    ("stats.rms", "RMS", "RMS"),
    ("stats.pp", "Peak-to-peak", "p-p"),
    ("stats.levels", "Levels", "レベル"),
    ("stats.levels_own", "Levels (its own)", "レベル（この線だけ）"),
    ("stats.levels_every", "Every line", "全部の線"),
    ("stats.levels_of", "Levels of", "レベルを決める線"),
    ("stats.levels_drop", "As every line", "全部の線と同じに"),
    ("stats.rise", "Rise time", "立ち上がり時間"),
    ("stats.fall", "Fall time", "立ち下がり時間"),
    ("stats.lo", "Low level", "下のレベル"),
    ("stats.hi", "High level", "上のレベル"),
    ("stats.levels_share", "% of the range", "範囲の %"),
    ("stats.levels_view", "% of the scale shown", "表示の縦の %"),
    (
        "stats.levels_view_hint",
        "Shares of each analog line's vertical scale as its lane shows it (the range set, else its data's least and most), not of its range in the stretch measured",
        "各アナログの線の、レーンが見せている縦の範囲（決めた範囲、なければデータの最小と最大）の割合。測る範囲の中の最小・最大ではなく",
    ),
    ("stats.levels_abs", "Values", "値"),
    ("stats.set", "Set", "設定"),
    (
        "stats.analog_hint",
        "Analog: rise and fall timed between the two levels, the frequency counted at their middle",
        "アナログ: 立ち上がり・立ち下がりは 2 つのレベルの間、周波数はその中間で数えます",
    ),
    // the spectrum
    ("spectrum.line", "Line", "線"),
    ("spectrum.window", "Window", "窓"),
    ("spectrum.db", "dB", "dB"),
    ("spectrum.win_rect", "Rectangle (none)", "矩形（なし）"),
    ("spectrum.win_hann", "Hann", "ハン"),
    ("spectrum.win_hamming", "Hamming", "ハミング"),
    ("spectrum.win_blackman", "Blackman", "ブラックマン"),
    ("spectrum.win_flattop", "Flat top", "フラットトップ"),
    (
        "spectrum.none",
        "No analog line, or fewer than 2 of its samples in the range",
        "アナログの線が無いか、範囲のサンプルが 2 つより少ない",
    ),
    ("spectrum.samples", "Samples", "サンプル"),
    ("spectrum.bin", "Bin", "1 目盛り"),
    ("spectrum.peak", "Peak", "最大"),
    (
        "spectrum.truncated",
        "The range has more samples than are transformed: the first 1048576 taken",
        "範囲のサンプルが多すぎるので最初の 1048576 個だけ",
    ),
    (
        "spectrum.hint",
        "The amplitude of each frequency of the line's samples in the range (one-sided: a sine of amplitude A reads A; dB: 20 log10 of it in the line's unit, dBV for volts). The selection's, the view's while none is selected",
        "範囲の線のサンプルの周波数ごとの振幅（片側: 振幅 A の正弦波が A。dB は線の単位で 20 log10、ボルトなら dBV）。選んだ範囲、選んでいなければ表示中",
    ),
    ("spectrum.segments", "Pieces", "分割"),
    ("spectrum.max_hold", "Most of each bin", "最大の保持"),
    ("spectrum.hold", "Hold the most over time", "時間をまたいで最大を保持"),
    ("spectrum.hold_clear", "Clear what is held", "保持を消す"),
    ("spectrum.held", "Spectra held", "保持した数"),
    ("spectrum.fine", "Between bins", "ビンの間"),
    ("spectrum.marker_a", "Marker 1", "マーカー 1"),
    ("spectrum.marker_b", "Marker 2", "マーカー 2"),
    ("spectrum.at_peak", "At the peak", "最大へ"),
    ("spectrum.overlap", "Overlap by half", "半分重ねる"),
    ("spectrum.log_freq", "Log frequency", "周波数を対数で"),
    ("spectrum.phase", "Phase", "位相"),
    ("spectrum.peak_phase", "Phase at the peak", "最大の位相"),
    (
        "spectrum.phase_hint",
        "Phase: the first piece's, from the range's start (a cosine 0°, a sine -90°); not drawn where a bin is more than 60 dB below the peak",
        "位相: 最初の片の、範囲の始めからの位相（cos が 0°、sin が -90°）。最大より 60 dB を超えて低いビンは描かない",
    ),
    (
        "spectrum.marker_hint",
        "Click the spectrum to put marker 1, Shift+click (or right-click) marker 2; Pieces cuts the range into that many and puts their spectra together (the power's mean, or each bin's most)",
        "スペクトルをクリックでマーカー 1、Shift+クリック（または右クリック）でマーカー 2。分割は範囲をその数に切って、それぞれのスペクトルをまとめる（電力の平均、またはビンごとの最大）",
    ),
    // the XY panel
    ("xy.x", "X", "X"),
    ("xy.y", "Y", "Y"),
    ("xy.swap", "Swap X and Y", "X と Y を入れ替える"),
    (
        "xy.none",
        "Two analog lines with samples in the range are needed",
        "範囲にサンプルのあるアナログの線が 2 本要ります",
    ),
    ("xy.points", "Points", "点の数"),
    ("xy.of_samples", "of the samples", "サンプルのうち"),
    (
        "xy.hint",
        "One analog line against another over the range (the selection's, the view's while none is selected): each sample of X with the sample of Y nearest its time, as shown, joined in their order (at most 4096: every k-th sample past it)",
        "範囲のアナログの線どうし（選んだ範囲、選んでいなければ表示中）: X のサンプルごとに、時刻の一番近い Y のサンプル（表示の値）。時刻の順に結ぶ（4096 点まで。越えると k 個おき）",
    ),
    // the persistence panel
    ("persist.line", "Line", "線"),
    ("persist.periods", "Periods a sweep", "1 回に描く周期"),
    (
        "persist.none",
        "An analog line with two rising crossings in the range is needed",
        "範囲に立ち上がりが 2 つあるアナログの線が要ります",
    ),
    ("persist.sweeps", "Sweeps", "重ねた数"),
    ("persist.period", "Period", "周期"),
    (
        "persist.truncated",
        "The range has more than 1048576 samples: its first ones read",
        "範囲のサンプルが 1048576 を超えます: 始めの分だけ読みました",
    ),
    (
        "persist.hint",
        "An analog line's periods over each other, each rising crossing of the middle of its least and most at the middle, as a trigger would; brighter where it goes more often (a rare glitch faint)",
        "アナログの線の周期を重ねて描く。最小と最大の真ん中を立ち上がって越える所をそれぞれ真ん中に（トリガのように）。よく通る所ほど明るい（まれなグリッチは薄く）",
    ),
    // every period
    ("periods.line", "Line", "線"),
    (
        "periods.choose",
        "Choose a digital line",
        "デジタルの線を選んでください",
    ),
    ("periods.rows", "Cycles", "周期の数"),
    (
        "periods.truncated",
        "only the first rows are listed (the statistics count them all)",
        "表には最初の行だけ（統計はすべてを数えます）",
    ),
    ("periods.jitter", "Jitter σ", "ジッタ σ"),
    ("periods.pp", "Jitter p-p", "ジッタ p-p"),
    ("periods.hist", "Histogram", "ヒストグラム"),
    ("periods.bins", "Bins", "区間の数"),
    ("periods.outliers", "Outliers", "外れ値"),
    ("periods.below", "below", "より下"),
    ("periods.above", "above", "より上"),
    ("periods.next_outlier", "Next outlier", "次の外れ値"),
    ("periods.prev_outlier", "Previous outlier", "前の外れ値"),
    ("periods.start", "Start", "始まり"),
    ("periods.freq", "Frequency", "周波数"),
    ("periods.count", "Count", "数"),
    (
        "periods.hint",
        "A cycle: a rising edge to the next. Click a row to show it (the cursors on its edges). Outliers: past 3 σ",
        "1 周期は立ち上がりから次の立ち上がりまで。行をクリックで波形に（カーソルをその両端に）。外れ値は 3 σ の外",
    ),
    // the pattern search
    ("pattern.level", "Level", "レベル"),
    ("pattern.edge", "Edge", "エッジ"),
    ("pattern.rising", "Rising", "立ち上がり"),
    ("pattern.falling", "Falling", "立ち下がり"),
    ("pattern.either", "Either", "どちらでも"),
    ("pattern.width", "Width", "幅"),
    ("pattern.width_none", "No width condition", "幅の条件なし"),
    ("pattern.pulse_of", "Pulse of", "パルス"),
    ("pattern.gap", "Gap before the hit", "当たりの前の間隔"),
    ("pattern.period_of", "Period of", "周期"),
    ("pattern.idle", "No change for (dropout)", "変化がない間（途切れ）"),
    ("pattern.gt", "longer than", "より長い"),
    ("pattern.lt", "shorter than", "より短い"),
    ("pattern.between", "between", "の間"),
    ("pattern.search", "Search", "探す"),
    ("pattern.clear", "Clear", "消す"),
    ("pattern.hits", "hits", "件"),
    ("pattern.searching", "Searching…", "探し中…"),
    ("pattern.no_hits", "No hits", "当たりなし"),
    ("pattern.not_searched", "Not searched yet", "まだ探していません"),
    (
        "pattern.hint",
        "Per line: a level (0 / 1 / X: either) and an edge (↑ rising, ↓ falling, ↕ either). A hit is where the edges \
         asked for happen with the levels as asked; with levels alone, where they become so. Times as 1ms, 250ns",
        "線ごとにレベル（0 / 1 / X: どちらでも）とエッジ（↑ 立ち上がり、↓ 立ち下がり、↕ どちらでも）。当たりは、指定の\
         エッジが指定のレベルの中で起きた所。レベルだけなら、そのレベルになった所。時間は 1ms、250ns のように",
    ),
    // a time span typed
    ("time.span", "Span", "表示範囲"),
    (
        "time.span_hint",
        "1ms..2ms · 1ms+500us · 10us",
        "1ms..2ms · 1ms+500us · 10us",
    ),
    ("time.show", "Show", "表示"),
    (
        "msg.bad_width",
        "A width is more than 0",
        "幅は 0 より大きい値にしてください",
    ),
    ("msg.bad_time", "Not a time span", "時間の範囲になっていません"),
    (
        "msg.time_outside",
        "The span is outside the recording",
        "範囲が記録の外です",
    ),
    // tabs
    ("tab.new", "New tab", "新しいタブ"),
    ("tab.close", "Close the tab", "タブを閉じる"),
    ("tab.empty", "(no recording)", "（記録なし）"),
];

#[cfg(test)]
mod tests {
    #[test]
    fn keys_unique_across_both_tables() {
        let mut seen = std::collections::BTreeSet::new();
        for (k, en, ja) in crate::text::TEXTS.iter().chain(super::TEXTS) {
            assert!(seen.insert(*k), "{k} twice");
            assert!(!en.is_empty() && !ja.is_empty(), "{k}");
        }
        assert_eq!(crate::text::tr("panel.periods", crate::Lang::Ja), "全周期");
    }
}
