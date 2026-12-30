//! A wave panel's pointer as commands (the desktop app's `wave::input`, event by event): the wheel zooms about the
//! pointer (over the labels it scrolls the lanes), a drag pans with inertia after it, Shift+drag or a right drag
//! selects a range (the right one zooms to it), a drag on the overview moves the view, on the ruler it moves a
//! marker or a cursor, on a label it moves the row; a click on the overview centres there, on a run's section
//! shows it, on a group's head folds it, on an annotation selects it (a double click shows it); a right click asks
//! the frontend for its menu. Only what is being dragged, the inertia and the lanes' scroll are kept here.

use crate::paint::{Areas, PointerView};
use serde::Deserialize;
use wireskein_view::callouts::CalloutId;
use wireskein_view::command::{Command, Cursor, ViewId};
use wireskein_view::layout::{LaneKind, RowKey};
use wireskein_view::markers::MarkerId;
use wireskein_view::scene::{CalloutPart, CalloutShape};
use wireskein_view::{Session, Tick};

/// The pixels a marker or cursor is grabbed across.
const GRAB_PX: f32 = 5.0;
/// The pixels a press moves before it is a drag.
const DRAG_PX: f32 = 3.0;

/// A pointer event of a wave panel, in CSS pixels from its top left.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct PointerEvent {
    /// "move", "down", "up", "wheel", "leave", "dbl", "pinch" (two fingers on a touch screen: x and y their middle,
    /// `zoom` how much farther apart they are than at the last one, `dx` and `dy` how far their middle moved),
    /// "long" (one finger held still where it was pressed: as the right button there)
    pub k: String,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    /// 0 the main button, 2 the secondary
    #[serde(default)]
    pub b: u8,
    #[serde(default)]
    pub shift: bool,
    /// Alt held: a drag or the wheel on an analog lane scales it (`Command::ScaleAnalog`)
    #[serde(default)]
    pub alt: bool,
    /// Ctrl (or ⌘) held: a click on a channel's name picks it or lets it go (`Command::PickChannels`)
    #[serde(default)]
    pub ctrl: bool,
    /// the wheel's movement (pixels; positive: down / right)
    #[serde(default)]
    pub dx: f32,
    #[serde(default)]
    pub dy: f32,
    /// the event's time, ms
    #[serde(default)]
    pub t: f64,
    /// a pinch's zoom (above 1: the fingers apart, zoomed in; 0 or absent: none)
    #[serde(default)]
    pub zoom: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    Marker(MarkerId),
    Cursor(Cursor),
}

#[derive(Clone, Debug, PartialEq)]
enum Drag {
    Pan,
    Overview,
    Grab(Grab),
    /// from x of the plot; zoom to it when let go (a right drag)
    Select(f32, bool),
    Row(RowKey),
    /// an analog line's vertical scale (Alt): its name and its scale's height in pixels
    Analog(String, f32),
    /// a callout's box moved, or its arrow pointed elsewhere
    Callout(CalloutId, CalloutPart),
    /// another recording (`Session::other`) moved in time, by its header
    Compared(usize),
    Nothing,
}

/// What a wave panel keeps of its input.
#[derive(Clone, Debug, Default)]
pub struct WaveInput {
    pub areas: Option<Areas>,
    pub ptr: PointerView,
    /// pressed at, with which button and Shift
    press: Option<(f32, f32, u8, bool)>,
    /// Alt held when pressed
    press_alt: bool,
    /// the press held still long (a finger on a touch screen, "long"): a drag from it selects a range, lifted still
    /// it asks for the menu
    long: bool,
    drag: Option<Drag>,
    last: (f32, f32),
    /// inertia after a drag, pixels a second
    pub vel: f32,
    hist: Vec<(f64, f32)>,
    /// the pointer is over this panel's lanes (its Hover is the session's)
    hovering: bool,
    /// the callouts as last drawn (what the pointer takes)
    pub callouts: Vec<CalloutShape>,
}

