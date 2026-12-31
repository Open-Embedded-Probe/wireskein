"""The summary of a recording's results (`wireskein-summary/1`, docs/ai-guide.md §2.1): what the recording is, the
buses found, how well they read, and the verdict, on one page; the same document the apps give (crates/wireskein-view
src/summary.rs, `Summary::of_document` / `of_report`), made here from an analysis document or a test run's report, so
`wireskein summary` and `wireskein-rs summary` answer alike (compared in tests/test_rust_cli.py).

Its size does not grow with the recording's length: a bus is a line whatever it carried, the losses and the failed
results listed up to MAX_LISTED with the rest counted."""
from __future__ import annotations

import math
from decimal import Decimal
from pathlib import Path

FORMAT = "wireskein-summary/1"
MAX_LISTED = 20         # the losses and the failed results listed at most (the rest counted)
NOISY = 0.01            # a line's share of glitches or ringing over this is noisy (the analysis's own threshold)
RADIO_S = 120        # so many seconds of a radio clock have a whole minute among them
SMALL_V = 0.25          # volts that move less are not read as digital unasked (the analysis's LEAST_SWING_V)
# (the layers whose names are not what their items are called)
ITEMS = {"nmea": "sentences", "modbus_rtu": "messages", "midi": "messages", "rc": "frames", "modules": "messages"}
MOST_SAID = 16          # what the lines in no bus do, told in words: so many rows at most (the rest counted)
ENCODINGS = ("bits", "events", "analog", "analog-f32", "any_high", "any_low", "change_latch")


def _round(x: float) -> int:
    """Rust's f64::round (half away from zero)."""
    return int(math.copysign(math.floor(abs(x) + 0.5), x))


def _uart_format(p: dict) -> str | None:
    """A UART's characters, where they are not of 8 data bits without a parity: "7E1"; "IrDA" or "KNX" where its zeros
    are short pulses (the view's lane_info::uart_format)."""
    parity = {"even": "E", "odd": "O"}.get(p.get("parity"), "N")
    n = p.get("L")
    if not isinstance(n, int) or isinstance(n, bool):
        return None
    data = n - (2 if parity == "N" else 3)        # (a start bit, the data, the parity, a stop bit)
    if data < 0:
        return None
    pulses = {"irda": "IrDA", "knx": "KNX"}.get(p.get("pulses"))
    return " ".join(filter(None, ["" if (data, parity) == (8, "N") else f"{data}{parity}1", pulses])) or None


def _count(v) -> int:
    return v if isinstance(v, int) and not isinstance(v, bool) and v >= 0 else 0


def rec_of(path: str | Path) -> dict:
    """A recording's parts, channels and losses: from its header, or read whole when it is not a WireSkein file:
    {"tick_hz", "ticks": [each part's], "channels": [each part's names], "lost": [...]}."""
    from . import _fileformat as fileformat
    if fileformat.sniff(path) == "wireskein":
        raw = fileformat.read_header(path)
        n, d = raw["tick_hz"]
        return {"tick_hz": n / d, "ticks": [p.get("ticks", 0) for p in raw["parts"]],
                "channels": [[c["name"] for c in p["channels"] if c.get("encoding", "bits") in ENCODINGS]
                             for p in raw["parts"]],
                "lost": list(raw.get("lost") or [])}
    from .decode import _load_all
    caps = _load_all(path)

    def names(cap):
        kept = {t.name for t in cap.events}
        return ([c.name for c in cap.channels if c.name not in kept] + [t.name for t in cap.events]
                + [a.name for a in cap.analog])
    cap = caps[0]
    return {"tick_hz": float(cap.rate), "ticks": [int(c.n_samples) for c in caps], "channels": [names(c) for c in caps],
            "lost": [] if cap.meta.get("complete", True) else list(cap.meta.get("lost") or [])}


def recording(file: str, tick_hz: float, part_ticks: int, parts: int, part: int, channels: list, lost: list) -> dict:
    """The summary's recording: the part summarised's length, the parts in all, its channels and what was lost."""
    every = []
    for x in lost:
        e = {"after_part": x.get("after_part", -1)}
        t = x.get("ticks")
        if isinstance(t, int):
            e["ticks"] = t
            e["seconds"] = t / tick_hz
        e["reason"] = x.get("reason", "")
        e["stopped"] = bool(x.get("stopped", False))
        every.append(e)
    r = {"file": file, "seconds": part_ticks / tick_hz, "rate_hz": _round(tick_hz), "parts": parts}
    if parts > 1:
        r["part"] = part
    r.update(channels=list(channels), complete=not lost, lost=every[:MAX_LISTED])
    if len(every) > MAX_LISTED:
        r["lost_more"] = len(every) - MAX_LISTED
    return r


def items_of(v) -> int | None:
    """How many items a layer of a result holds: a list's length, a layer in columns its starts (s) or its sampling
    edges (t); None for what is not a layer."""
    if isinstance(v, list):
        return len(v)
    if isinstance(v, dict):
        s = v.get("s") if "s" in v else v.get("t")
        return len(s) if isinstance(s, list) else None
    return None


def _error(it: dict) -> bool:
    """An item whose check did not hold (the view's analysis::status_of, its Error)."""
    return (it.get("ok") is False or it.get("checksum_ok") is False or it.get("crc_ok") is False
            or it.get("parity_ok") is False or ("error" in it and it["error"] is not None) or it.get("level") == "error")


def _sorted(v):
    """A JSON value with each object's keys in order (as the Rust core's values give them)."""
    if isinstance(v, dict):
        return {k: _sorted(v[k]) for k in sorted(v)}
    if isinstance(v, list):
        return [_sorted(x) for x in v]
    return v


def _listed(v) -> bool:
    return (isinstance(v, list) and bool(v)) or v is True


