//! What a standard calls the numbers its bus carries: HDMI CEC's devices and messages, DALI's commands, DCC's
//! instructions, SD's commands, SWD's debug port registers, an Ethernet PHY's registers. In its lane an item reads as
//! these; its row keeps the numbers.

/// A CEC device by its logical address; 15 is everyone (as a sender: a device with no address yet).
pub fn cec_device(a: i64, sends: bool) -> String {
    let name = match a {
        0 => "TV",
        1 => "Recorder 1",
        2 => "Recorder 2",
        3 => "Tuner 1",
        4 => "Playback 1",
        5 => "Audio system",
        6 => "Tuner 2",
        7 => "Tuner 3",
        8 => "Playback 2",
        9 => "Recorder 3",
        10 => "Tuner 4",
        11 => "Playback 3",
        14 => "Free use",
        15 if sends => "Unregistered",
        15 => "all",
        _ => return format!("device {a}"),
    };
    name.into()
}

/// A CEC message by its opcode.
fn cec_name(opcode: i64) -> Option<&'static str> {
    Some(match opcode {
        0x00 => "Feature Abort",
        0x04 => "Image View On",
        0x05 => "Tuner Step Increment",
        0x06 => "Tuner Step Decrement",
        0x07 => "Tuner Device Status",
        0x08 => "Give Tuner Device Status",
        0x09 => "Record On",
        0x0A => "Record Status",
        0x0B => "Record Off",
        0x0D => "Text View On",
        0x0F => "Record TV Screen",
        0x1A => "Give Deck Status",
        0x1B => "Deck Status",
        0x32 => "Set Menu Language",
        0x35 => "Timer Status",
        0x36 => "Standby",
        0x41 => "Play",
        0x42 => "Deck Control",
        0x43 => "Timer Cleared Status",
        0x44 => "User Control Pressed",
        0x45 => "User Control Released",
        0x46 => "Give OSD Name",
        0x47 => "Set OSD Name",
        0x64 => "Set OSD String",
        0x67 => "Set Timer Program Title",
        0x70 => "System Audio Mode Request",
        0x71 => "Give Audio Status",
        0x72 => "Set System Audio Mode",
        0x7A => "Report Audio Status",
        0x7D => "Give System Audio Mode Status",
        0x7E => "System Audio Mode Status",
        0x80 => "Routing Change",
        0x81 => "Routing Information",
        0x82 => "Active Source",
        0x83 => "Give Physical Address",
        0x84 => "Report Physical Address",
        0x85 => "Request Active Source",
        0x86 => "Set Stream Path",
        0x87 => "Device Vendor ID",
        0x89 => "Vendor Command",
        0x8A => "Vendor Remote Button Down",
        0x8B => "Vendor Remote Button Up",
        0x8C => "Give Device Vendor ID",
        0x8D => "Menu Request",
        0x8E => "Menu Status",
        0x8F => "Give Device Power Status",
        0x90 => "Report Power Status",
        0x91 => "Get Menu Language",
        0x9A => "Set Audio Rate",
        0x9D => "Inactive Source",
        0x9E => "CEC Version",
        0x9F => "Get CEC Version",
        0xA0 => "Vendor Command With ID",
        0xC0 => "Initiate ARC",
        0xC1 => "Report ARC Initiated",
        0xC2 => "Report ARC Terminated",
        0xC3 => "Request ARC Initiation",
        0xC4 => "Request ARC Termination",
        0xC5 => "Terminate ARC",
        0xFF => "Abort",
        _ => return None,
    })
}

/// A CEC message in words with what goes with it: a name as text, a physical address as `1.0.0.0`, a power status, else
/// in hex. None: an opcode not known here.
pub fn cec_message(opcode: i64, data: &[u8]) -> Option<String> {
    let name = cec_name(opcode)?;
    let place = |b: &[u8]| format!("{}.{}.{}.{}", b[0] >> 4, b[0] & 15, b[1] >> 4, b[1] & 15);
    let text = |b: &[u8]| {
        let shown = |&x: &u8| if (32..127).contains(&x) { x as char } else { '.' };
        format!("\"{}\"", b.iter().map(shown).collect::<String>())
    };
    let said = match (opcode, data) {
        (_, []) => return Some(name.into()),
        (0x32 | 0x47, b) => text(b),
        (0x64, [_, b @ ..]) => text(b),
        (0x80, b) if b.len() == 4 => format!("{} to {}", place(b), place(&b[2..])),
        (0x81 | 0x82 | 0x86 | 0x9D, b) if b.len() == 2 => place(b),
        (0x84, b) if b.len() == 3 => place(b),
        (0x90, [b]) if *b < 4 => ["on", "standby", "turning on", "turning off"][*b as usize].into(),
        (0x00, [b, ..]) => cec_name(*b as i64).map_or_else(|| format!("{b:02x}"), String::from),
        (_, b) => b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" "),
    };
    Some(format!("{name}: {said}"))
}

