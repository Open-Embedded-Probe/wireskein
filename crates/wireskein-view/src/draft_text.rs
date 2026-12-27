//! The text of a definition written in the app (`crate::drafts`) as both apps' editors show it
//! (bench/notes/2026-11-25-gui-study.ja.md §18.148): its TOML coloured (`tokens`), and what may be written at the
//! cursor (`completions`: the keys of the table the cursor is in, the values a key takes, the sections), by the place
//! it is written for (`protocols/`, `devices/`, `markers/`: docs/protocols.md, the device packs' README,
//! docs/markers.md). Nothing here judges the text: `drafts::check` and the core do, on *Apply*.

use serde::Serialize;

/// What a piece of the text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenKind {
    Comment,
    /// a table's header (`[frame]`, `[[marker]]`)
    Header,
    Key,
    String,
    Number,
    Bool,
    /// `=`, `,`, brackets, braces, a dot between keys
    Punct,
    /// a bare word that is no value TOML has
    Error,
}

/// A piece of the text: bytes `start..end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Token {
    pub start: usize,
    pub end: usize,
    pub kind: TokenKind,
}

/// Where the scan ended: what may be written there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct State {
    /// the table the text is in (`frame`, `device`, `marker`; "" the top)
    section: String,
    /// open brackets and braces: (the bracket, the table inside it, the key before it)
    stack: Vec<(u8, String, String)>,
    expect_key: bool,
    /// the key whose value comes
    vkey: String,
    /// in a header not closed
    header: bool,
    /// in a comment
    comment: bool,
    /// in a string not closed: its quote
    string: Option<u8>,
    /// where the word or string being written starts
    word: usize,
}

impl State {
    /// The table a key here is in (the innermost inline table's, else the section's).
    fn table(&self) -> &str {
        self.stack
            .iter()
            .rev()
            .find(|(b, _, _)| *b == b'{')
            .map(|(_, t, _)| t.as_str())
            .unwrap_or(&self.section)
    }
}

fn bare(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'+' | b'.' | b':')
}

fn key_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')
}

fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        b.to_string()
    } else {
        format!("{a}.{b}")
    }
}