def _roles(c: dict, key: str) -> list[tuple[str, str]]:
    return [(k, v if isinstance(v, str) else str(v)) for k, v in (c.get(key) or {}).items()]


MAX_UNANSWERED = 3      # more I2C addresses than this without an answer are a scan of the bus, each address tried


def _rows(v) -> list[dict]:
    """A layer's items: as they are, or from its columns (the view's analysis::rows_of)."""
    if isinstance(v, list):
        return [x for x in v if isinstance(x, dict)]
    if isinstance(v, dict) and isinstance(v.get("s"), list):
        n = len(v["s"])
        cols = {k: x for k, x in v.items() if isinstance(x, list) and len(x) == n}
        return [{k: x[i] for k, x in cols.items()} for i in range(n)]
    return []


def no_answer(protocol: str, params, result) -> dict | None:
    """What nobody answered on a bus, from its result's own frames (the view's analysis::unanswered): the I2C
    addresses that never did ({"addr": [72]}; not those of a scan), a CAN's frames when none was acknowledged
    ({"frames": 21}: its sender alone on the bus, or not heard), a chip with no address, known by its commands
    ({"device": "TM1637"}); None: nobody missing."""
    if not isinstance(result, dict):
        return None
    if protocol == "can":
        fr = _rows(result.get("frames"))
        return {"frames": len(fr)} if fr and all(f.get("ack") is False for f in fr) else None
    if protocol == "i2c":
        answers: dict[int, bool] = {}
        for t in _rows(result.get("transactions")):
            a, ack = t.get("addr"), t.get("addr_ack")
            if isinstance(a, int) and isinstance(ack, bool):
                answers[a] = answers.get(a, False) or ack
        if isinstance(params, dict) and isinstance(d := params.get("device"), str):
            return {"device": d} if answers and not any(answers.values()) else None
        silent = sorted(a for a, ok in answers.items() if not ok)
        return {"addr": silent} if 1 <= len(silent) <= MAX_UNANSWERED else None
    return None


def _no_answer_text(n: dict) -> str:
    if n.get("device"):
        return f"no answer from {n['device']}"
    return f"no answer from {' '.join(f'0x{a:02x}' for a in n['addr'])}" if n.get("addr") else "nobody acknowledges"


# the view's lane_info: the rates most UARTs are set to, those some use on purpose, and how far off (in %) one is off
USUAL_BAUDS = (1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 500000, 921600, 1000000, 1500000,
               2000000, 3000000)
OWN_BAUDS = (300, 600, 1800, 7200, 10400, 14400, 28800, 31250, 56000, 62500, 74880, 76800, 100000, 125000, 128000,
             153600, 250000, 256000, 420000, 576000)
OFF_USUAL = (2.0, 7.5)


def off_usual(protocol: str, params, rate_hz: float) -> dict | None:
    """A UART's rate near a usual one but off it (the view's lane_info::off_usual): {"baud": 115200, "percent": -6.0}
    (negative: slower), a sender on a clock that is not what its firmware thinks; None: a usual rate, one of its own,
    or not measured finely enough to say (a character of nine bits, each end a sample or so off)."""
    b = params.get("baud") if protocol == "uart" and isinstance(params, dict) else None
    if not isinstance(b, (int, float)) or isinstance(b, bool) or b <= 0 or rate_hz <= 0:
        return None

    def off(u):
        return (b / u - 1.0) * 100.0

    least = max(OFF_USUAL[0], 100.0 * 2.0 / (9.0 * rate_hz / b))
    if any(abs(off(u)) < least for u in OWN_BAUDS):
        return None
    near = min(USUAL_BAUDS, key=lambda u: abs(off(u)))
    if not least <= abs(off(near)) <= OFF_USUAL[1]:
        return None
    return {"baud": near, "percent": _round(off(near) * 10) / 10}


def _off_usual_text(o: dict) -> str:
    return f"{abs(o['percent']):.1f} % {'slower' if o['percent'] < 0 else 'faster'} than {o['baud']}"


# what analyze finds worth a look (docs/analysis-format.md §4.2), in words (the Rust core's findings::NAMES)
FOUND = {
    "clock_stretch": "clock stretch", "no_answer": "no answer", "address_busy": "no answer this time",
    "address_scan": "address scan", "data_nak": "byte not taken", "sda_held": "SDA held low",
    "scl_held": "SCL held low", "clock_stopped": "clock stopped", "spike": "thin pulse",
    "bounce": "bouncing edge", "speed_off": "speed off",
    "inverted": "rests low (inverted)", "uneven_bits": "edges late one way",
    "bad_character": "bad stop bit or parity", "break": "break",
    "error_frame": "error frame",
    "no_ack": "not acknowledged", "bad_frame": "broken frame", "led_changed": "LED colour changed",
    "led_paused": "paused in the middle", "led_timing": "LED pulse out of range",
    "modbus_refused": "Modbus request refused", "modbus_no_answer": "Modbus request not answered",
    "lin_no_answer": "LIN header not answered", "nobody_answers": "nobody ever answers",
    "bad_checksum": "checksum wrong", "never_right": "every checksum wrong: two parts of one address?",
    "page_wrap": "written past the end of a memory's page",
    "not_kept": "written to a memory that kept what it had",
    "too_early": "read before the measurement was over",
    "time_lost": "a clock that had stopped: its time is not right",
    "asleep": "every value 0: a sensor not woken yet",
    "not_measured": "a value from before the first measurement",
    "not_calibrated": "current 0 with a voltage across the shunt: no calibration",
    "still_off": "used while it is turned off",
    "no_line_end": "AT command without its line end",
    "no_device": "no device answers the reset",
    "power_on_value": "85 degrees, the value at power-on",
    "rc_failsafe": "receiver in failsafe", "rc_lost": "radio frames lost",
    "no_fix": "GPS without a position yet",
    "chip_off": "clock high too long, chip off", "out_of_range": "at the end of its range",
    "id_no_answer": "no answer to 9F", "cs_each_byte": "CS let go after every byte",
    "odd_clocks": "clocks not in whole bytes",
    "low_high": "high level low", "high_low": "low level high", "slow_rise": "slow rise",
    "short_setup": "data late before the clock", "ringing": "ringing",
    "not_read": "read badly or not at all",
    "contact_bounce": "bouncing contact", "no_echo": "no echo came back",
    "both_on": "both halves of a bridge on at once", "odd_pulse": "a pulse unlike the others",
    "enable_early": "a driver let go before the last character is out",
    "dir_late": "DIR changes just before a step", "supply_dip": "the supply falls",
    "floating": "moves with the mains: driven by nothing?",
    "names_crossed": "lines read in other roles than their names say",
    "ten_bit_address": "perhaps an address of ten bits",
}
# (kinds the summary's text says by a key of the bus's, where it has it)
FOUND_SAID = {"speed_off": "off_usual", "no_answer": "no_answer", "no_ack": "no_answer"}


