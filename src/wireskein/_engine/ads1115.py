"""An ADS1115 or an ADS1015 (a converter of four voltages) on I2C, read from its transactions (as the Rust core's
ads1115.rs): what it is told to measure, and the volts of it, which its range before them gives."""
from __future__ import annotations

RANGES = (6.144, 4.096, 2.048, 1.024, 0.512, 0.256, 0.256, 0.256)     # volts, full scale
INPUTS = ("AIN0 - AIN1", "AIN0 - AIN3", "AIN1 - AIN3", "AIN2 - AIN3", "AIN0", "AIN1", "AIN2", "AIN3")
REGISTERS = ("conversion", "config", "low threshold", "high threshold")
NO_ALERT = 3              # the configuration's lowest bits, as nearly every program leaves them; other chips' are not


def read(txs: list[dict]) -> tuple[dict, list[dict]] | None:
    """(evidence, messages) of one address's transactions, where they work such a converter."""
    out, at, conf = [], None, None
    set_up = results = 0
    for t in txs:
        b = bytes(t["bytes"])
        span = {"s": t.get("start", t.get("s")), "e": t.get("end", t.get("e"))}
        if not t.get("addr_ack", True) or not b:
            continue
        if t["rw"] == "write":
            at = b[0]
            # (four registers of two bytes, and the result is not written)
            if at > 3 or len(b) not in (1, 3) or (len(b) == 3 and at == 0):
                return None
            if len(b) == 1:
                continue
            v = int.from_bytes(b[1:], "big")
            m = {**span, "write": REGISTERS[at], "value": b[1:].hex()}
            if at == 1:
                if v & NO_ALERT != NO_ALERT:
                    return None
                conf, set_up = v, set_up + 1
                again = "" if v & 0x100 else ", again and again"
                m["text"] = f"measure {INPUTS[v >> 12 & 7]}, \u00b1{RANGES[v >> 9 & 7]:.3f} V{again}"
            else:
                m["text"] = f"write {REGISTERS[at]}: {b[1:].hex(' ')}"
            out.append(m)
            continue
        if at is None:
            continue
        if len(b) != 2:
            return None
        v = int.from_bytes(b, "big")
        m = {**span, "read": REGISTERS[at], "value": b.hex(), "text": f"read {REGISTERS[at]}: {b.hex(' ')}"}
        if at == 1:
            conf, m["text"] = v, "ready" if v & 0x8000 else "measuring"
        elif at == 0:
            results += 1
            if conf is not None:
                n, of = v - ((v & 0x8000) << 1), INPUTS[conf >> 12 & 7]
                shown = f"{n * RANGES[conf >> 9 & 7] / 32768:.5f}"
                del m["text"]
                m |= {"values": [{"name": of, "value": float(shown), "unit": "V"}], "text": f"{of} {shown} V"}
        out.append(m)
    if not set_up or not results:
        return None
    return {"set_up": set_up, "results": results}, out
