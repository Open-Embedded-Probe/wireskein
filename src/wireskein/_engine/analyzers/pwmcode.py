"""Lines whose bits are highs of two widths at one pace: DShot (a flight controller's command to a motor's driver)
and the codes of cheap radio remotes and sensors (433 MHz: EV1527, PT2262 and their kind)."""
from __future__ import annotations

import numpy as np

from .. import pulsecode as pc
from ..stack import Node, Stream

EVIDENCE_BITS = 8.0
PACE = 0.2                # a bit's period within this share of the one before it
SHORT_MAX, LONG_MIN = 0.42, 0.58     # a 0's high, this share of the bit at most; a 1's at least

DSHOT_BIT_S = {150: 6.67e-6, 300: 3.33e-6, 600: 1.67e-6, 1200: 0.833e-6}
DSHOT_RATE = 0.08         # the bit within this share of a rate's
DSHOT_SAMPLES = 4.0       # samples a bit at least
DSHOT_SAME = 20           # frames of one value count as so many at most

OOK_BIT_S = (0.25e-3, 6e-3)
OOK_BITS = (12, 66)       # a code's bits
OOK_REGULAR = 4           # so many bits over and over are none
OOK_ALIKE = (0.16, 0.9)    # the 0s' highs alike and the 1s', within this share of the bit: so many of them at least
OOK_REST = 2.5            # the low after a code, this many bits at least
CODED_PULSES = 24         # this many pulses at one pace, their widths of two kinds: bits of a pulse's width


def paced(st: np.ndarray, w: np.ndarray, least: int) -> list[tuple[int, int, float]]:
    """The runs of `least` pulses and more at one pace: (first, end, period), the period of the last to the next pulse
    none of them."""
    if len(st) <= least:
        return []
    per = np.diff(st).astype(np.float64)
    near = np.abs(per[1:] / np.maximum(per[:-1], 1) - 1) < PACE
    cut = np.concatenate(([0], np.flatnonzero(~near) + 1, [len(per)]))
    return [(int(a), int(z), float(np.median(per[a:z]))) for a, z in zip(cut[:-1], cut[1:]) if z - a >= least]


def coded(st: np.ndarray, w: np.ndarray, bits: float) -> bool:
    """Whether nearly all the pulses of a line come at one pace, under `bits` of its time apart, with highs (or lows) of
    two widths: a code of pulses' widths, which a UART's characters of a few values look like."""
    if len(st) < CODED_PULSES:
        return False
    per = np.diff(st).astype(np.float64)
    p = float(np.median(per))
    inside = per < 2 * p
    if not p < bits or np.mean(np.abs(per[inside] / p - 1) < PACE / 2) < 0.95 or np.mean(inside) < 0.8:
        return False
    x = w[:-1][inside] / p
    short, long = np.mean(x < SHORT_MAX), np.mean(x > LONG_MIN)
    return short + long > 0.95 and min(short, long) >= 0.1


class DshotPlugin:
    """DShot: 16 bits a frame - 11 of throttle, one asking for telemetry, four of a checksum - at 150, 300, 600 or 1200
    kbit/s, a 1's high three quarters of the bit and a 0's three eighths."""
    name = "dshot"
    consumes = ("line",)

    def run(self, c, ch, g):
        rate = float(c.cap.rate)
        st, w = pc.pulses(ch, c.cap.n_samples, 1)
        if ch.initial != 0 or len(st) < 16:
            return []
        per = np.diff(st).astype(np.float64)
        bit = float(np.median(per))
        kbit = next((k for k, s in DSHOT_BIT_S.items() if abs(bit / rate / s - 1) < DSHOT_RATE), None)
        if kbit is None or bit < DSHOT_SAMPLES:
            return []
        cut = np.concatenate(([0], np.flatnonzero(per > 2 * bit) + 1, [len(st)]))
        rows, seen = [], 0
        for k, (a, z) in enumerate(zip(cut[:-1].tolist(), cut[1:].tolist())):
            if z - a != 16:
                seen += 0 < k < len(cut) - 2            # (one the recording cuts is no other thing)
                continue
            seen += 1
            v = int("".join("1" if x > 0.56 * bit else "0" for x in w[a:z].tolist()), 2)
            x = v >> 4
            rows.append({"s": int(st[a]), "e": int(st[z - 1]) + int(bit + 0.5), "value": f"{v:04x}", "throttle": x >> 1,
                         "telemetry": bool(x & 1), "ok": (x ^ x >> 4 ^ x >> 8) & 15 == v & 15})
        good = [r for r in rows if r["ok"] and r["value"] != "0000"]
        if not good:
            return []
        info = 4 * len({r["value"] for r in good}) + min(len(good), DSHOT_SAME)
        ok = sum(r["ok"] for r in rows)
        score = ok / seen * (1 - 0.5 ** (info / EVIDENCE_BITS))
        return [Node("dshot", {"rate": kbit}, {"data": ch.name}, Stream("dshot.frames", rows),
                     {"frames": len(rows), "checksum_ok": ok, "bit_s": bit / rate}, layer_score=score, total=score)]