def found_on(findings: list, i: int, rate_hz: float) -> list[dict]:
    """What was found worth a look on claim i, an entry for each kind in the order of their first (the view's
    summary::found_on): how many, the worst level, where the first is (seconds from the start) and on which lines."""
    out: dict[str, dict] = {}
    rank = ("note", "warn", "error")
    for f in findings:
        if f.get("claim") != i:
            continue
        e = out.setdefault(f["kind"], {"kind": f["kind"], "level": f["level"], "count": 0,
                                       "first": f["s"] / rate_hz, "lines": list(f["lines"])})
        e["count"] += 1
        e["level"] = max(e["level"], f["level"], key=rank.index)
    return list(out.values())


def devices_of(devices) -> list[dict]:
    """The parts on a bus that are known by what they said, by their addresses (Device)."""
    out = []
    for d in devices if isinstance(devices, list) else ():
        if isinstance(d, dict) and d.get("level") != "address_only" and isinstance(d.get("device"), str):
            out.append(_part(d))
    return sorted(out, key=lambda d: (d.get("address", -1), *_behind(d)))


def _part(d: dict) -> dict:
    """What a part is called by (Device): its name, its address, the channel of a switch it is behind."""
    e = d.get("evidence") or {}
    a, b = e.get("address", d.get("address")), e.get("behind", d.get("behind"))
    return {"device": d["device"], **({"address": a} if isinstance(a, int) else {}),
            **({"behind": b} if isinstance(b, dict) else {})}


def _behind(d: dict) -> tuple[int, int]:
    b = d.get("behind") or {}
    return b.get("switch", -1), b.get("channel", -1)


def part_text(d: dict) -> str:
    """"SHT30 0x44", "SHT30 0x44 ch 3" behind a switch (the Rust core's analysis `part_text`)."""
    return (d["device"] + (f" 0x{d['address']:02x}" if "address" in d else "")
            + (f" ch {d['behind'].get('channel')}" if "behind" in d else ""))


MEASURED = 6      # the values said of a bus in its line at most


def measured(protocol: str, layers: dict, devices) -> list[dict]:
    """What was measured on a bus, the last of each value: of the parts known on it (device, address), else of its own
    readings (a thermometer's on 1-Wire, a DHT, a caliper) (the Rust core's analysis `measured`)."""
    from ._engine.export import last_values

    out = []
    for d in devices if isinstance(devices, list) else ():
        if not isinstance(d, dict) or d.get("level") == "address_only" or not isinstance(d.get("device"), str):
            continue
        of = _part(d)
        got = d.get("values") or last_values(d.get("messages")) or last_values(layers.get("modules"))
        out += [{**v, **of} for v in got]
    if out:
        return out
    rows = [r for r in layers.get("readings") or () if isinstance(r, dict)]
    last = next((r for r in reversed(rows) if r.get("ok") is not False and r.get("checksum_ok") is not False), None)
    if protocol == "dht" and last:
        return [{"name": "temperature", "value": last.get("t"), "unit": "\u00b0C"},
                {"name": "humidity", "value": last.get("rh"), "unit": "%"}]
    if protocol == "caliper" and last:
        return [{"name": "length", "value": last.get("value"), "unit": last.get("unit")}]
    return last_values([r for r in layers.get("resets") or () if isinstance(r, dict)] + rows)


def measured_text(values: list) -> str:
    """"temperature 25.9 °C, humidity 48 %": the last of each value, each part's (or thermometer's) name before its own
    where there are several."""
    def of(v):
        if "device" not in v:
            return v.get("rom") or ""
        return part_text(v)

    several = any(of(v) != of(values[0]) for v in values)
    said = []
    for i, v in enumerate(values[:MEASURED]):
        x = v.get("value")
        words = [f"{of(v)}:" if several and (i == 0 or of(v) != of(values[i - 1])) else "",
                 f"channel {v['channel']}" if isinstance(v.get("channel"), int) else "", v.get("name") or "",
                 format(Decimal(repr(x)).normalize(), "f") if isinstance(x, (int, float)) else x or "",
                 v.get("unit") or ""]
        if words[-1] == "\u00b0":                       # (an angle's sign stands at its number)
            words[-2:] = [words[-2] + words[-1]]
        said.append(" ".join(w for w in words if w))
    return ", ".join(said + ["..."] * (len(values) > MEASURED))