/// A DALI command (a forward frame's second byte, its selector a command's).
pub fn dali_command(c: i64) -> Option<String> {
    let n = c & 15;
    let name = match c {
        0 => "off",
        1 => "up",
        2 => "down",
        3 => "step up",
        4 => "step down",
        5 => "recall max level",
        6 => "recall min level",
        7 => "step down and off",
        8 => "on and step up",
        9 => "enable DAPC sequence",
        10 => "go to last active level",
        16..=31 => return Some(format!("go to scene {n}")),
        32 => "reset",
        33 => "store actual level in DTR0",
        42 => "set max level",
        43 => "set min level",
        44 => "set system failure level",
        45 => "set power on level",
        46 => "set fade time",
        47 => "set fade rate",
        64..=79 => return Some(format!("set scene {n}")),
        80..=95 => return Some(format!("remove from scene {n}")),
        96..=111 => return Some(format!("add to group {n}")),
        112..=127 => return Some(format!("remove from group {n}")),
        128 => "set short address",
        144 => "query status",
        145 => "query control gear present",
        146 => "query lamp failure",
        147 => "query lamp power on",
        148 => "query limit error",
        149 => "query reset state",
        150 => "query missing short address",
        151 => "query version number",
        152 => "query content DTR0",
        153 => "query device type",
        154 => "query physical minimum",
        155 => "query power failure",
        160 => "query actual level",
        161 => "query max level",
        162 => "query min level",
        163 => "query power on level",
        164 => "query system failure level",
        165 => "query fade time and rate",
        176..=191 => return Some(format!("query scene level {n}")),
        192 => "query groups 0-7",
        193 => "query groups 8-15",
        194 => "query random address H",
        195 => "query random address M",
        196 => "query random address L",
        _ => return None,
    };
    Some(name.into())
}

/// A DALI special command by its first byte, and whether its second is a value.
pub fn dali_special(first: i64) -> Option<(&'static str, bool)> {
    Some(match first {
        0xA1 => ("terminate", false),
        0xA3 => ("DTR0", true),
        0xA5 => ("initialise", true),
        0xA7 => ("randomise", false),
        0xA9 => ("compare", false),
        0xAB => ("withdraw", false),
        0xB1 => ("search address H", true),
        0xB3 => ("search address M", true),
        0xB5 => ("search address L", true),
        0xB7 => ("program short address", true),
        0xB9 => ("verify short address", true),
        0xBB => ("query short address", false),
        0xC1 => ("enable device type", true),
        0xC3 => ("DTR1", true),
        0xC5 => ("DTR2", true),
        _ => return None,
    })
}

/// A DCC packet to a locomotive (`sent`: its bytes after the address, without the check byte): its speed and which way,
/// its functions that are on.
pub fn dcc_instruction(sent: &[u8]) -> Option<String> {
    let way = |forward: bool| if forward { "forward" } else { "backward" };
    let on = |first: u8, bits: u8, count: u8| {
        let v: Vec<String> = (0..count)
            .filter(|k| bits >> k & 1 == 1)
            .map(|k| format!("F{}", first + k))
            .collect();
        let named = format!("F{first}-F{}", first + count - 1);
        format!("{named}: {}", if v.is_empty() { "off".into() } else { v.join(" ") })
    };
    Some(match *sent {
        [0x3F, v] => match v & 0x7F {
            0 => format!("stop, {}", way(v & 0x80 != 0)),
            1 => "emergency stop".into(),
            n => format!("speed {} of 126, {}", n - 1, way(v & 0x80 != 0)),
        },
        [v] if v & 0xC0 == 0x40 => match ((v & 15) << 1 | v >> 4 & 1, v & 0x20 != 0) {
            (0 | 1, f) => format!("stop, {}", way(f)),
            (2 | 3, _) => "emergency stop".into(),
            (n, f) => format!("speed {} of 28, {}", n - 3, way(f)),
        },
        [v] if v & 0xE0 == 0x80 => {
            // (F0, the lights, sits over F1 to F4)
            on(0, (v & 15) << 1 | v >> 4 & 1, 5)
        }
        [v] if v & 0xF0 == 0xB0 => on(5, v & 15, 4),
        [v] if v & 0xF0 == 0xA0 => on(9, v & 15, 4),
        [0xDE, v] => on(13, v, 8),
        [0xDF, v] => on(21, v, 8),
        _ => return None,
    })
}