/// The text scanned up to `stop` (a byte at a char's start): its tokens and the state there.
fn scan(text: &str, stop: usize) -> (Vec<Token>, State) {
    let b = text.as_bytes();
    let n = stop.min(b.len());
    let mut out = vec![];
    let mut st = State {
        expect_key: true,
        ..Default::default()
    };
    let push = |out: &mut Vec<Token>, start: usize, end: usize, kind| out.push(Token { start, end, kind });
    let mut i = 0;
    while i < n {
        let c = b[i];
        st.word = i;
        match c {
            b' ' | b'\t' | b'\r' => i += 1,
            b'\n' => {
                i += 1;
                if st.stack.is_empty() {
                    st.expect_key = true;
                }
            }
            b'#' => {
                let e = text[i..n].find('\n').map_or(n, |k| i + k);
                push(&mut out, i, e, TokenKind::Comment);
                if e == n {
                    st.comment = true;
                }
                i = e;
            }
            b'"' | b'\'' => {
                let triple = b[i..].starts_with(if c == b'"' { b"\"\"\"" } else { b"'''" });
                let q = if triple { 3 } else { 1 };
                let mut j = i + q;
                let mut closed = false;
                while j < n {
                    if c == b'"' && b[j] == b'\\' {
                        j += 2;
                        continue;
                    }
                    if !triple && b[j] == b'\n' {
                        break;
                    }
                    if b[j..].starts_with(&b[i..i + q]) && j + q <= n {
                        j += q;
                        closed = true;
                        break;
                    }
                    j += 1;
                }
                let j = j.min(n);
                push(
                    &mut out,
                    i,
                    j,
                    if st.expect_key {
                        TokenKind::Key
                    } else {
                        TokenKind::String
                    },
                );
                if !closed && j == n {
                    st.string = Some(c);
                    st.word = i + q;
                } else if st.expect_key {
                    st.vkey = text[i + q..j.saturating_sub(q).max(i + q)].to_string();
                }
                i = j;
            }
            b'[' if st.stack.is_empty() && st.expect_key => {
                // a header to its closing bracket on this line
                let line_end = text[i..n].find('\n').map_or(n, |k| i + k);
                let close = text[i..line_end].find(']').map(|k| i + k);
                let e = match close {
                    Some(k) if b.get(k + 1) == Some(&b']') && b[i + 1] == b'[' => k + 2,
                    Some(k) => k + 1,
                    None => line_end,
                };
                push(&mut out, i, e, TokenKind::Header);
                let name = text[i..e].trim_matches(|x| x == '[' || x == ']').trim();
                st.section = name.to_string();
                if close.is_none() && line_end == n {
                    st.header = true;
                }
                st.expect_key = false;
                i = e;
            }
            b'[' | b'{' => {
                push(&mut out, i, i + 1, TokenKind::Punct);
                let inside = if c == b'{' {
                    join(st.table(), &st.vkey)
                } else {
                    st.table().to_string()
                };
                st.stack.push((c, inside, st.vkey.clone()));
                st.expect_key = c == b'{';
                i += 1;
            }
            b']' | b'}' => {
                push(&mut out, i, i + 1, TokenKind::Punct);
                if let Some((_, _, k)) = st.stack.pop() {
                    st.vkey = k;
                }
                st.expect_key = false;
                i += 1;
            }
            b',' => {
                push(&mut out, i, i + 1, TokenKind::Punct);
                st.expect_key = st.stack.last().is_some_and(|x| x.0 == b'{');
                i += 1;
            }
            b'=' => {
                push(&mut out, i, i + 1, TokenKind::Punct);
                st.expect_key = false;
                i += 1;
            }
            b'.' if st.expect_key => {
                push(&mut out, i, i + 1, TokenKind::Punct);
                i += 1;
            }
            _ if st.expect_key && key_char(c) => {
                let mut j = i;
                while j < n && key_char(b[j]) {
                    j += 1;
                }
                push(&mut out, i, j, TokenKind::Key);
                st.vkey = text[i..j].to_string();
                i = j;
            }
            _ if bare(c) => {
                let mut j = i;
                while j < n && bare(b[j]) {
                    j += 1;
                }
                let w = &text[i..j];
                let kind = if w == "true" || w == "false" {
                    TokenKind::Bool
                } else if w.starts_with(|x: char| x.is_ascii_digit() || x == '+' || x == '-')
                    || matches!(w.trim_start_matches(['+', '-']), "inf" | "nan")
                {
                    TokenKind::Number
                } else {
                    TokenKind::Error
                };
                push(&mut out, i, j, kind);
                i = j;
            }
            _ => {
                // a char of more than one byte or another: one char of no kind
                let l = text[i..].chars().next().map_or(1, |x| x.len_utf8());
                push(&mut out, i, i + l, TokenKind::Error);
                i += l;
            }
        }
    }
    if st.string.is_none() && !st.header && !st.comment {
        // the word being written: back over its chars
        let mut w = n;
        while w > 0 && bare(b[w - 1]) {
            w -= 1;
        }
        st.word = w;
    }
    (out, st)
}

/// The text's pieces, coloured by both apps' editors (bytes; what is not a piece is space).
pub fn tokens(text: &str) -> Vec<Token> {
    scan(text, text.len()).0
}

/// The text's pieces with their offsets as UTF-16 code units (a browser's text counts these), in one pass.
pub fn tokens_utf16(text: &str) -> Vec<Token> {
    let (mut b, mut u) = (0usize, 0usize);
    let mut to = |at: usize| {
        u += text[b..at].encode_utf16().count();
        b = at;
        u
    };
    tokens(text)
        .into_iter()
        .map(|t| {
            let start = to(t.start);
            let end = to(t.end);
            Token {
                start,
                end,
                kind: t.kind,
            }
        })
        .collect()
}

/// What a definition is, by its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Schema {
    Protocol,
    Device,
    Markers,
}

fn schema(path: &str) -> Option<Schema> {
    let p = crate::drafts::place(path.trim());
    if p.starts_with("protocols/") {
        Some(Schema::Protocol)
    } else if p.starts_with("devices/") {
        Some(Schema::Device)
    } else if p.starts_with("markers/") {
        Some(Schema::Markers)
    } else {
        None
    }
}

/// The sections a definition has: (name, an array of tables).
fn sections(s: Schema) -> &'static [(&'static str, bool)] {
    match s {
        Schema::Protocol => &[("frame", false), ("lines", false)],
        Schema::Device => &[
            ("device", false),
            ("identify", true),
            ("identify_read", true),
            ("register", true),
            ("command", true),
            ("value", true),
            ("clock", false),
            ("jedec_manufacturers", false),
        ],
        Schema::Markers => &[("dialect", false), ("marker", true)],
    }
}