def bus_of_document(i: int, c: dict, rate_hz: float) -> dict:
    """A claim of an analysis document (or a decode's bus) as a bus of the summary (Bus, bus_of_document), of a recording
    of `rate_hz` ticks a second."""
    roles_key = "pins" if isinstance(c.get("pins"), dict) else "roles"
    r = c.get("reading") or {}
    items, bad, restored = {}, 0, 0
    for k, v in (c.get("result") or {}).items() if isinstance(c.get("result"), dict) else ():
        n = items_of(v)
        if n is not None and k != "errors":      # (a CAN's frames an error flag broke: counted as errors below)
            items[k] = n
        for it in v if isinstance(v, list) else ():
            if isinstance(it, dict) and _error(it):
                bad += 1
            if isinstance(it, dict) and _listed(it.get("restored")):
                restored += 1
    not_ok = max(0, _count(r.get("frames")) - _count(r.get("ok")))
    not_fit = max(0, _count(r.get("framed")) - _count(r.get("fit")))
    fit = c.get("fit") or {}
    verdict = c["verdict"] if isinstance(c.get("verdict"), str) else fit.get("verdict") or "declared"
    score = c.get("score") if isinstance(c.get("score"), (int, float)) else fit.get("score", 0.0)
    un = c.get("uninterpreted")
    us = c.get("uninterpreted_summary")
    if isinstance(un, list):
        unread = len(un)
    elif isinstance(us, dict) and isinstance(us.get("count"), int):
        unread = us["count"]
    else:
        unread = _count(r.get("unread"))
    b = {"claim": i, "protocol": c.get("protocol", "?"), "roles": dict(sorted(_roles(c, roles_key))),
         "verdict": verdict, "score": _round(float(score) * 1e4) / 1e4,
         "params": _sorted(c.get("params")),
         "items": dict(sorted(items.items())), "errors": max(bad, not_ok, not_fit), "unread": unread,
         "restored": max(restored, _count(r.get("restored")))}
    if known := devices_of(c.get("devices")):
        b["devices"] = known
    if got := measured(b["protocol"], c.get("result") or {}, c.get("devices")):
        b["measured"] = got
    off = off_usual(b["protocol"], c.get("params"), rate_hz)
    if off:
        b["off_usual"] = off
    silent = no_answer(b["protocol"], c.get("params"), c.get("result"))
    if silent:
        b["no_answer"] = silent
    return b


def _quality_add(q: dict, i: int, roles: list, r: dict, u) -> None:
    clk = next((line for role, line in roles if role == "clk"), None)
    if isinstance(u, dict):
        hz = lambda k: _round(float(u.get(k) or 0.0))      # noqa: E731
        q["undersampled"].append({"bus": i, "clock": u["clock"] if isinstance(u.get("clock"), str) else clk or "",
                                  "rate_hz": hz("rate_hz"), "least_rate_hz": hz("least_rate_hz"),
                                  "best_rate_hz": hz("best_rate_hz")})
    r = r if isinstance(r, dict) else {}
    noisy = []
    g = r.get("glitch_share")
    if isinstance(g, (int, float)) and g > NOISY and clk is not None:
        noisy.append((clk, g))
    for line, v in sorted((r.get("ringing_share") or {}).items()):
        if isinstance(v, (int, float)) and v > NOISY:
            noisy.append((line, v))
    q["noisy"] += [{"bus": i, "line": line, "share": float(share)} for line, share in noisy]
    seen = []
    for key, tick_key, osc in (("stopped", "tick", False), ("oscillating", "s", True)):
        for x in r.get(key) or []:
            line = x.get("line") if isinstance(x, dict) else None
            if not isinstance(line, str) or line in seen:
                continue
            seen.append(line)
            e = {"bus": i, "line": line, "tick": int(x.get(tick_key) or 0)}
            if osc:
                e["oscillating"] = True
            q["stopped"].append(e)


def of_document(rec: dict, doc: dict) -> dict:
    """A recording's summary from its analysis document (final mode): the part summarised's claims as its buses,
    their reading as its quality; nothing judges it (verdict null)."""
    want = rec.get("part", 0)
    parts = doc.get("parts") or []
    p = next((x for x in parts if x.get("part") == want), parts[0] if parts else {})
    claims = p.get("claims") or []
    q = {"undersampled": [], "noisy": [], "stopped": []}
    for i, c in enumerate(claims):
        _quality_add(q, i, _roles(c, "roles"), c.get("reading"), c.get("undersampled"))
    buses = [bus_of_document(i, c, rec["rate_hz"]) for i, c in enumerate(claims)]
    for i, b in enumerate(buses):
        found = found_on(p.get("findings") or [], i, rec["rate_hz"])
        if found:
            b["findings"] = found
    return {"format": FORMAT, "recording": rec, "buses": buses,
            **({"other_lines": p["other_lines"]} if p.get("other_lines") else {}),
            **({"other_lines_s": to / rec["rate_hz"]} if (to := (p.get("split") or {}).get("other_lines_to")) else {}), "quality": q, "verdict": None}


def verdict_of_report(rep: dict) -> dict:
    """A test run's report (wireskein-report/1) as a verdict: each result counted by its status, the NG listed."""
    v = {"ok": 0, "ng": 0, "unchecked": 0, "measured": 0,
         "notices": _count((rep.get("summary") or {}).get("notices")), "failed": []}
    more = 0
    for x in rep.get("results") or []:
        st = x.get("status")
        if st in ("ok", "unchecked", "measured"):
            v[st] += 1
        elif st == "ng":
            v["ng"] += 1
            if len(v["failed"]) < MAX_LISTED:
                v["failed"].append({"path": x.get("path") or "", "check": x.get("check") or "",
                                    "capture": x.get("capture") or None, "reason": x.get("reason") or ""})
            else:
                more += 1
    if more:
        v["failed_more"] = more
    return v


def of_report(rep: dict) -> dict:
    """A test run's summary from its report: its verdict alone."""
    return {"format": FORMAT, "verdict": verdict_of_report(rep)}


CONDITIONS_FORMAT = "wireskein-view-conditions/1"
CONDITIONS = ("all_found", "no_errors", "no_loss")