/// What a pointer event asks of the frontend besides the commands.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Asked {
    /// the panel's menu at this point
    pub menu: Option<(f32, f32)>,
    /// the claim of the annotation band under it (its acts head the menu: "not this", ...)
    pub menu_claim: Option<usize>,
    /// where on the waveform it is (the tick and the line under it; None outside the plot): the menu's entries
    /// that mean "here" are made with it (`Session::wave_menu`)
    pub menu_at: Option<wireskein_view::wavemenu::At>,
    /// a callout's text to edit in place (a double click on its box): its id, its box in the panel's pixels and its
    /// text
    pub edit_callout: Option<(CalloutId, [f32; 4], String)>,
    /// the trigger's mark on a channel's label pressed: the channel's key, and where (the marks to choose from
    /// open there)
    pub trigger: Option<(String, f32, f32)>,
    /// what is under the pointer, in words, where a sign alone stands for it (a label's trigger mark, its eye)
    pub tip: Option<String>,
    /// the pointer is over a channel's name: a press chooses it and opens its card (the pointer shows it)
    pub press: bool,
    /// the pointer is over the compared recording's header, or drags it: it moves left and right
    pub across: bool,
}

fn row_key(s: &Session, k: &LaneKind) -> Option<RowKey> {
    let d = s.doc.as_ref()?;
    match k {
        LaneKind::Digital(i) => Some(RowKey::Channel(d.lines.get(*i)?.name.clone())),
        LaneKind::Analog(i) => Some(RowKey::Channel(d.analog.get(*i)?.name.clone())),
        LaneKind::Bus(id) => Some(RowKey::Bus(*id)),
        _ => None,
    }
}

fn grab_at(s: &Session, view: ViewId, x: f32) -> Option<Grab> {
    let vp = s.view_by(view)?.vp;
    for (k, c) in [Cursor::A, Cursor::B].into_iter().enumerate() {
        if let Some(t) = s.cursors[k]
            && (vp.x_of(t as f64) - x).abs() <= GRAB_PX
        {
            return Some(Grab::Cursor(c));
        }
    }
    s.doc
        .as_ref()?
        .markers
        .iter()
        .find(|m| (vp.x_of(m.t as f64) - x).abs() <= GRAB_PX)
        .map(|m| Grab::Marker(m.id))
}

