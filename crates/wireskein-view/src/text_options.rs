//! The words of the devices' own settings (`driver::OptionCap`): a driver says them in English, and they are looked up
//! here by that, so a driver has no other language in it. One not here is shown as the driver says it.

use crate::text::Lang;
use std::borrow::Cow;

/// (the driver's words, Japanese). `{}` first: an input's name (`A range`, `CH1 range`).
const WORDS: &[(&str, &str)] = &[
    ("{} range", "{} のレンジ"),
    ("{} middle of the range", "{} のレンジの中央"),
    ("{} probe", "{} のプローブの倍率"),
    ("Input range", "入力のレンジ"),
    ("Middle of the range", "レンジの中央"),
    ("Probe", "プローブの倍率"),
    ("Coupling", "結合"),
    ("AC coupling", "AC 結合"),
    ("Bandwidth limit", "速い変化の制限"),
    ("20 MHz bandwidth limit", "20 MHz の制限"),
    ("Bits a value", "値のビット数"),
    ("Arm at once", "すぐにアーム"),
    ("Trigger timeout", "トリガーのタイムアウト"),
    ("Glitch filter", "グリッチフィルター"),
    ("Input hysteresis", "入力ヒステリシス"),
    ("UART link speeds", "UART リンクの速度"),
    ("Analog rate", "アナログのサンプリングレート"),
    ("Analog samples", "アナログのサンプル数"),
    ("Values a second", "1 秒あたりの値の数"),
    ("Current's rate", "電流のレート"),
    ("Buffer", "バッファー"),
    ("Feed the board", "ボードにかける電圧"),
    ("Leave the supply on", "終わっても電圧をかけたままにする"),
    ("Smooth range changes", "レンジの切り替わりをならす"),
    // (units)
    ("baud", "bps"),
    // what they are, under the pointer
    (
        "The volts the input takes to either side of 0; past them it is cut. With a 10x probe it is ten times as much at \
         the probe's tip.",
        "入力できる電圧（0 V から片側）。超えた分は切れます。10x のプローブでは、先端で 10 倍になります。",
    ),
    (
        "The volts the input takes to either side of 0; past them it is cut. Not every model has every one. With a 10x \
         probe it is ten times as much at the probe's tip.",
        "入力できる電圧（0 V から片側）。超えた分は切れます。使えるレンジは機種によります。10x のプローブでは、先端で 10 倍になります。",
    ),
    (
        "The voltage in the middle of the range, at the probe's tip: 1.65 V with a range of 2 V takes -0.35 to 3.65 V, a \
         3.3 V signal in finer steps than a range of 5 V. How far it goes depends on the range.",
        "レンジの中央にする電圧（プローブの先端での値）。レンジ 2 V で 1.65 V にすると -0.35 〜 3.65 V が入り、3.3 V の信号をレンジ 5 V より細かく取れます。動かせる幅はレンジによります。",
    ),
    (
        "What the probe on the input divides by, as its switch says (1x, 10x): the voltages are recorded as they are at \
         its tip.",
        "プローブのスイッチの位置（1x、10x）。電圧はプローブの先端での値で記録します。",
    ),
    (
        "dc: the voltage as it is; ac: without its steady part; dc50: as it is, into 50 ohms.",
        "dc: 電圧をそのまま取ります。ac: 変化する分だけを取ります。dc50: 50 オームの入力で、そのまま取ります。",
    ),
    (
        "dc: the voltage as it is; ac: without its steady part.",
        "dc: 電圧をそのまま取ります。ac: 変化する分だけを取ります。",
    ),
    (
        "The scope's own filter: what is faster than 20 MHz, most of it noise, is left out of the voltages.",
        "オシロスコープのフィルターで、20 MHz より速い変化（多くはノイズ）を電圧から除きます。",
    ),
    (
        "More bits: a finer voltage, at a lower rate and with fewer inputs at once.",
        "多いほど電圧が細かくなります。レートは下がり、同時に使える入力も減ります。",
    ),
    (
        "More bits: a finer voltage, at a lower rate; 15 takes two inputs, 16 one.",
        "多いほど電圧が細かくなり、レートは下がります。15 ビットは入力 2 つまで、16 ビットは 1 つです。",
    ),
    (
        "The full height of what the voltage lines take in, at the probe's tip. The device takes the nearest it has.",
        "入力できる電圧の幅（プローブの先端での値）。デバイスにある、いちばん近いものになります。",
    ),
    (
        "The voltage at the middle of the range: 2.5 V in a range of 10 V takes -2.5 to 7.5 V.",
        "レンジの中央の電圧。レンジ 10 V で 2.5 V なら、-2.5 〜 7.5 V が入ります。",
    ),
    (
        "How many times the probe divides the voltage: 10 for the probes that come with it.",
        "プローブが電圧を何分の 1 にするか。一緒に入っているプローブは 10 です。",
    ),
    (
        "Only what changes of a voltage is taken: its steady part is left out.",
        "電圧の変化する分だけを取り、一定の分は除きます。",
    ),
    (
        "The device's own filter against fast noise.",
        "速いノイズを除く、デバイスのフィルター。",
    ),
    (
        "How long the trigger is waited for before the capture fails.",
        "トリガーを待つ時間。過ぎると取り込みは失敗します。",
    ),
    (
        "The trigger must come within this long, else the capture fails.",
        "トリガーを待つ時間。過ぎると取り込みは失敗します。",
    ),
    (
        "How long the trigger (and each part) is waited for before the capture fails.",
        "トリガー（区切りごと）を待つ時間。過ぎると取り込みは失敗します。",
    ),
    (
        "How long the scope's own trigger is waited for before the capture fails.",
        "オシロスコープのトリガーを待つ時間。過ぎると取り込みは失敗します。",
    ),
    (
        "Look for the trigger at once (OEP's arm 0), not after the samples kept before it.",
        "トリガー前のサンプルがたまるのを待たずに、すぐにトリガーを探します（OEP の arm 0）。",
    ),
    (
        "Look for the trigger from the first sample, not after the pretrigger (fewer samples may come before it).",
        "トリガー前のサンプルがたまるのを待たずに、最初のサンプルからトリガーを探します（前の部分が短くなることがあります）。",
    ),
    (
        "Pulses shorter than this are filtered out on the probe's logic inputs (none: no filter).",
        "これより短いパルスを、プローブのロジック入力で除きます（指定なし: 除きません）。",
    ),
    (
        "Pulses shorter than this are taken out of the logic lines by Saleae's software (none: no filter).",
        "これより短いパルスを、Saleae のソフトがロジックの線から除きます（指定なし: 除きません）。",
    ),
    (
        "The logic inputs' hysteresis on or off (none: the probe's own).",
        "ロジック入力のヒステリシスのオンとオフ（指定なし: プローブの設定のまま）。",
    ),
    (
        "A probe on a UART link: the speeds its link is raised to for reading back (none: as the client remembers this \
         port and probe; an empty list: the boot speed).",
        "UART でつないだプローブを読み出すときに上げる速度（指定なし: 前に使えた速度。空: 起動したときの速度のまま）。",
    ),
    (
        "Samples a second of the analog lines (none: the logic rate, up to 1 MHz).",
        "アナログの線の 1 秒あたりのサンプル数（指定なし: ロジックと同じ。1 MHz まで）。",
    ),
    (
        "Samples a second of the analog lines (none: the logic rate).",
        "アナログの線の 1 秒あたりのサンプル数（指定なし: ロジックと同じ）。",
    ),
    (
        "How many analog samples (none: as long as the logic capture).",
        "アナログのサンプル数（指定なし: ロジックと同じ長さ）。",
    ),
    (
        "How finely the recording keeps when each reading came; the reading is held until the next.",
        "値が来た時刻を、どの細かさで残すか。値は、次の値が来るまで続くものとして記録します。",
    ),
    (
        "Values of the current a second, each the mean of its samples (none: all 100 000): fewer for a long recording.",
        "電流の 1 秒あたりの値の数。それぞれ、間のサンプルの平均です（指定なし: 100 000 個すべて）。長く取るときは減らします。",
    ),
    (
        "The memory Saleae's software may use for a capture (none: its own choice). A capture that fills it ends there; \
         one that runs until stopped loses its beginning.",
        "Saleae のソフトが取り込みに使えるメモリー（指定なし: ソフトが決めます）。いっぱいになると、取り込みはそこで終わります。止めるまで取る場合は、始めの部分が消えます。",
    ),
    (
        "The voltage the device feeds the board with (none: it feeds nothing and measures the current that flows from VIN \
         to VOUT). A voltage the board does not take can destroy it.",
        "デバイスからボードにかける電圧（指定なし: 何もかけず、VIN から VOUT に流れる電流を測ります）。ボードに合わない電圧をかけると、壊れることがあります。",
    ),
    (
        "Go on feeding the board after the capture (else its supply ends with it). A board fed from elsewhere always stays \
         on.",
        "取り込みが終わっても、ボードに電圧をかけ続けます（オフなら、取り込みと一緒に切れます）。ほかから電圧をかけているボードは、いつもオンのままです。",
    ),
    (
        "The three readings after a change of its measuring range, not settled yet, as an average that follows the current.",
        "測るレンジが切り替わった後の、まだ安定していない 3 つの値を、電流を追う平均にします。",
    ),
];