def saved_conditions(path) -> dict | None:
    """The pass conditions a recording keeps (view/conditions.json, docs/wireskein-format.md §5.12), each key a
    bool; None when it keeps none (or not of a format this version reads)."""
    import json
    import zipfile
    try:
        with zipfile.ZipFile(path) as z:
            v = json.loads(z.read("view/conditions.json"))
    except (KeyError, OSError, ValueError, zipfile.BadZipFile):
        return None
    if not (isinstance(v, dict) and v.get("format") == CONDITIONS_FORMAT and isinstance(v.get("conditions"), dict)):
        return None
    return {k: v["conditions"].get(k) is True for k in CONDITIONS}


def expected_of_hints(h) -> list[tuple[str, list[str]]]:
    """The buses to measure in an analyze hints object (view/hints.json's `buses`): (protocol, its lines sorted)."""
    out = []
    for b in (h.get("buses") or []) if isinstance(h, dict) else []:
        if isinstance(b, dict) and isinstance(b.get("protocol"), str) and isinstance(b.get("pins"), dict):
            out.append((b["protocol"], sorted(x for x in b["pins"].values() if isinstance(x, str))))
    return out


def _verdict_add(v: dict, ok: bool, check: str, reason: str) -> None:
    if ok:
        v["ok"] += 1
        return
    v["ng"] += 1
    if len(v["failed"]) < MAX_LISTED:
        v["failed"].append({"path": "conditions", "check": check, "capture": None, "reason": reason})
    else:
        v["failed_more"] = v.get("failed_more", 0) + 1


def add_conditions(s: dict, c: dict, expected: list) -> None:
    """The pass conditions (docs/app.md §3.3) judged into the summary's verdict, path "conditions"
    (the view's add_conditions): all_found (each bus to measure found, confirmed or likely, on its lines: a check
    each; with none listed, a bus found at all), no_errors (no bus with an item that failed its checks), no_loss
    (the recording complete)."""
    v = s.get("verdict") or {"ok": 0, "ng": 0, "unchecked": 0, "measured": 0, "notices": 0, "failed": []}
    bs = s.get("buses")
    found = [b for b in bs or [] if b["verdict"] in ("confirmed", "likely")]
    if bs is not None:
        if c.get("all_found"):
            if not expected:
                _verdict_add(v, bool(found), "all_found", "" if found else "no bus found")
            for protocol, lines in expected:
                ok = any(b["protocol"] == protocol and all(x in b["roles"].values() for x in lines) for b in found)
                _verdict_add(v, ok, "all_found", "" if ok else f"{protocol} ({', '.join(lines)}) not found")
        if c.get("no_errors"):
            bad = [f"{b['protocol']} ({' '.join(f'{r}={x}' for r, x in b['roles'].items())}) {b['errors']}"
                   for b in bs if b["errors"] > 0]
            _verdict_add(v, not bad, "no_errors", f"decoding errors: {', '.join(bad)}" if bad else "")
    if c.get("no_loss"):
        complete = bool((s.get("recording") or {}).get("complete", True))
        _verdict_add(v, complete, "no_loss", "" if complete else "data lost")
    s["verdict"] = v


def failed(s: dict, allow_unchecked: bool = False) -> bool:
    """Whether it fails: data lost, or a verdict with an NG (or a check not made, unless allowed)."""
    r, v = s.get("recording"), s.get("verdict")
    return bool((r and not r["complete"]) or (v and (v["ng"] or (v["unchecked"] and not allow_unchecked))))


def _g(x: float) -> str:
    return f"{x:g}"


def _trim(v: float, digits: int) -> str:
    s = f"{v:.{digits}f}"
    return s.rstrip("0").rstrip(".") if "." in s else s


def fmt_rate(hz: float) -> str:
    """A rate as text: "10 MS/s", "115.2 kS/s" (the view's fmt_rate)."""
    for d, u in ((1e9, "GS/s"), (1e6, "MS/s"), (1e3, "kS/s")):
        if hz >= d:
            return f"{_trim(hz / d, 3)} {u}"
    return f"{_trim(hz, 3)} S/s"


def _hz(f: float) -> str:
    """A frequency to four digits: "1 MHz", "32.77 kHz"."""
    v, u = (f / 1e6, "MHz") if f >= 1e6 else (f / 1e3, "kHz") if f >= 1e3 else (f, "Hz")
    return f"{v:.4g} {u}"


def _secs(s: float) -> str:
    """Seconds as text, short: "1.5 s", "2.5 ms", "52 us" (the view's fmt_secs, in ASCII)."""
    v, u = next(((s * f, u) for f, u in ((1, "s"), (1e3, "ms"), (1e6, "us")) if abs(s) * f >= 1), (s * 1e9, "ns"))
    return f"{_trim(v, 3)} {u}" if s else "0 s"


def _characters(u: dict) -> str:
    """The characters of a line's `as_uart`: 'H' 'i', 'A' x5 (one again and again), 0x0a."""
    b = bytes.fromhex(u["hex"])
    said = [f"'{x:c}'" if 0x21 <= x <= 0x7E else f"0x{x:02x}" for x in b]
    if len(set(b)) == 1:
        return said[0] + (f" x{u['count']}" if u["count"] > 1 else "")
    return " ".join(said) + (" ..." if u["count"] > len(b) else "")


REMOTE_HZ = (30e3, 60e3)     # the carriers infrared remotes use


def _time_text(s: float) -> str:
    """A time to three digits: "41.7 ns", "10 us", "1.5 ms"."""
    v, u = ((s, "s") if s >= 1 else (s * 1e3, "ms") if s >= 1e-3 else
            (s * 1e6, "us") if s >= 1e-6 or s <= 0 else (s * 1e9, "ns"))
    return f"{v:.3g} {u}"