/// The keys of a table (its path: a section, an inline table's key after it), each with what it means.
fn keys(s: Schema, table: &str) -> &'static [(&'static str, &'static str)] {
    match (s, table) {
        (Schema::Protocol, "") => &[
            ("format", "\"wireskein-protocol/1\""),
            ("name", "owner.name"),
            ("over", "the buses it rides on"),
        ],
        (Schema::Protocol, "frame") => &[
            ("fields", "the frame's fields in order"),
            ("show", "the message's keys"),
            ("text", "what the viewer draws"),
            ("sequence", "a value that counts up"),
        ],
        (Schema::Protocol, "frame.fields") => &[
            ("name", "its name"),
            ("size", "bytes, a field's name or \"rest\""),
            ("endian", "\"big\" or \"little\""),
            ("equals", "what it must be"),
            ("min", "the least it may be"),
            ("max", "the most it may be"),
            ("mask", "the bits shown"),
            ("of", "read from a field before it"),
            ("as", "\"hex\" or \"bool\""),
            ("check", "a check of the fields named"),
        ],
        (Schema::Protocol, "frame.fields.check") => &[
            ("kind", "a CRC, a sum or a xor"),
            ("over", "the fields checked"),
            ("width", "a CRC's bits"),
            ("poly", "a CRC's polynomial"),
            ("init", "the start value (or \"@id\", \"@addr\")"),
            ("refin", "bytes reflected in"),
            ("refout", "the result reflected"),
            ("xorout", "xored at the end"),
        ],
        (Schema::Protocol, "frame.sequence") => &[
            ("field", "the field that counts"),
            ("per", "a count per value of this"),
            ("modulo", "where it wraps"),
            ("note", "after a skipped one's text"),
        ],
        (Schema::Protocol, "lines") => &[
            ("command", "a command's pattern"),
            ("answer", "an answer's pattern"),
            ("event", "an event's pattern"),
            ("pair", "the group an answer shares"),
            ("words", "groups split into words"),
            ("warn", "an answer's values that warn"),
            ("answered", "a command's text once answered"),
        ],
        (Schema::Device, "") => &[("format", "\"wireskein-device/1\"")],
        (Schema::Device, "device") => &[
            ("name", "the device's name"),
            ("bus", "\"i2c\" or \"spi\""),
            ("kind", "\"register_map\" or \"command_table\""),
            ("addresses", "its I2C addresses"),
            ("pointer_bytes", "a register pointer's bytes"),
            ("register_bytes", "a register's bytes, 1 by default"),
            ("address_bytes", "an address's bytes"),
            ("command_bytes", "a command's bytes"),
            ("dummy_bytes", "bytes before the data"),
            ("crc", "a CRC of each word"),
            ("like", "a built-in definition whose tables it takes"),
            ("read_bit", "on SPI: the bit set in a reading"),
            ("write_bit", "on SPI: the bit set in a writing"),
            ("burst_bit", "on SPI: the bit that more bytes come"),
            ("shift", "on SPI: how far up a register's number is"),
            ("high", "on SPI: bits a register's number leaves out"),
            ("skip", "on SPI: bytes before the answer"),
        ],
        (Schema::Device, "device.crc") => &[
            ("poly", "its polynomial"),
            ("init", "its start value"),
            ("word", "the bytes it checks"),
        ],
        (Schema::Device, "identify") => &[
            ("register", "the register read"),
            ("value", "what it reads"),
            ("mask", "the bits compared"),
        ],
        (Schema::Device, "identify_read") => &[
            ("byte", "the read's first byte"),
            ("name", "what it is"),
            ("values", "the answers that identify"),
            ("at", "the answer's byte compared"),
        ],
        (Schema::Device, "register") => &[
            ("address", "its address"),
            ("name", "its name"),
            ("length", "its bytes"),
            ("bytes", "the bytes it comes with"),
            ("mask", "its bits"),
            ("own", "true: no other part has it"),
        ],
        (Schema::Device, "command") => &[
            ("code", "its code"),
            ("name", "its name"),
            ("mask", "the bits of the code"),
            ("arg", "the other bits' name"),
            ("args", "the bytes after the code"),
            ("response", "the answer's bytes"),
            ("length", "its bytes"),
            ("most", "its bytes, at most"),
            ("address_bytes", "an address's bytes"),
            ("address_names", "the tables that name its addresses"),
            ("dummy_bytes", "bytes before the data"),
            ("names", "the tables that name the other bits"),
            ("answers", "true: it carries the answer's bytes"),
            ("says", "words shown for its name"),
            ("bits", "a status byte's bits in words"),
            ("own", "true: no other part has it"),
        ],
        (Schema::Device, "value") => &[
            ("name", "what it is"),
            ("of", "the commands or registers it is in"),
            ("at", "its first byte in the answer"),
            ("type", "how it is written, \"u16\" by default"),
            ("scale", "multiplied by this"),
            ("per", "then divided by this"),
            ("offset", "then this added"),
            ("unit", "its unit"),
            ("digits", "the digits after its point"),
        ],
        (Schema::Device, "clock") => &[
            ("first", "the register its time begins at"),
            ("order", "its registers in order: second, minute, ..."),
        ],
        (Schema::Markers, "") => &[("format", "\"wireskein-marker-dialect/1\"")],
        (Schema::Markers, "dialect") => &[
            ("name", "owner.name"),
            ("levels", "the levels, outermost first"),
            ("kind", "\"heading\": levels by a prefix's count"),
            ("prefix", "a heading's prefix"),
        ],
        (Schema::Markers, "marker") => &[
            ("pattern", "a line's pattern"),
            ("action", "what the line does"),
            ("level", "the level it opens or closes"),
            ("key", "an attribute's key"),
        ],
        _ => &[],
    }
}