impl WaveInput {
    /// The commands of an event on view `view`, to apply in turn, and what it asks of the frontend.
    pub fn event(&mut self, s: &Session, view: ViewId, ev: &PointerEvent) -> (Vec<Command>, Asked) {
        let mut asked = Asked::default();
        let Some(a) = self.areas else {
            return (vec![], asked);
        };
        let Some(vp) = s.view_by(view).map(|v| v.vp) else {
            return (vec![], asked);
        };
        let n = s.doc.as_ref().map(|d| d.n_ticks).unwrap_or(1);
        let (x, y) = (ev.x, ev.y);
        let mut cmds: Vec<Command> = vec![];
        let lane_y = |y: f32| y - a.lanes_top + self.ptr.scroll_y;
        // (which other recording's header is there: `Session::other`)
        let header_at = |y: f32| match s.lane_at(y)?.0.kind {
            LaneKind::RefHeader { of } => Some(of),
            _ => None,
        };
        let mm_t = |x: f32| s.overview_fit(a.plot_w()).t_of(x - a.plot_l).clamp(0.0, n as f64);
        match ev.k.as_str() {
            "leave" => {
                self.ptr.at = None;
                if self.hovering {
                    self.hovering = false;
                    cmds.push(Command::HoverEnd);
                }
            }
            "move" | "down" => {
                self.ptr.at = Some((x, y));
                if a.in_plot(x, y) {
                    let t = vp.t_of(x - a.plot_l);
                    // over the main recording's lanes or the compared one's (`HoverReference`)
                    let cmd = s.hover_at(t, lane_y(y));
                    let same = match &cmd {
                        Command::Hover { line, .. } => s.hover == Some((t, *line)) && s.hover_ref.is_none(),
                        Command::HoverReference { line, .. } => {
                            s.hover == Some((t, None)) && (s.hover_of, s.hover_ref) == (0, *line)
                        }
                        Command::HoverBeside { of, line, .. } => {
                            s.hover == Some((t, None)) && (s.hover_of, s.hover_ref) == (*of, *line)
                        }
                        _ => false,
                    };
                    if !same {
                        cmds.push(cmd);
                    }
                    self.hovering = true;
                } else if self.hovering {
                    self.hovering = false;
                    cmds.push(Command::HoverEnd);
                }
                if ev.k == "move" && x < a.plot_l && y >= a.lanes_top {
                    // a label's marks under the pointer, said (the core's words, as the desktop app's tips)
                    asked.tip = s.lane_at(lane_y(y)).and_then(|(l, _)| {
                        // a bus's row: its eye, the count of the rows hidden
                        match crate::paint::label_part(x, a.plot_l, l.height) {
                            crate::paint::LabelPart::Eye if s.row_eye(&l).is_some() => {
                                return s.row_eye(&l).map(|e| e.0);
                            }
                            crate::paint::LabelPart::Trigger if s.row_more(&l).is_some() => {
                                return s.row_more(&l).map(|m| m.1);
                            }
                            _ => {}
                        }
                        let key = crate::paint::channel_key(s, &l.kind)?;
                        let table = s.chan_table();
                        let mark = s.lane_marks(&table).into_iter().find(|m| m.key == *key)?;
                        match crate::paint::label_part(x, a.plot_l, l.height) {
                            crate::paint::LabelPart::Eye => Some(mark.hide),
                            crate::paint::LabelPart::Trigger => mark.trigger.map(|_| mark.said),
                            crate::paint::LabelPart::Name => None,
                        }
                    });
                    // a channel's name under the pointer: a press opens its settings
                    asked.press = s.lane_at(lane_y(y)).is_some_and(|(l, _)| {
                        crate::paint::channel_key(s, &l.kind).is_some()
                            && x >= 10.0 + crate::paint::GRIP_W
                            && crate::paint::label_part(x, a.plot_l, l.height) == crate::paint::LabelPart::Name
                    });
                }
                // the compared recording's header: dragged, it lines the two up
                if ev.k == "move" && self.drag.is_none() && header_at(lane_y(y)).is_some() && a.in_plot(x, y) {
                    (asked.tip, asked.across) = (Some(wireskein_view::text::tr("ref.drag", s.lang).to_string()), true);
                }
                asked.across |= matches!(self.drag, Some(Drag::Compared(_)));
                // the overview under the pointer: what it shows, said
                if ev.k == "move" && a.on_overview(x, y) && y < a.mm_b && self.drag.is_none() {
                    asked.tip = Some(s.overview_tip());
                }
                if ev.k == "down" {
                    if s.focus != view {
                        cmds.push(Command::FocusView(view));
                    }
                    self.press = Some((x, y, ev.b, ev.shift));
                    self.press_alt = ev.alt;
                    self.long = false;
                    self.drag = None;
                    self.vel = 0.0;
                    self.hist.clear();
                    self.last = (x, y);
                } else if let Some((px, py, b, shift)) = self.press {
                    if self.drag.is_none() && ((x - px).abs() > DRAG_PX || (y - py).abs() > DRAG_PX) {
                        // the drag starts where it was pressed
                        let analog = (self.press_alt && a.in_plot(px, py) && b == 0)
                            .then(|| s.analog_at(lane_y(py)))
                            .flatten();
                        let callout = (a.in_plot(px, py) && b == 0)
                            .then(|| wireskein_view::scene::callout_at(&self.callouts, px - a.plot_l, lane_y(py)))
                            .flatten();
                        let d = if self.long && a.in_plot(px, py) {
                            Drag::Select(px - a.plot_l, false)
                        } else if let Some((id, part)) = callout {
                            Drag::Callout(id, part)
                        } else if let Some((key, _, h)) = analog {
                            Drag::Analog(key, h)
                        } else if px < a.plot_l && py >= a.lanes_top {
                            s.lane_at(lane_y(py))
                                .and_then(|(lane, _)| row_key(s, &lane.kind))
                                .map(Drag::Row)
                                .unwrap_or(Drag::Nothing)
                        } else if py >= a.ruler_t && py < a.ruler_b && px >= a.plot_l {
                            grab_at(s, view, px - a.plot_l).map(Drag::Grab).unwrap_or(Drag::Nothing)
                        } else if a.on_overview(px, py) {
                            Drag::Overview
                        } else if a.in_plot(px, py) && (b == 2 || shift) {
                            Drag::Select(px - a.plot_l, b == 2)
                        } else if a.in_plot(px, py)
                            && b == 0
                            && let Some(of) = header_at(lane_y(py))
                        {
                            Drag::Compared(of)
                        } else if a.in_plot(px, py) && b == 0 {
                            Drag::Pan
                        } else {
                            Drag::Nothing
                        };
                        if let Drag::Select(x0, _) = d {
                            self.ptr.select_from = Some(x0);
                        }
                        self.drag = Some(d);
                    }
                    match &self.drag {
                        Some(Drag::Overview) => cmds.push(Command::CenterOn { t: mm_t(x) }),
                        Some(Drag::Grab(g)) => {
                            let t = vp.t_of(x - a.plot_l).round() as Tick;
                            cmds.push(match *g {
                                Grab::Marker(id) => Command::MoveMarker { id, t },
                                Grab::Cursor(which) => Command::SetCursor { which, t },
                            });
                        }
                        Some(Drag::Callout(id, CalloutPart::Box)) => {
                            let (ddx, ddy) = (x - self.last.0, y - self.last.1);
                            if (ddx, ddy) != (0.0, 0.0)
                                && let Some(c) = s.doc.as_ref().and_then(|d| d.callouts.get(*id))
                            {
                                cmds.push(Command::MoveCallout {
                                    id: *id,
                                    dx: c.dx + ddx,
                                    dy: c.dy + ddy,
                                });
                            }
                        }
                        Some(Drag::Callout(id, CalloutPart::Tip)) => {
                            if let Some(now) = self.callouts.iter().find(|c| c.id == *id)
                                && let Some(cs) = s.point_callout(view, now, (x - a.plot_l, lane_y(y)))
                            {
                                cmds.extend(cs);
                            }
                        }
                        Some(Drag::Callout(id, CalloutPart::More(k))) => {
                            if let Some(now) = self.callouts.iter().find(|c| c.id == *id)
                                && let Some(cs) = s.point_callout_arrow(view, now, *k, (x - a.plot_l, lane_y(y)))
                            {
                                cmds.extend(cs);
                            }
                        }
                        Some(Drag::Callout(id, CalloutPart::Corner)) => {
                            if let Some(now) = self.callouts.iter().find(|c| c.id == *id) {
                                cmds.extend(wireskein_view::scene::resize_callout(now, (x - a.plot_l, lane_y(y))));
                            }
                        }
                        Some(Drag::Analog(key, h)) => {
                            let d = y - self.last.1;
                            if d != 0.0 {
                                cmds.push(Command::ScaleAnalog {
                                    key: key.clone(),
                                    zoom: 1.0,
                                    at: 0.5,
                                    pan: (-d / h) as f64,
                                });
                            }
                        }
                        Some(Drag::Compared(of)) => {
                            let d = x - self.last.0;
                            if let (true, Some(doc)) = (d != 0.0, &s.doc) {
                                let seconds = (vp.t_of(d) - vp.t_of(0.0)) / doc.tick_hz;
                                cmds.push(match *of {
                                    0 => Command::ShiftReference { seconds },
                                    of => Command::ShiftBeside { of, seconds },
                                });
                            }
                        }
                        Some(Drag::Pan) => {
                            let d = x - self.last.0;
                            if d != 0.0 {
                                cmds.push(Command::Pan { px: -d });
                            }
                            self.hist.push((ev.t, d));
                            if self.hist.len() > 6 {
                                self.hist.remove(0);
                            }
                        }
                        _ => {}
                    }
                    self.last = (x, y);
                }
            }
            "up" => {
                let pressed = self.press.take();
                let long = std::mem::take(&mut self.long);
                match self.drag.take() {
                    Some(Drag::Select(x0, zoom)) => {
                        self.ptr.select_from = None;
                        let x1 = x - a.plot_l;
                        if (x1 - x0).abs() > DRAG_PX {
                            let (t0, t1) = (vp.t_of(x0.min(x1)).round() as Tick, vp.t_of(x0.max(x1)).round() as Tick);
                            // a drag's ends on a marker close by (`Session::snap_to_marker`)
                            cmds.push(Command::DragRange { t0, t1 });
                            if zoom {
                                cmds.push(Command::ZoomToRange);
                            }
                        }
                    }
                    Some(Drag::Row(k)) => {
                        // with the other picked lines when it is one (`Session::rows_dropped`)
                        cmds.extend(s.rows_dropped(&k, lane_y(y)));
                    }
                    Some(Drag::Pan) => {
                        // let go while moving: it keeps going (unless the pointer stood still a moment)
                        if self.hist.len() >= 2 && ev.t - self.hist.last().map(|h| h.0).unwrap_or(0.0) < 80.0 {
                            let (t0, _) = self.hist[0];
                            let t1 = self.hist.last().map(|h| h.0).unwrap_or(t0);
                            let sum: f32 = self.hist.iter().skip(1).map(|h| h.1).sum();
                            if t1 > t0 {
                                self.vel = -sum / ((t1 - t0) / 1e3) as f32;
                            }
                        }
                        self.hist.clear();
                    }
                    // a marker, a callout or an analog lane's scale let go: its moves one edit, the next drag another
                    Some(Drag::Grab(Grab::Marker(_)) | Drag::Callout(..) | Drag::Analog(..)) => {
                        cmds.push(Command::EndDrag)
                    }
                    Some(_) => {}
                    None => {
                        if let Some((_, _, b, _)) = pressed {
                            if b == 2 || long {
                                asked.menu = Some((x, y));
                                asked.menu_at = (y >= a.lanes_top)
                                    .then(|| s.place_at(view, x - a.plot_l, y - a.lanes_top + self.ptr.scroll_y))
                                    .flatten();
                                asked.menu_claim = (y >= a.lanes_top)
                                    .then(|| s.lane_at(y - a.lanes_top + self.ptr.scroll_y))
                                    .flatten()
                                    .and_then(|(lane, _)| match lane.kind {
                                        LaneKind::Ann { claim, .. } => Some(claim),
                                        _ => None,
                                    });
                            } else if b == 0 {
                                self.click(s, view, &a, x, y, false, (ev.ctrl, ev.shift), &mut cmds, &mut asked);
                            }
                        }
                    }
                }
            }
            "dbl" => {
                // a callout's box: its text edited in place
                let on = a
                    .in_plot(x, y)
                    .then(|| wireskein_view::scene::callout_at(&self.callouts, x - a.plot_l, lane_y(y)))
                    .flatten();
                match on {
                    Some((id, CalloutPart::Box)) => {
                        let c = self.callouts.iter().find(|c| c.id == id);
                        if let Some(c) = c {
                            let (ox, oy) = (a.plot_l, a.lanes_top - self.ptr.scroll_y);
                            let b = [c.bx[0] + ox, c.bx[1] + oy, c.bx[2] + ox, c.bx[3] + oy];
                            let text = s
                                .doc
                                .as_ref()
                                .and_then(|d| d.callouts.get(id))
                                .map(|c| c.text.clone())
                                .unwrap_or_default();
                            asked.edit_callout = Some((id, b, text));
                        }
                    }
                    _ => self.click(s, view, &a, x, y, true, (false, false), &mut cmds, &mut asked),
                }
            }
            "long" => {
                // one finger held still where it was pressed: as the right button there (a drag from it selects a
                // range, without zooming to it; lifted still, the menu); nothing once it moved or let go
                if self.press.is_some() && self.drag.is_none() {
                    self.long = true;
                    self.hist.clear();
                    self.vel = 0.0;
                }
            }
            "pinch" => {
                self.long = false;
                // two fingers: whatever one finger started is let go (no click, no selection, no inertia); the view
                // zoomed about their middle as they move apart or together, and moved with it
                self.press = None;
                self.drag = None;
                self.ptr.select_from = None;
                self.hist.clear();
                self.vel = 0.0;
                if ev.zoom.is_finite() && ev.zoom > 0.0 && ev.zoom != 1.0 {
                    let zx = if y < a.ruler_t { vp.width / 2.0 } else { x - a.plot_l };
                    cmds.push(Command::ZoomAt { x: zx, factor: ev.zoom });
                }
                if ev.dx != 0.0 {
                    cmds.push(Command::Pan { px: -ev.dx });
                }
                // their middle moved up or down: the lanes scrolled with it (the pinch zooms the time only)
                if ev.dy != 0.0 {
                    cmds.push(Command::ScrollLanes {
                        view,
                        dy: -ev.dy,
                        room: a.h - a.lanes_top,
                    });
                }
            }
            "wheel" => {
                let analog = (ev.alt && a.in_plot(x, y)).then(|| s.analog_at(lane_y(y))).flatten();
                if x < a.plot_l && y >= a.lanes_top {
                    if ev.dy != 0.0 {
                        cmds.push(Command::ScrollLanes {
                            view,
                            dy: ev.dy,
                            room: a.h - a.lanes_top,
                        });
                    }
                } else if let Some((key, at, _)) = analog {
                    // Alt and the wheel on an analog lane: its vertical scale about the value under the pointer
                    let wheel = ev.dy + ev.dx;
                    if wheel != 0.0 {
                        let zoom = (-(wheel as f64) * 0.002).exp();
                        cmds.push(Command::ScaleAnalog {
                            key,
                            zoom,
                            at,
                            pan: 0.0,
                        });
                    }
                } else {
                    let f = (-(ev.dy as f64) * 0.002).exp();
                    if f != 1.0 {
                        let zx = if y < a.ruler_t { vp.width / 2.0 } else { x - a.plot_l };
                        cmds.push(Command::ZoomAt { x: zx, factor: f });
                        self.vel = 0.0;
                    }
                    if ev.dx != 0.0 {
                        cmds.push(Command::Pan { px: ev.dx });
                    }
                }
            }
            _ => {}
        }
        (cmds, asked)
    }