def other_lines_text(does: list, buses: bool, to_s: float | None = None) -> list[str]:
    """In words for the command line (Rust's `other_lines::text`): what the lines in no bus do (the part's `other_lines`,
    docs/analysis-format.md §4.3), those that do the same together; where no bus was found (`buses` false) that first,
    and why where it is plain. `to_s`: they were looked at in so many seconds of a long recording alone."""
    if buses:
        out = ["in no bus:"] if does else []
    else:
        out = ["no bus found: no line moves" if does and all(d["does"] == "still" for d in does) else "no bus found"]
    if to_s is not None and out:
        out[0] = f"{out[0].removesuffix(':')} (in the first {_time_text(to_s)}){':' if buses else ''}"
    rows: dict[str, list[str]] = {}
    for d in does:
        if d["does"] == "still":
            what = ("stays high" if d["level"] else "stays low") if "level" in d else f"stays at {d['volts']:.4g} V"
        elif d["does"] == "clock":
            high = " to ".join(f"{x * 1e2:.3g}" for x in d.get("duty_range", [d["duty"]]))
            wave = f"{d['pulses']} pulses in a row at" if "pulses" in d else \
                "a PWM of" if "duty_range" in d else "a steady square wave of"
            what = f"{wave} {_hz(d['freq_hz'])}, high {high} %"
            if "rpm" in d:
                what += f": {d['rpm']:.4g} rpm of a fan of two pulses a turn"
        elif d["does"] == "pulses":
            low = "low " if "low_s" in d else ""
            a, b = (_time_text(x) for x in d.get("low_s", d.get("high_s")))
            what = f"{low}pulses of {a if a == b else f'{a} to {b}'}, at {_hz(d['freq_hz'])}"
        elif d["does"] == "bursts":
            a, b = (_time_text(x) for x in d["burst_s"])
            remote = " (an infrared remote's carrier?)" if REMOTE_HZ[0] <= d["freq_hz"] <= REMOTE_HZ[1] else ""
            what = (f"{d['bursts']} bursts of a wave of {_hz(d['freq_hz'])}{remote}, each "
                    f"{a if a == b else f'{a} to {b}'} long")
        elif d["does"] == "i2s_clocks":
            what = (f"an I2S's clocks, {_hz(d['freq_hz'])} with {d['slot_bits']} bits a slot, and no data: "
                    "its data line silent, or not captured")
        elif d["does"] == "same":
            late = d["late_s"]
            when = f", {_time_text(abs(late))} {'after' if late > 0 else 'before'} it" if late else ""
            what = f"the same as {d['with']}{when}"
        elif d["does"] == "encoder":
            a, b = max(d["steps"]), min(d["steps"])
            ways = f"{a} one way, {b} the other" if b else "all one way"
            what = f"two lines a quarter of a period apart, as a rotary encoder's or a stepper motor's: {a + b} steps, {ways}"
            if "bounce_s" in d:
                what = (f"a rotary encoder: {a + b} steps, {ways}, its contacts bouncing up to "
                        f"{_time_text(d['bounce_s'])}")
        elif d["does"] == "asked":
            a, b = (_time_text(x) for x in d["low_s"])
            who = "a DHT sensor is asked" if d["to"] == "dht" else "1-Wire devices are asked who is there"
            what = f"{who} {d['count']} times (low for {a if a == b else f'{a} to {b}'}), and nothing answers"
        elif d["does"] == "dimmer" and d["part"] == "zero":
            what = f"the zero crossings of the mains, {d['mains_hz']} Hz, a dimmer's gate {d['with']} fired after each"
        elif d["does"] == "dimmer":
            (a, b), power = (_time_text(x) for x in d["delay_s"]), [f"{x * 100:.3g}" for x in d["power"]]
            what = (f"a dimmer's gate, fired {a if a == b else f'{a} to {b}'} after each zero crossing on {d['with']}: "
                    f"{' to '.join(dict.fromkeys(power))} % of the power")
        elif d["does"] == "latch":
            what = (f"a {'low' if d['low'] else 'high'} pulse of {_time_text(d['width_s'])} {d['when']} each transfer on "
                    f"{d['with']}, as a shift register's latch or load: {d['pulses']} of them")
        elif d["does"] == "enable":
            what = (f"{'low' if d['low'] else 'high'} while {d['with']} is busy and only then, {d['count']} times: "
                    "an enable (an RS-485 driver's, a select)"
                    + (f"; let go before the last character is out, {d['early']} times" if d.get("early") else ""))
        elif d["does"] == "flow":
            what = (f"{d['with']} waits while it is {'low' if d['low'] else 'high'}, {d['count']} times: flow control "
                    "(RTS / CTS) or a busy line")
        elif d["does"] == "phases":
            a, b = d["steps"]
            what = {"wave": "one after another, as a stepper motor's four phases (one at a time) or the digits of a "
                            "display",
                    "half": "a stepper motor's four phases, half steps"}.get(
                        d["mode"], "a stepper motor's four phases, full steps")
            ways = f"{a} one way, {b} the other" if b else "all one way"
            what += f": {a + b} steps, {ways}, {d['freq_hz']:.4g} a second"
        elif d["does"] == "ultrasonic" and d["part"] == "trigger":
            what = f"the trigger of an ultrasonic distance sensor, {d['count']} times (its echo: {d['with']})"
        elif d["does"] == "ultrasonic":
            far = "no distance"
            if "last_cm" in d:
                a, b = (f"{x:.3g}" for x in d["distance_cm"])
                far = f"{a if a == b else f'{a} to {b}'} cm, the last {d['last_cm']:.3g} cm"
            none = f", {d['out_of_reach']} times nothing came back" if d["out_of_reach"] else ""
            what = f"the echo of an ultrasonic distance sensor: {far}{none}"
        elif d["does"] == "contact":
            a, b = (_time_text(x) for x in d["held_s"])
            what = (f"a button's or a switch's contact, {d['presses']} times for {a if a == b else f'{a} to {b}'}, "
                    f"bouncing up to {_time_text(d['bounce_s'])}")
        elif d["does"] == "counter":
            a, b = (d["top"], 0) if d["down"] else (0, d["top"])
            what = (f"bit {d['bit']} of a number counted from {a} to {b} ({', '.join(d['of'])}), "
                    f"a step every {_time_text(1 / d['freq_hz'])}")
        elif d["does"] == "keys" and d["part"] == "row":
            what = f"the rows of a key matrix, read {d['freq_hz']:.4g} times a second"
        elif d["does"] == "keys":
            each = []
            for k in d["keys"]:
                a, b = (_time_text(x) for x in k["held_s"])
                each.append(f"the key at {k['row']} {k['presses']} time{'s' if k['presses'] != 1 else ''} for "
                            f"{a if a == b else f'{a} to {b}'}")
            what = f"a column of a key matrix: {', '.join(each)}"
        elif d["does"] == "digits":
            what = "the segments of a display"
            if "digits" not in d:
                what = f"the segments of a digit; it shows {', '.join(repr(x) for x in d['shows'])}"
            elif d["part"] == "digit":
                shows = f"; it shows {', '.join(repr(x) for x in d['shows'])}" if "shows" in d else ""
                what = f"the digits of a display, lit in turn {d['freq_hz']:.4g} times a second{shows}"
        elif d["does"] == "bridge":
            (a, b), n = (_time_text(x) for x in d["dead_s"]), d["both_on"]
            dead = a if a == b else f"{a} to {b}"
            phase = f" (phase {d['phase']} of three)" if "phase" in d else ""
            what = f"the two halves of a bridge{phase}, {_hz(d['freq_hz'])}, both off for {dead} between"
            what += "" if d["on"] else " if on is low (if it is high, both on for that long)"
            what += f", both on {n} time{'s' if n != 1 else ''}" if n else ""
        elif d["does"] == "halls":
            a, b = d["steps"]
            ways = f"{a} one way, {b} the other" if b else "all one way"
            slow, fast = (f"{x:.4g}" for x in d["freq_hz"])
            what = (f"the Hall sensors of a brushless motor ({', '.join(d['order'])} in turn): {a + b} steps, {ways}, "
                    f"{slow if slow == fast else f'{slow} to {fast}'} electrical turns a second")
        elif d["does"] == "steps" and d["part"] == "dir":
            what = f"which way a stepper motor's driver is told to step (its steps: {d['with']})"
        elif d["does"] == "steps":
            a, b = d["steps"]
            what = (f"a stepper motor's steps: {a} with {d['with']} high, {b} with it low, {_hz(d['most_hz'])} at the "
                    "fastest")
        elif d["does"] == "tones":
            a, b = (_hz(x) for x in d["freq_hz"])
            notes = f", the notes {' '.join(d['notes'])}" if "notes" in d else ""
            what = f"a square wave whose frequency changes, {a} to {b}{notes}"
        elif d["does"] == "pdm":
            two = d["channels"] == 2
            of = "two microphones" if two else "a microphone"
            if d["part"] == "clock":
                what = f"the clock of {of} (PDM), {_hz(d['freq_hz'])} ({'their' if two else 'its'} bits: {d['with']})"
            else:
                loud = ", ".join(f"{x:.3g}" for x in d["level_db"])
                what = f"the bits of {of} (PDM), {_hz(d['freq_hz'])}; the sound at {loud} dB"
        elif d["does"] == "servo":
            a, b = (f"{x * 1e3:.3g}" for x in d["high_s"])
            what = f"a servo's pulses of {a if a == b else f'{a} to {b}'} ms, at {_hz(d['freq_hz'])}"
        elif d["does"] == "ppm":
            what = (f"a radio receiver's {len(d['channels_s'])} channels (PPM), at {_hz(d['freq_hz'])}: "
                    + ", ".join(f"{x * 1e3:.3g}" for x in d["channels_s"]) + " ms")
        elif d["does"] == "radio_clock":
            if "time" in d:
                time = f": {d['time']} {d['zone']}, at {d['time_s']:.6g} s"
            else:
                why = "record two minutes" if d["seconds"] < RADIO_S else "no minute whole enough"
                time = f", {d['seconds']} s of it: {why} to read the time"
            what = f"a radio clock's signal ({' or '.join(d['stations'])}){time}"
        elif d["does"] == "fast":
            what = f"{d['changes']} changes, most within 3 samples of the last: capture faster"
        elif d["does"] == "voltage" and d["unit"] == "V" and d["high"] - d["low"] < SMALL_V:
            mid = f"{(d['low'] + d['high']) / 2:.2g}"
            what = (f"{d['low']:.4g} to {d['high']:.4g} V, too small to be taken for a digital signal (a x10 probe the "
                    f"scope was not told of?): --threshold {d['line']}={mid} reads it as one")
        elif d["does"] == "voltage":
            what = f"{d['low']:.4g} to {d['high']:.4g} {d['unit']}, not a digital signal"
        else:
            what = "1 change" if d["changes"] == 1 else f"{d['changes']} changes"
            for level in ("high", "low"):
                if f"{level}_s" in d:
                    a, b = (_time_text(x) for x in d[f"{level}_s"])
                    what += f", {level} for {a if a == b else f'{a} to {b}'}"
            if "pulses" in d:
                (a, b), (x, y) = ([_time_text(t) for t in v] for v in (d.get("low_s") or d["high_s"], d["apart_s"]))
                what = (f"{d['pulses']} {'low ' if 'low_s' in d else ''}pulses of {a if a == b else f'{a} to {b}'}, "
                        f"{x if x == y else f'{x} to {y}'} apart")
            if u := d.get("as_uart"):
                what += f"; read as a UART at {u['baud']} baud: {_characters(u)}"
        rows.setdefault(what, []).append(d["line"])
    told = list(rows.items())
    out += [f"  {', '.join(names)}: {what}" for what, names in told[:MOST_SAID]]
    if len(told) > MOST_SAID:
        out.append(f"  ... {sum(len(names) for _, names in told[MOST_SAID:])} more lines")
    return out