/// The values a key takes, where there are few (as written in a string).
fn values(s: Schema, table: &str, key: &str) -> &'static [&'static str] {
    match (s, table, key) {
        (Schema::Protocol, "", "format") => &["wireskein-protocol/1"],
        (Schema::Device, "", "format") => &["wireskein-device/1"],
        (Schema::Markers, "", "format") => &["wireskein-marker-dialect/1"],
        (Schema::Protocol, "", "over") => &crate::drafts::OVER,
        (Schema::Protocol, "frame.fields.check", "kind") => &[
            "crc8",
            "crc8_maxim",
            "crc8_sae_j1850",
            "crc16_modbus",
            "crc16_ccitt_false",
            "crc16_xmodem",
            "crc16_kermit",
            "crc32",
            "crc",
            "sum8",
            "sum16",
            "xor8",
        ],
        (Schema::Protocol, "frame.fields", "as") => &["hex", "bool"],
        (Schema::Protocol, "frame.fields", "endian") => &["big", "little"],
        (Schema::Protocol, "frame.fields", "size") => &["rest"],
        (Schema::Protocol, "frame.fields.check", "init") | (Schema::Protocol, "frame.sequence", "per") => {
            &["@id", "@addr"]
        }
        (Schema::Device, "device", "bus") => &["i2c", "spi"],
        (Schema::Device, "device", "kind") => &["register_map", "command_table"],
        (Schema::Device, "value", "type") => &["u8", "s8", "u16", "s16", "u16le", "s16le", "u20", "u20low"],
        (Schema::Markers, "dialect", "kind") => &["heading"],
        (Schema::Markers, "marker", "action") => &["begin", "end", "point", "attr", "heading"],
        _ => &[],
    }
}

/// What may be written at the cursor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Completion {
    /// as listed
    pub label: String,
    /// what replaces the text from `Completions::from` to the cursor
    pub insert: String,
    /// what it is (English: the TOML's own words)
    pub detail: String,
}

/// The completions at a cursor: the text from `from` (bytes) to the cursor is replaced by the one chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Completions {
    pub from: usize,
    pub items: Vec<Completion>,
}

