//! The card of the channels chosen (docs/design.md §6): everything that is set of a channel, in rows with a
//! caption each, opened at the channel's own lane label (a press on the label chooses the channel and opens it).
//! One channel or several (Ctrl or Shift and a press, rows ticked in the channels' table): the same rows, a change
//! going to all of them, "(differ)" said where their values differ.
//!
//! The rows are groups of the ribbon's kind ([`crate::ribbon::Group`]: items that are fields, drawn by what they
//! are from [`crate::fields::FieldModel`], and panels that open below), so a frontend draws the card with what
//! draws a band. Nothing is kept but whether the card is open (`Screen::card`, `ScreenCmd::Card`): the channels it
//! is about are the session's (`Session::chan_targets`), its values the channels' table's bulk row
//! (`Session::chan_bulk`), each change `Command::EditChannels`. All the channels at once are the channels' table
//! below (the card's foot opens it).

use crate::Session;
use crate::command::Command;
use crate::fields::{Act, Choice, FieldModel};
use crate::plan::fill;
use crate::ribbon::Entry::{F, P};
use crate::ribbon::PanelPlace::Below;
use crate::ribbon::{Bottom, Field, Group, ItemKind, Scope, ScreenCmd, Shape};
use crate::text::tr;
use serde::Serialize;

/// The card's rows: id, caption, items. In the order one sets a channel up: what it is called and looks like,
/// where it stands, what it is read as, how the next capture takes it, what is not drawn, an analog line's scale,
/// and what is measured on it.
const ROWS: &[Shape] = &[
    (
        "basic",
        "card.look",
        &[
            F(Field::Name, "detail.name"),
            F(Field::Color, "detail.colour"),
            F(Field::Shown, "ui.shown"),
        ],
    ),
    (
        "arrange",
        "card.place",
        &[
            F(Field::Height, "ui.height"),
            F(Field::Group, "ui.group"),
            F(Field::Order, "rb.order"),
        ],
    ),
    ("role", "rb.role", &[F(Field::Role, "")]),
    (
        "capture",
        "rb.next_capture",
        &[
            F(Field::Use, "ct.use"),
            F(Field::Threshold, "ct.threshold"),
            F(Field::TrigMark, "quick.trigger"),
        ],
    ),
    ("filter", "card.short", &[F(Field::Glitch, "ui.glitch")]),
    ("analog", "rb.analog", &[F(Field::Analog, "")]),
    (
        "tools",
        "card.measure",
        &[
            P("stats", "panel.stats", Below),
            P("periods", "panel.periods", Below),
            P("delays", "panel.delays", Below),
            P("pattern", "panel.pattern", Below),
        ],
    ),
];

/// The card as it stands.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ChanCard {
    /// the channels it is about, in the order they were chosen (the first one's lane is where the card stands)
    pub keys: Vec<String>,
    /// "D0", or "3 channels" for several
    pub title: String,
    /// its head (`Field::Target`): the names in their colours, what is said under them (a channel's role; for
    /// several, that a change goes to all), the channel before and after, what is chosen let go
    pub head: FieldModel,
    /// its rows, top to bottom
    pub rows: Vec<Group>,
    /// the model of every field of the rows
    pub fields: Vec<FieldModel>,
    /// its foot: the channels' table below, for all the channels at once
    pub table: Choice,
    /// what closes it, in words
    pub close: String,
}

impl Session {
    /// The card of the channels chosen, when it is open (`Screen::card`) and a channel is chosen.
    pub fn chan_card(&self) -> Option<ChanCard> {
        if !self.screen.card {
            return None;
        }
        let keys = self.chan_targets();
        if keys.is_empty() {
            return None;
        }
        let lang = self.lang;
        let t = |k: &'static str| tr(k, lang).to_string();
        let cx = self.card_cx();
        let analog = keys.iter().any(|k| self.layout.style(k).is_some_and(|c| c.analog));
        let mut rows = vec![];
        let mut fields: Vec<FieldModel> = vec![];
        for (id, caption, entries) in ROWS {
            if *id == "analog" && !analog {
                continue;
            }
            let items: Vec<_> = entries.iter().map(|e| self.item_of(e, Scope::Card)).collect();
            for it in &items {
                if let ItemKind::Field(f) = it.kind
                    && !fields.iter().any(|m| m.field == f)
                {
                    let mut m = self.field_model(f, &cx);
                    m.enabled &= it.enabled;
                    fields.push(m);
                }
            }
            rows.push(Group {
                id,
                caption: t(caption),
                value: String::new(),
                keep: 0,
                items,
            });
        }
        let title = match keys.len() {
            1 => self.layout.shown_name(&keys[0]).to_string(),
            n => fill(tr("rb.n_channels", lang), &[("n", n.to_string())]),
        };
        Some(ChanCard {
            title,
            head: self.field_model(Field::Target, &cx),
            rows,
            fields,
            table: Choice {
                label: t("card.table"),
                detail: String::new(),
                tip: t("card.table_tip"),
                on: false,
                enabled: true,
                act: Act::Cmds(vec![
                    Command::Screen(ScreenCmd::Card(false)),
                    Command::Screen(ScreenCmd::Bottom(Bottom::Channels)),
                ]),
            },
            close: t("rb.close"),
            keys,
        })
    }