/// An RDM message (DMX512's start code CC; `sent`: the bytes after it): what is asked or answered, and by whom.
pub fn rdm(sent: &[u8]) -> Option<String> {
    let (&class, pid) = (sent.get(19)?, u16::from_be_bytes([*sent.get(20)?, *sent.get(21)?]));
    if sent[0] != 1 {
        return None;
    }
    let (does, answers) = match class {
        0x10 => ("discovery", false),
        0x11 => ("discovery answer", true),
        0x20 => ("GET", false),
        0x21 => ("GET answer", true),
        0x30 => ("SET", false),
        0x31 => ("SET answer", true),
        _ => return None,
    };
    let what = match pid {
        0x0001 => "who is there".into(),
        0x0002 => "mute".into(),
        0x0003 => "unmute".into(),
        0x0020 => "queued message".into(),
        0x0030 => "status messages".into(),
        0x0050 => "supported parameters".into(),
        0x0060 => "device info".into(),
        0x0080 => "model description".into(),
        0x0081 => "manufacturer label".into(),
        0x0082 => "device label".into(),
        0x00C0 => "software version".into(),
        0x00E0 => "personality".into(),
        0x00F0 => "start address".into(),
        0x0200 => "sensor definition".into(),
        0x0201 => "sensor value".into(),
        0x1000 => "identify".into(),
        p => format!("{p:04x}"),
    };
    // (a device's number: its maker's, its own)
    let who = if answers { &sent[8..14] } else { &sent[2..8] };
    let who = match who {
        [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF] => "everyone".into(),
        w => format!(
            "{:02x}{:02x}:{:02x}{:02x}{:02x}{:02x}",
            w[0], w[1], w[2], w[3], w[4], w[5]
        ),
    };
    Some(format!(
        "RDM {does} {what}, {} {who}",
        if answers { "from" } else { "to" }
    ))
}

/// An SD card's command by its number, where the number alone tells (an application's own, after CMD55, share theirs:
/// 41 is one everywhere).
pub fn sd_command(n: i64) -> Option<&'static str> {
    Some(match n {
        0 => "GO_IDLE_STATE",
        2 => "ALL_SEND_CID",
        3 => "SEND_RELATIVE_ADDR",
        5 => "IO_SEND_OP_COND",
        7 => "SELECT_CARD",
        8 => "SEND_IF_COND",
        9 => "SEND_CSD",
        10 => "SEND_CID",
        11 => "VOLTAGE_SWITCH",
        12 => "STOP_TRANSMISSION",
        16 => "SET_BLOCKLEN",
        17 => "READ_SINGLE_BLOCK",
        18 => "READ_MULTIPLE_BLOCK",
        19 => "SEND_TUNING_BLOCK",
        24 => "WRITE_BLOCK",
        25 => "WRITE_MULTIPLE_BLOCK",
        32 => "ERASE_WR_BLK_START",
        33 => "ERASE_WR_BLK_END",
        38 => "ERASE",
        41 => "SD_SEND_OP_COND",
        52 => "IO_RW_DIRECT",
        53 => "IO_RW_EXTENDED",
        55 => "APP_CMD",
        _ => return None,
    })
}

/// A register of SWD's debug port at a byte address, read or written. (An access port's depend on what was selected
/// before.)
pub fn swd_dp(addr: i64, read: bool) -> Option<&'static str> {
    Some(match (addr, read) {
        (0x0, true) => "DPIDR",
        (0x0, false) => "ABORT",
        (0x4, _) => "CTRL/STAT",
        (0x8, true) => "RESEND",
        (0x8, false) => "SELECT",
        (0xC, true) => "RDBUFF",
        (0xC, false) => "TARGETSEL",
        _ => return None,
    })
}

/// An Ethernet PHY's register of clause 22.
pub fn phy_register(n: i64) -> Option<&'static str> {
    Some(match n {
        0 => "control",
        1 => "status",
        2 => "ID 1",
        3 => "ID 2",
        4 => "advertisement",
        5 => "link partner",
        6 => "expansion",
        9 => "1000BASE-T control",
        10 => "1000BASE-T status",
        15 => "extended status",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_and_commands_in_words() {
        assert_eq!(cec_message(0x82, &[0x10, 0]).unwrap(), "Active Source: 1.0.0.0");
        assert_eq!(cec_message(0x90, &[1]).unwrap(), "Report Power Status: standby");
        assert_eq!(cec_message(0x47, b"Player").unwrap(), "Set OSD Name: \"Player\"");
        assert_eq!(cec_message(0x36, &[]).unwrap(), "Standby");
        assert_eq!(cec_message(0x3E, &[]), None);
        assert_eq!(dali_command(0x15).unwrap(), "go to scene 5");
        assert_eq!(dcc_instruction(&[0x3F, 0x85]).unwrap(), "speed 4 of 126, forward");
        assert_eq!(dcc_instruction(&[0x3F, 0x00]).unwrap(), "stop, backward");
        // (28 steps: the fifth bit is the lowest)
        assert_eq!(dcc_instruction(&[0b0111_0010]).unwrap(), "speed 2 of 28, forward");
        assert_eq!(dcc_instruction(&[0b1001_0001]).unwrap(), "F0-F4: F0 F1");
        assert_eq!(dcc_instruction(&[0b1011_0000]).unwrap(), "F5-F8: off");
        assert_eq!(dcc_instruction(&[0xEC, 1, 2]), None);
    }
}