/// What may be written at byte `cursor` of a definition for place `path`, those starting with what is written there
/// already: a section in a header, a key of the table the cursor is in, a value of the key before it (quoted unless in
/// a string). Nothing for a place that is no definition's, in a comment, or where nothing is known.
pub fn completions(path: &str, text: &str, cursor: usize) -> Completions {
    let mut cursor = cursor.min(text.len());
    while !text.is_char_boundary(cursor) {
        cursor -= 1;
    }
    let Some(s) = schema(path) else {
        return Completions::default();
    };
    let (_, st) = scan(text, cursor);
    if st.comment {
        return Completions {
            from: cursor,
            items: vec![],
        };
    }
    let from = st.word.min(cursor);
    let typed = &text[from..cursor];
    let mut items: Vec<Completion> = vec![];
    if st.header {
        let from = text[..cursor].rfind('[').map_or(cursor, |k| k + 1);
        let typed = text[from..cursor].trim();
        let double = text[..from].ends_with("[[");
        for (name, array) in sections(s) {
            if name.starts_with(typed) && *array == double {
                items.push(Completion {
                    label: if *array {
                        format!("[[{name}]]")
                    } else {
                        format!("[{name}]")
                    },
                    insert: format!("{name}]{}", if *array { "]" } else { "" }),
                    detail: "section".into(),
                });
            }
        }
        return Completions { from, items };
    }
    if st.expect_key && st.string.is_none() {
        let table = st.table().to_string();
        for (k, what) in keys(s, &table) {
            if k.starts_with(typed) {
                items.push(Completion {
                    label: k.to_string(),
                    insert: format!("{k} = "),
                    detail: what.to_string(),
                });
            }
        }
        // a new section at the start of a line of the top
        if st.stack.is_empty() && text[..from].ends_with(['\n']) | from.eq(&0) && typed.is_empty() {
            for (name, array) in sections(s) {
                let h = if *array {
                    format!("[[{name}]]")
                } else {
                    format!("[{name}]")
                };
                items.push(Completion {
                    label: h.clone(),
                    insert: format!("{h}\n"),
                    detail: "section".into(),
                });
            }
        }
        return Completions { from, items };
    }
    let table = st.table().to_string();
    for v in values(s, &table, &st.vkey) {
        if v.starts_with(typed) {
            items.push(Completion {
                label: format!("\"{v}\""),
                insert: if st.string.is_some() {
                    v.to_string()
                } else {
                    format!("\"{v}\"")
                },
                detail: st.vkey.clone(),
            });
        }
    }
    // in an array of field names (`show`, `over` of a check, `words`): the fields named before
    if s == Schema::Protocol
        && matches!(
            (table.as_str(), st.vkey.as_str()),
            ("frame", "show") | ("frame.fields.check", "over")
        )
    {
        for f in field_names(text) {
            if f.starts_with(typed) && !items.iter().any(|x| x.insert.trim_matches('"') == f) {
                items.push(Completion {
                    label: format!("\"{f}\""),
                    insert: if st.string.is_some() {
                        f.clone()
                    } else {
                        format!("\"{f}\"")
                    },
                    detail: "field".into(),
                });
            }
        }
    }
    Completions { from, items }
}

/// The names of a frame's fields (`{ name = "x", ...}` in `fields`), as written.
fn field_names(text: &str) -> Vec<String> {
    let Ok(doc) = toml::from_str::<toml::Table>(text) else {
        // not whole yet: the `name = "..."` written inside braces
        let mut out = vec![];
        for (k, _) in text.match_indices("name") {
            let rest = text[k + 4..].trim_start();
            if let Some(r) = rest.strip_prefix('=')
                && let Some(r) = r.trim_start().strip_prefix('"')
                && let Some(e) = r.find('"')
                && text[..k]
                    .rfind('{')
                    .is_some_and(|b| text[..k].rfind('}').is_none_or(|c| c < b))
            {
                out.push(r[..e].to_string());
            }
        }
        return out;
    };
    doc.get("frame")
        .and_then(|f| f.get("fields"))
        .and_then(|f| f.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|f| f.get("name").and_then(|n| n.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// A byte offset of a text as UTF-16 code units (a browser's text field counts these).
pub fn utf16_of(text: &str, byte: usize) -> usize {
    text[..byte.min(text.len())].encode_utf16().count()
}

/// A UTF-16 offset of a text as a byte offset (at a char's start).
pub fn byte_of_utf16(text: &str, units: usize) -> usize {
    let mut n = 0;
    for (i, c) in text.char_indices() {
        if n >= units {
            return i;
        }
        n += c.len_utf16();
    }
    text.len()
}

/// The completions chosen with the keys alone, the same in both apps: closed (the field's own keys move its cursor
/// and break lines), or open with one of them picked. Ctrl+Space (⌘+Space) opens it with the first picked, or puts
/// the only one in; open, up and down move the pick round the list, Enter (or Ctrl+Space again) puts the picked one
/// in and closes it, Esc closes it. A click puts one in whether it is open or not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pick {
    pub open: bool,
    /// the one picked (of the completions listed)
    pub at: usize,
}

/// A key the pick may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickKey {
    /// Ctrl+Space (⌘+Space)
    Open,
    Up,
    Down,
    Enter,
    Escape,
}

/// What a key did to the pick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picked {
    /// not the pick's: the field's own (a cursor moved, a line broken, the focus left)
    Field,
    /// taken by the pick (opened, moved, closed)
    Taken,
    /// put this one in (the pick closed)
    Insert(usize),
}