def _regular(bits: str) -> bool:
    """A few bits over and over: something turning, no code."""
    return any(bits[k:] == bits[:-k] for k in range(1, OOK_REGULAR + 1))


class OokPlugin:
    """A radio remote's code (a 433 MHz receiver's output, a transmitter's input): bits at one pace, a high of a quarter
    or a third of the bit a 0 and one of three quarters or two thirds a 1, then a short pulse and a long low, the whole
    sent several times over."""
    name = "ook"
    consumes = ("line",)

    def run(self, c, ch, g):
        rate = float(c.cap.rate)
        st, w = pc.pulses(ch, c.cap.n_samples, 1)
        rows = []
        for a, z, p in paced(st, w, OOK_BITS[0]):
            if not OOK_BIT_S[0] * rate <= p <= OOK_BIT_S[1] * rate:
                continue
            # (the pulse after the last bit is the pause's, but where the bits are then no whole number of fours)
            last = z + ((z - a) % 4 == 3)
            x = w[a:last] / p
            if not OOK_BITS[0] <= last - a <= OOK_BITS[1] or np.any((x >= SHORT_MAX) & (x <= LONG_MIN)):
                continue
            # (no low after it: cut out of something longer, or noise at once behind a code sent before)
            rests = z + 1 >= len(st) or st[z + 1] - st[z] >= OOK_REST * p
            bits = "".join("1" if v > 0.5 else "0" for v in x)
            if "0" not in bits or "1" not in bits:
                continue
            rows.append({"s": int(st[a]), "e": int(st[last - 1]) + int(p + 0.5), "bits": last - a, "data": bits,
                         "value": format(int(bits, 2), f"0{(last - a + 3) // 4}x"), "bit_ticks": p, "rests": rests,
                         "highs": x})
        sent = {r["data"] for r in rows if r["rests"]}
        rows = [r for r in rows if r.pop("rests") or r["data"] in sent]
        # (a code the recording cuts is no other code)
        full = max((r["bits"] for r in rows), default=0)
        rows = [r for k, r in enumerate(rows) if r["bits"] == full or 0 < k < len(rows) - 1]
        # (a motor's PWM goes through every width: a few of its periods may look like a code, and again a turn later)
        if not rows or pc.few(np.concatenate([r.pop("highs") for r in rows]), 2, 1.0, OOK_ALIKE[0]) < OOK_ALIKE[1]:
            return []
        rows = [r for r in rows if not _regular(r["data"])]
        count: dict = {}
        for r in rows:
            count[r["data"]] = count.get(r["data"], 0) + 1
        again = [r for r in rows if count[r["data"]] > 1]
        if not again:
            return []
        info = sum(3 + r["bits"] / 8 for r in again)
        score = len(again) / len(rows) * (1 - 0.5 ** (info / EVIDENCE_BITS))
        bit = float(np.median([r.pop("bit_ticks") for r in rows]))
        return [Node("ook", {"bits": again[0]["bits"], "bit_s": bit / rate}, {"data": ch.name},
                     Stream("ook.frames", rows), {"frames": len(rows), "repeated": len(again)},
                     layer_score=score, total=score)]