def _label(b: dict) -> str:
    return f"{b['protocol']}({', '.join(f'{r}={line}' for r, line in b['roles'].items())})"


def _counted(n: int, word: str) -> str:
    """`n` things as they are said: "1 error", "2 errors" (the view's plan::counted)."""
    if n == 1 and word.endswith("sses"):
        word = word[:-2]
    elif n == 1 and len(word) >= 4 and word.endswith("s") and not word.endswith(("ss", "us", "is")):
        word = word[:-1]
    return f"{n} {word}"


def text(s: dict) -> list[str]:
    """The summary as the command line prints it (docs/ai-guide.md §2.1); for people (programs read --json)."""
    out = []
    r = s.get("recording")
    if r:
        head = f"{r['file']}: {_g(r['seconds'])} s at {fmt_rate(r['rate_hz'])}, "
        head += _counted(len(r["channels"]), "channels")
        if "part" in r:
            head += f", part {r['part']} of {r['parts']}"
        out.append(head + (", complete" if r["complete"] else ", INCOMPLETE"))
        for x in r["lost"]:
            line = f"  lost after part {x['after_part']}"
            if "ticks" in x:
                line += f": {x['ticks']} ticks ({_g(x['seconds'])} s)"
            if x["stopped"]:
                line += ", stopped there"
            out.append(line + f": {x['reason']}")
        if r.get("lost_more"):
            out.append(f"  ... {r['lost_more']} more {'loss' if r['lost_more'] == 1 else 'losses'}")
    bs = s.get("buses")
    if bs is not None:
        if not bs:
            out += other_lines_text(s.get("other_lines") or [], False, s.get("other_lines_s"))
        pw = max((len(b["protocol"]) for b in bs), default=0)
        said = {"named": "as named"}
        vw = max((len(said.get(b["verdict"], b["verdict"])) for b in bs), default=0)
        for b in bs:
            what = " ".join(f"{k}={v}" for k, v in b["roles"].items())
            p = b["params"] if isinstance(b["params"], dict) else {}
            if isinstance(p.get("baud"), (int, float)) and not isinstance(p.get("baud"), bool):
                what += f" {' / '.join(str(_round(float(x))) for x in p.get('bauds') or [p['baud']])} baud"
            if b["protocol"] == "uart" and (f := _uart_format(p)):
                what += f" {f}"
            if isinstance(p.get("mode"), int) and not isinstance(p.get("mode"), bool):
                what += f" mode {p['mode']}"
            if isinstance(p.get("device"), str):
                what += f" {p['device']}"
            parts = [part_text(d) for d in b.get("devices") or [] if d["device"] != p.get("device")]
            if parts:
                what += f" with {', '.join(parts)}"
            items = [_counted(n, ITEMS.get(k, k)) for k, n in b["items"].items()] or ["no items"]
            tail = f"{', '.join(items)}, {_counted(b['errors'], 'errors')}"
            if b["unread"]:
                tail += f", {b['unread']} unread"
            if b["restored"]:
                tail += f", {b['restored']} restored"
            if b.get("measured"):
                tail += f", last {measured_text(b['measured'])}"
            if b.get("off_usual"):
                tail += f", {_off_usual_text(b['off_usual'])}"
            if b.get("no_answer"):
                tail += f", {_no_answer_text(b['no_answer'])}"
            look = [FOUND.get(f["kind"], f["kind"]) + (f" x{f['count']}" if f["count"] > 1 else "")
                    for f in b.get("findings") or [] if not b.get(FOUND_SAID.get(f["kind"], ""))]
            if look:
                tail += f"; worth a look: {', '.join(look)}"
            out.append(f"{b['protocol']:{pw}}  {said.get(b['verdict'], b['verdict']):{vw}}  {what}  {tail}")
        if bs:
            out += other_lines_text(s.get("other_lines") or [], True, s.get("other_lines_s"))
    q = s.get("quality")
    if q is not None:
        def name(i):
            b = next((b for b in bs or [] if b["claim"] == i), None)
            return _label(b) if b else f"#{i}"
        rate = float(max(r["rate_hz"], 1)) if r else 1.0
        for u in q["undersampled"]:
            out.append(f"quality: {name(u['bus'])}: {u['clock']} too fast for {fmt_rate(u['rate_hz'])}: capture at "
                       f"{fmt_rate(u['least_rate_hz'])} at least, {fmt_rate(u['best_rate_hz'])} best")
        for n in q["noisy"]:
            out.append(f"quality: {name(n['bus'])}: {_trim(n['share'] * 100, 1)} % of {n['line']}'s changes are "
                       f"glitches or ringing")
        for x in q["stopped"]:
            what = "oscillates from" if x.get("oscillating") else "stopped changing at"
            at = f"{what} {_g(x['tick'] / rate)} s" if x["tick"] else "never changed"
            out.append(f"quality: {name(x['bus'])}: {x['line']} {at}")
        if bs and not (q["undersampled"] or q["noisy"] or q["stopped"]):
            out.append("quality: the rate is enough for every clock, no noise, no line stopped")
    v = s.get("verdict")
    if v:
        out.append(f"verdict: {v['ok']} ok, {v['ng']} ng, {v['unchecked']} unchecked, {v['measured']} measured, "
                   f"{v['notices']} notice{'' if v['notices'] == 1 else 's'}")
        for f in v["failed"]:
            out.append(f"  NG  {f['path']}  {f['check']}  {f['capture'] or ''}  {f['reason']}".rstrip())
        if v.get("failed_more"):
            out.append(f"  ... {v['failed_more']} more")
    return out