impl Pick {
    /// The list as it is now (n completions listed): closed when there are none, the pick kept inside it.
    pub fn fit(&mut self, n: usize) {
        if n == 0 {
            *self = Pick::default();
        } else {
            self.at = self.at.min(n - 1);
        }
    }

    /// A key with n completions listed.
    pub fn key(&mut self, key: PickKey, n: usize) -> Picked {
        self.fit(n);
        match (key, self.open) {
            (PickKey::Open, _) if n == 0 => Picked::Taken,
            (PickKey::Open, false) if n == 1 => Picked::Insert(0),
            (PickKey::Open, false) => {
                *self = Pick { open: true, at: 0 };
                Picked::Taken
            }
            (PickKey::Open | PickKey::Enter, true) => {
                let at = self.at;
                *self = Pick::default();
                Picked::Insert(at)
            }
            (PickKey::Down, true) => {
                self.at = (self.at + 1) % n;
                Picked::Taken
            }
            (PickKey::Up, true) => {
                self.at = (self.at + n - 1) % n;
                Picked::Taken
            }
            (PickKey::Escape, true) => {
                *self = Pick::default();
                Picked::Taken
            }
            _ => Picked::Field,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completions_picked_with_keys() {
        let mut p = Pick::default();
        // closed: the field's keys
        for k in [PickKey::Up, PickKey::Down, PickKey::Enter, PickKey::Escape] {
            assert_eq!(p.key(k, 3), Picked::Field);
        }
        // the only one put in at once
        assert_eq!(p.key(PickKey::Open, 1), Picked::Insert(0));
        assert!(!p.open);
        assert_eq!(p.key(PickKey::Open, 0), Picked::Taken);
        // opened with the first, round the list both ways
        assert_eq!(p.key(PickKey::Open, 3), Picked::Taken);
        assert_eq!(p, Pick { open: true, at: 0 });
        assert_eq!(p.key(PickKey::Up, 3), Picked::Taken);
        assert_eq!(p.at, 2);
        assert_eq!(p.key(PickKey::Down, 3), Picked::Taken);
        assert_eq!(p.at, 0);
        p.key(PickKey::Down, 3);
        assert_eq!(p.key(PickKey::Enter, 3), Picked::Insert(1));
        assert!(!p.open);
        // Ctrl+Space again puts it in; Esc closes
        p.key(PickKey::Open, 3);
        p.key(PickKey::Down, 3);
        assert_eq!(p.key(PickKey::Open, 3), Picked::Insert(1));
        p.key(PickKey::Open, 3);
        assert_eq!(p.key(PickKey::Escape, 3), Picked::Taken);
        assert_eq!(p.key(PickKey::Enter, 3), Picked::Field);
        // the list grew shorter: the pick inside it; none left: closed
        p.key(PickKey::Open, 4);
        p.key(PickKey::Up, 4);
        p.fit(2);
        assert_eq!(p, Pick { open: true, at: 1 });
        p.fit(0);
        assert_eq!(p, Pick::default());
        assert_eq!(p.key(PickKey::Down, 0), Picked::Field);
    }

    fn kinds(text: &str) -> Vec<(&str, TokenKind)> {
        tokens(text).iter().map(|t| (&text[t.start..t.end], t.kind)).collect()
    }

    #[test]
    fn the_pieces_of_a_table() {
        use TokenKind::*;
        let t = "# a\nformat = \"x\" # b\n[frame]\nfields = [ { name = 'a', max = 0x20, ok = true } ]\n[[marker]]\n\
                 p = '''x\ny'''\nn = -1.5e3\nz = what\n";
        assert_eq!(
            kinds(t),
            vec![
                ("# a", Comment),
                ("format", Key),
                ("=", Punct),
                ("\"x\"", String),
                ("# b", Comment),
                ("[frame]", Header),
                ("fields", Key),
                ("=", Punct),
                ("[", Punct),
                ("{", Punct),
                ("name", Key),
                ("=", Punct),
                ("'a'", String),
                (",", Punct),
                ("max", Key),
                ("=", Punct),
                ("0x20", Number),
                (",", Punct),
                ("ok", Key),
                ("=", Punct),
                ("true", Bool),
                ("}", Punct),
                ("]", Punct),
                ("[[marker]]", Header),
                ("p", Key),
                ("=", Punct),
                ("'''x\ny'''", String),
                ("n", Key),
                ("=", Punct),
                ("-1.5e3", Number),
                ("z", Key),
                ("=", Punct),
                ("what", Error),
            ]
        );
        // every template's text in pieces, none an error
        for (_, path, text) in crate::drafts::TEMPLATES {
            let ts = tokens(text);
            assert!(ts.iter().all(|x| x.kind != Error), "{path}: {:?}", kinds(text));
            assert!(ts.windows(2).all(|w| w[0].end <= w[1].start));
        }
        // a string not closed at the end, a char of more than one byte
        assert_eq!(
            kinds("a = \"\u{e9}"),
            vec![("a", Key), ("=", Punct), ("\"\u{e9}", String)]
        );
    }

    fn labels(path: &str, text: &str) -> Vec<String> {
        completions(path, text, text.len())
            .items
            .into_iter()
            .map(|c| c.label)
            .collect()
    }

    #[test]
    fn what_may_be_written_at_the_cursor() {
        let p = "protocols/x.toml";
        // the top's keys, and its sections at a line's start
        let l = labels(p, "");
        assert!(l.contains(&"format".into()) && l.contains(&"[frame]".into()), "{l:?}");
        assert_eq!(labels(p, "fo"), ["format"]);
        let c = completions(p, "x = 1\nfo", 8);
        assert_eq!((c.from, c.items[0].insert.as_str()), (6, "format = "));
        // a value of a key: quoted, or in its string unquoted
        assert_eq!(labels(p, "format = "), ["\"wireskein-protocol/1\""]);
        let c = completions(p, "format = \"wire", 14);
        assert_eq!((c.from, c.items[0].insert.as_str()), (10, "wireskein-protocol/1"));
        assert!(labels(p, "over = [\"uart\", ").contains(&"\"spi\"".into()));
        // a section's keys; an inline table's keys by its key; a check's kinds
        assert!(labels(p, "[frame]\n").contains(&"fields".into()));
        assert!(labels(p, "[frame]\nfields = [\n  { name = \"a\", ").contains(&"equals".into()));
        let t = "[frame]\nfields = [ { name = \"a\" }, { name = \"c\", check = { kind = \"crc";
        assert_eq!(labels(p, t).len(), 9, "{:?}", labels(p, t));
        assert!(labels(p, "[frame]\nfields = [ { name = \"a\" }, { name = \"c\", check = { ").contains(&"poly".into()));
        // the fields named before, in `show`
        assert!(
            labels(
                p,
                "[frame]\nfields = [ { name = \"len\" }, { name = \"cmd\" } ]\nshow = [\"c"
            )
            .contains(&"\"cmd\"".into())
        );
        // a header's sections, by its brackets
        assert_eq!(labels("markers/m.toml", "[[m"), ["[[marker]]"]);
        assert_eq!(completions("markers/m.toml", "[[m", 3).items[0].insert, "marker]]");
        assert_eq!(labels("markers/m.toml", "[d"), ["[dialect]"]);
        assert!(labels("markers/m.toml", "[[marker]]\naction = \"").contains(&"\"point\"".into()));
        assert!(labels("devices/i2c/a/b.toml", "[device]\nbus = ").contains(&"\"i2c\"".into()));
        // none in a comment, nor for a place that is no definition's
        assert!(labels(p, "# fo").is_empty());
        assert!(labels("x.toml", "").is_empty());
        // UTF-16 offsets both ways
        let t = "a = \"\u{e9}\u{1F600}\"";
        assert_eq!(utf16_of(t, t.len()), 9);
        assert_eq!(byte_of_utf16(t, 9), t.len());
        assert_eq!(byte_of_utf16(t, 6), 7);
    }
}