    /// A press on a channel's lane label (its name): the channel chosen and its card opened; pressed again, let go
    /// and the card closed. `add` (Ctrl or ⌘
    /// held): the channel picked beside those chosen, or let go; `range` (Shift held): every channel from the one
    /// chosen last to this one, in the lanes' order. The card stays open while a channel is chosen. The commands
    /// to send.
    pub fn label_press(&self, key: &str, add: bool, range: bool) -> Vec<Command> {
        let now = self.chan_targets();
        let keys: Vec<String> = if range && !now.is_empty() {
            let order: Vec<String> = self.chan_table().rows.into_iter().map(|r| r.key).collect();
            let at = |k: &str| order.iter().position(|x| x == k);
            match (now.last().and_then(|k| at(k)), at(key)) {
                (Some(a), Some(b)) => {
                    let mut keys = now.clone();
                    let run: Vec<String> = if a <= b {
                        order[a..=b].to_vec()
                    } else {
                        order[b..=a].iter().rev().cloned().collect()
                    };
                    for k in run {
                        if !keys.contains(&k) {
                            keys.push(k);
                        }
                    }
                    keys
                }
                _ => vec![key.to_string()],
            }
        } else if add {
            let mut keys = now;
            match keys.iter().position(|k| k == key) {
                Some(i) => {
                    keys.remove(i);
                }
                None => keys.push(key.to_string()),
            }
            keys
        } else if now == [key] {
            // the one chosen pressed again: let go
            return vec![
                Command::PickChannels { keys: vec![] },
                Command::Choose(crate::detail::Subject::Recording),
                Command::Screen(ScreenCmd::Card(false)),
            ];
        } else {
            vec![key.to_string()]
        };
        // (the last one let go: nothing chosen, and no card)
        let open = !keys.is_empty();
        vec![Command::PickChannels { keys }, Command::Screen(ScreenCmd::Card(open))]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{CaptureCmd, Length};
    use crate::chantable::ChanEdit;
    use crate::fields::Act;

    fn recorded() -> Session {
        let mut s = Session::new();
        s.ask_unsaved = false;
        s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo_now::DemoNow)));
        s.apply(Command::Resize { width: 1000.0 }).unwrap();
        for c in [
            CaptureCmd::Demo,
            CaptureCmd::SetLength(Length::Seconds(0.05)),
            CaptureCmd::Start,
        ] {
            s.apply(Command::Capture(c)).unwrap();
            s.step_capture_tasks();
        }
        while s.step_jobs(1 << 12) {}
        s
    }

    fn press(s: &mut Session, key: &str, add: bool, range: bool) {
        for c in s.label_press(key, add, range) {
            s.apply(c).unwrap();
        }
    }

    #[test]
    fn a_label_pressed_chooses_the_channel_and_opens_its_card() {
        let mut s = recorded();
        assert!(s.chan_card().is_none(), "closed at first");
        press(&mut s, "D1", false, false);
        let c = s.chan_card().expect("open");
        assert_eq!((c.keys.clone(), c.title.as_str()), (vec!["D1".to_string()], "D1"));
        // every row has its caption, in the order one sets a channel up; a digital line has no analog row
        let ids: Vec<_> = c.rows.iter().map(|r| r.id).collect();
        assert_eq!(ids, ["basic", "arrange", "role", "capture", "filter", "tools"]);
        assert!(
            c.rows
                .iter()
                .all(|r| !r.caption.is_empty() && !r.caption.contains("card."))
        );
        // everything that is set of a channel is on it, each field with its model
        let fields: Vec<Field> = c.fields.iter().map(|m| m.field).collect();
        for f in [
            Field::Name,
            Field::Color,
            Field::Shown,
            Field::Height,
            Field::Group,
            Field::Order,
            Field::Role,
            Field::Use,
            Field::Threshold,
            Field::TrigMark,
            Field::Glitch,
        ] {
            assert!(fields.contains(&f), "{f:?}");
        }
        assert!(c.rows.iter().flat_map(|r| &r.items).all(|i| i.enabled));
        // what it measures opens below
        let tools = c.rows.iter().find(|r| r.id == "tools").unwrap();
        assert_eq!(tools.items.len(), 4);
        // its head: the name, the role found, the channel before and after
        assert_eq!(c.head.names[0].name, "D1");
        assert!(c.head.notes[0].contains("I2C"), "{:?}", c.head.notes);
        assert_eq!(c.head.actions.len(), 3);
        let Act::Cmds(next) = c.head.actions[1].act.clone() else {
            panic!()
        };
        for cmd in next {
            s.apply(cmd).unwrap();
        }
        assert_eq!(
            s.chan_card().unwrap().keys,
            ["D2"],
            "the card follows the channel after"
        );
        // an edit on the card is the channels' own
        s.apply(Command::EditChannels {
            keys: vec![],
            edit: ChanEdit::Name("SDA".into()),
        })
        .unwrap();
        assert_eq!(s.layout.shown_name("D2"), "SDA");
        assert_eq!(s.chan_card().unwrap().title, "SDA");
        // its foot: the card closed and the channels' table in front
        let Act::Cmds(foot) = s.chan_card().unwrap().table.act else {
            panic!()
        };
        for cmd in foot {
            s.apply(cmd).unwrap();
        }
        assert!(s.chan_card().is_none());
        assert_eq!(s.screen.bottom, Bottom::Channels);
        assert_eq!(s.chan_targets(), ["D2"], "the channel stays chosen");
    }

    #[test]
    fn several_channels_share_one_card() {
        let mut s = recorded();
        press(&mut s, "D3", false, false);
        // Ctrl: one more beside it
        press(&mut s, "D5", true, false);
        let c = s.chan_card().unwrap();
        assert_eq!(c.keys, ["D3", "D5"]);
        assert!(c.title.contains('2'), "{}", c.title);
        // a change goes to both
        s.apply(Command::EditChannels {
            keys: vec![],
            edit: ChanEdit::Height(44.0),
        })
        .unwrap();
        assert_eq!(s.chan_bulk().unwrap().height, Some(44.0));
        // where their values differ it is said, not shown as one's
        s.apply(Command::EditChannels {
            keys: vec!["D3".into()],
            edit: ChanEdit::Height(30.0),
        })
        .unwrap();
        let c = s.chan_card().unwrap();
        let h = c.fields.iter().find(|m| m.field == Field::Height).unwrap();
        assert_eq!(h.typed[0].value, None, "the heights differ");
        // several are named one at a time
        let n = c.fields.iter().find(|m| m.field == Field::Name).unwrap();
        assert!(n.typed.is_empty() && !n.notes.is_empty());
        // Shift: every channel from the one chosen last to this one, in the lanes' order
        press(&mut s, "D3", false, false);
        press(&mut s, "D6", false, true);
        assert_eq!(s.chan_card().unwrap().keys, ["D3", "D4", "D5", "D6"]);
        press(&mut s, "D1", false, true);
        assert_eq!(s.chan_targets(), ["D3", "D4", "D5", "D6", "D2", "D1"]);
        // Ctrl on one chosen lets it go; the last one let go closes the card
        press(&mut s, "D3", false, false);
        press(&mut s, "D3", true, false);
        assert!(s.chan_targets().is_empty());
        assert!(!s.screen.card && s.chan_card().is_none());
        // pressed again without Ctrl: let go too; one of several pressed is chosen alone first
        press(&mut s, "D3", false, false);
        press(&mut s, "D3", false, false);
        assert!(s.chan_targets().is_empty() && s.chan_card().is_none());
        press(&mut s, "D3", false, false);
        press(&mut s, "D5", true, false);
        press(&mut s, "D3", false, false);
        assert_eq!(s.chan_targets(), ["D3"]);
        press(&mut s, "D3", false, false);
        // rows ticked in the table: the same card once it is opened
        s.apply(Command::PickChannels {
            keys: vec!["D0".into(), "D7".into()],
        })
        .unwrap();
        assert!(s.chan_card().is_none(), "ticking a row does not open it");
        s.apply(Command::Screen(ScreenCmd::Card(true))).unwrap();
        assert_eq!(s.chan_card().unwrap().keys, ["D0", "D7"]);
    }

    #[test]
    fn the_card_is_in_every_language_and_as_json() {
        for lang in crate::Lang::all() {
            let mut s = recorded();
            s.lang = lang;
            press(&mut s, "D0", false, false);
            let c = s.chan_card().unwrap();
            for r in &c.rows {
                for i in &r.items {
                    assert!(matches!(i.kind, ItemKind::Field(_)) || !i.label.is_empty(), "{}", r.id);
                }
            }
            assert!(!c.table.label.is_empty() && !c.table.label.starts_with("card."));
        }
        let mut s = recorded();
        press(&mut s, "D0", false, false);
        let j = serde_json::to_value(s.chan_card().unwrap()).unwrap();
        assert_eq!(j["keys"][0], "D0");
        assert_eq!(j["rows"][0]["id"], "basic");
        assert_eq!(j["rows"][0]["items"][0]["kind"]["field"], "name");
        assert_eq!(j["head"]["field"], "target");
    }
}