fn found(words: &str) -> Option<&'static str> {
    WORDS.iter().find(|w| w.0 == words).map(|w| w.1)
}

/// A driver's words for one of its settings (its label, its help, its unit), in `lang`.
pub fn option_words(words: &str, lang: Lang) -> Cow<'_, str> {
    if lang == Lang::En {
        return words.into();
    }
    if let Some(w) = found(words) {
        return w.into();
    }
    let of_input = words.split_once(' ');
    let input = of_input.and_then(|(id, rest)| Some((id, found(&format!("{{}} {rest}"))?)));
    input.map_or(words.into(), |(id, w)| w.replace("{}", id).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words a driver's source gives its settings: the literals of more than a word.
    fn said(source: &str, out: &mut Vec<String>) {
        for call in ["OptionCap::new(", "volts(", "choice("] {
            for (at, _) in source.match_indices(call) {
                let (mut deep, mut rest) = (1, source[at + call.len()..].chars());
                while deep > 0 {
                    match rest.next().expect("closed") {
                        '(' => deep += 1,
                        ')' => deep -= 1,
                        '"' => {
                            let mut s = String::new();
                            loop {
                                match rest.next().expect("closed") {
                                    '"' => break,
                                    '\\' => match rest.next() {
                                        // (goes on in the next line)
                                        Some('\n') => rest = rest.as_str().trim_start().chars(),
                                        c => s.extend(c),
                                    },
                                    c => s.push(c),
                                }
                            }
                            if s.contains(' ') {
                                out.push(s.replace("CH{}", "{}"));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    #[test]
    fn every_setting_a_driver_has_is_said_in_every_language() {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut dirs: Vec<_> = ["capture", "oep", "sources"]
            .map(|c| crates.join(format!("wireskein-{c}/src")))
            .into();
        let mut all = vec![];
        while let Some(d) = dirs.pop() {
            for f in std::fs::read_dir(d).unwrap().flatten().map(|f| f.path()) {
                if f.is_dir() {
                    dirs.push(f);
                } else if !f.to_string_lossy().contains("test") {
                    let s = std::fs::read_to_string(&f).unwrap();
                    if s.contains("OptionCap::new(") {
                        said(&s, &mut all);
                    }
                }
            }
        }
        assert!(all.len() > 40, "{}", all.len());
        let without: Vec<_> = all.iter().filter(|w| found(w).is_none()).collect();
        assert!(without.is_empty(), "no Japanese for {without:#?}");
    }

    #[test]
    fn an_inputs_setting_is_said_with_its_name() {
        assert_eq!(option_words("CH1 range", Lang::Ja), "CH1 のレンジ");
        assert_eq!(option_words("A middle of the range", Lang::Ja), "A のレンジの中央");
        assert_eq!(option_words("A range", Lang::En), "A range");
        assert_eq!(option_words("Something else", Lang::Ja), "Something else");
    }
}