    /// A click (or a double click) at (x, y).
    #[allow(clippy::too_many_arguments)]
    fn click(
        &self,
        s: &Session,
        view: ViewId,
        a: &Areas,
        x: f32,
        y: f32,
        double: bool,
        (ctrl, shift): (bool, bool),
        cmds: &mut Vec<Command>,
        asked: &mut Asked,
    ) {
        let Some(vp) = s.view_by(view).map(|v| v.vp) else {
            return;
        };
        let n = s.doc.as_ref().map(|d| d.n_ticks).unwrap_or(1);
        let lane_y = y - a.lanes_top + self.ptr.scroll_y;
        if a.on_overview(x, y) {
            let t = s.overview_fit(a.plot_w()).t_of(x - a.plot_l).clamp(0.0, n as f64);
            cmds.push(Command::CenterOn { t });
        } else if y >= a.sect_t && y < a.sect_b && x >= a.plot_l {
            let px = x - a.plot_l;
            let hit = s.run_sections().into_iter().find_map(|(i, sec)| {
                let (t0, t1) = sec.window.unwrap_or((0, n));
                (vp.x_of(t0 as f64) <= px && px <= vp.x_of(t1 as f64)).then_some(i)
            });
            if let Some(i) = hit {
                cmds.push(Command::ShowSection(i));
            }
        } else if y >= a.band_t && y < a.band_b && x >= a.plot_l {
            // a band of the tools' findings: what it stands for shown
            let px = x - a.plot_l;
            let row = ((y - a.band_t - 1.0) / crate::paint::BAND_ROW_H).floor();
            if let Some(b) = s
                .bands_in(&vp)
                .into_iter()
                .find(|b| b.kind.row() as f32 == row && px >= b.x0 - 2.0 && px <= b.x1 + 2.0)
            {
                cmds.push(b.command());
            }
        } else if x < a.plot_l && y >= a.lanes_top {
            let lane = s.lane_at(lane_y).map(|l| l.0);
            // a bus's row: its eye hides it; the "+N" of the bus's first row shows the hidden ones again
            if let Some(l) = lane.as_ref()
                && !double
            {
                let c = match crate::paint::label_part(x, a.plot_l, l.height) {
                    crate::paint::LabelPart::Eye => s.row_eye(l).map(|e| e.1),
                    crate::paint::LabelPart::Trigger => s.row_more(l).map(|m| m.2),
                    crate::paint::LabelPart::Name => None,
                };
                if let Some(c) = c {
                    cmds.push(c);
                    return;
                }
            }
            // a channel's marks at the right of its label: the eye hides the lane, the trigger's mark opens
            // the marks to choose from (where the device open has the line: `ChanTable::trigger_shown`)
            let part = lane.as_ref().and_then(|l| {
                let key = crate::paint::channel_key(s, &l.kind)?;
                Some((crate::paint::label_part(x, a.plot_l, l.height), key.clone()))
            });
            match part {
                Some((crate::paint::LabelPart::Eye, key)) if !double => {
                    // (a hidden channel's thin lane: its eye brings it back)
                    let thin = lane.as_ref().is_some_and(|l| l.thin);
                    cmds.push(Command::EditChannels {
                        keys: vec![key],
                        edit: wireskein_view::chantable::ChanEdit::Shown(thin),
                    });
                    return;
                }
                Some((crate::paint::LabelPart::Trigger, key)) => {
                    let table = s.chan_table();
                    if table.rows.iter().any(|r| r.key == key && table.trigger_shown(r)) {
                        if !double {
                            asked.trigger = Some((key, x, y));
                        }
                        return;
                    }
                }
                _ => {}
            }
            if let Some(RowKey::Channel(k)) = lane.as_ref().and_then(|l| row_key(s, &l.kind)) {
                // a channel's name pressed: chosen, and its card opened at the label (Ctrl: one more beside those
                // chosen, or let go; Shift: all from the one chosen last to this one) - the core's `label_press`
                if !double {
                    cmds.extend(s.label_press(&k, ctrl, shift));
                }
            } else if let Some(lane) = lane
                && let LaneKind::Group(id) = lane.kind
            {
                let collapsed = s.layout.groups.iter().any(|g| g.id == id && g.collapsed);
                cmds.push(Command::CollapseGroup {
                    id,
                    collapsed: !collapsed,
                });
            }
        } else if a.in_plot(x, y) {
            let t = vp.t_of(x - a.plot_l);
            // (the item as the lane is drawn: of an I2C bus's one row its word, START / STOP or transaction)
            if let Some((lane, _)) = s.lane_at(lane_y)
                && let Some(item) = s.ann_hit(&lane.kind, t as Tick, &vp)
                && let Some(l) = s.analysis().and_then(|an| an.layer(item.claim, item.layer))
            {
                let it = *l.track.item(item.row);
                cmds.push(Command::SelectItem { item, from: None });
                // (an event at an instant has no width to show)
                if double && !l.track.instant() {
                    let w = (it.e - it.s).max(1) as f64;
                    cmds.push(Command::ShowRange {
                        t0: it.s as f64 - w * 0.25,
                        t1: it.e as f64 + w * 0.25,
                    });
                }
            }
        }
    }

    /// The inertia's step over `dt` seconds (a pan while it lasts).
    pub fn coast(&mut self, dt: f32) -> Option<Command> {
        if self.vel == 0.0 || self.drag.is_some() {
            return None;
        }
        let dt = dt.clamp(0.0, 0.1);
        let px = self.vel * dt;
        self.vel *= (-dt * 4.0).exp();
        if self.vel.abs() < 20.0 {
            self.vel = 0.0;
        }
        Some(Command::Pan { px })
    }
}
