"""What each line in no bus does (docs/analysis-format.md §4.3; Rust's `other_lines.rs`): a wire that never moves
beside a bus, a clock, an interrupt; and where no bus is read at all, why (nothing moves, a line changes faster than it
was sampled)."""
from __future__ import annotations

import itertools
import math

import numpy as np

from . import beside, copies, counter, drives, matrix, pdm, radio_clock
from .analog import LEAST_SWING_V
from .model import Channel

# The keys of what a line does, of every kind, in the order they are written (Rust's `order::OTHER_LINES`).
ORDER = """line does part with level volts baud hex to count out_of_reach distance_cm last_cm freq_hz duty duty_range rpm
bursts burst_s slot_bits changes as_uart pulses low early high unit high_s low_s apart_s width_s when row presses
bounce_s held_s bit of top down rows keys digits shows on dead_s both_on phase order phases mode steps most_hz
notes channels level_db mains_hz delay_s power late_s channels_s stations seconds time zone time_s minutes""".split()
MOST = 100_000   # the changes of a line looked at, from its first
PERIODS = 5      # a clock: this many periods at least, ...
FEW = (6, 0.02)  # ... or, where each is as the others this nearly, this many (its rises' and its falls')
HELD = 40        # of so many changes at most it is told how long it is high and low
TACHO_HZ = 1000.0        # a fan tells its turns so often at most
ODD = 50         # ... and all but one in so many of them alike
SMALL_SWING_V = 0.05     # a signal of volts too small to be read as digital is told by its two ends from here on
STEADY = 0.02    # a clock's high told as one share: its least and its most this near
SERVO_HZ = (40.0, 60.0)          # pulses so often, ...
SERVO_S = (0.4e-3, 2.6e-3)       # ... each so long: a servo's
PPM_CHANNELS = (4, 12)           # a radio receiver's channels, one after another on a line: so many, ...
PPM_S = (0.7e-3, 2.3e-3)         # ... each told by the time from its pulse to the next, ...
PPM_REST_S = 2.7e-3              # ... then a rest
PPM_PULSE_S = (0.1e-3, 0.6e-3)   # the pulses, of one length
TRIGGER_S = (4e-6, 110e-6)       # an ultrasonic distance sensor (HC-SR04): how long it is triggered, ...
ECHO_LATE_S = (50e-6, 2.5e-3, 100e-6)      # ... how much later its echo starts (all of them so near), ...
ECHO_S = (100e-6, 25e-3)         # ... the shortest echo and the one that says nothing came back; ...
ECHOES = 3                       # ... so many times and more; ...
CM_A_S = 17150.0                 # ... cm for each s of it
BOUNCE_S = (10e-3, 30e-3)        # a contact that bounces: changes this near are of one press or release, those of two
                                 # this far apart, ...
BOUNCES = 60                     # ... so many at most in one, ...
CONTACT = (3, 2)                 # ... so many presses and releases, so many of them bouncing
CLICKS = (24, 0.9, 0.4)         # ... or, of so many changes where they take turns this surely, this share so near
SETTLE_S = (3e-3, 1e-3, 0.3e-3, 0.1e-3)    # a rotary encoder's contacts bounce: changes this near are one, ...
SETTLED = (8, 3.0)               # ... then so many of each line and more, so many times as far apart (the middle one)
ASKED = (("dht", 17.5e-3, 26e-3, 0.25), ("onewire", 470e-6, 520e-6, 2e-3))     # a line at rest high, told low alone: a
                                 # DHT's start or a 1-Wire reset (that long, so far apart and more) nobody answers
PHASES = (8, 8, 0.95, 0.2)       # a stepper motor's four phases: so many lines alike in how often they change at most,
                                 # so many steps, this share of them as they must be; changes this near, of a step, are
                                 # of one
TURN = {s: k for k, s in enumerate((1, 3, 2, 6, 4, 12, 8, 9))}   # where in a turn four lines are, a bit each
BAUDS = (1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 500000, 921600, 1000000)
FEW_PULSES = 64                  # so many pulses of one period after a rest are counted: a word's clocks
OFF = (0.1, 0.015)               # a character's change off its bit's end, in bits: so much, and more each bit
TELLING = 6                      # so many changes in a character, or in those sent one after another: fewer fit a rate
                                 # by chance
ALIKE = 6        # pulses of one length, however far apart: so many; one in so many may be off, by twice at most (an
STRAY = 50       # interrupt while a step is told)
FAST = 16        # of so many changes and more, three in five within three samples of the one before: too fast for the
                 # rate (half are of a line of thin pulses)
BURSTS = (3, 4)  # a wave in bursts: so many and more, of so many periods each and more
PULSES = 0.1     # its high (or its low) this share of the time or less: pulses, told by how long they are
QUARTER = (8, 0.85, 0.75, 0.2)   # two lines a quarter of a period apart: so many changes, this share of them one line's
                                 # and the other's in turn, and this share so near the middle of the two around it
EVEN = (0.4, 0.6, 0.6)           # two steady waves are so only where each is high about half the time, and nearer

SLOTS = (16, 24, 32)             # an I2S's clocks with no data beside: so many bits a slot, two slots to one of WS, ...
SAMPLE_HZ = (8000, 11025, 16000, 22050, 32000, 44100, 48000, 88200, 96000, 176400, 192000)
SAMPLE_OFF = 0.02                # ... WS this near an audio's sample rate, ...
IN_STEP = (0.15, 0.9)            # ... and on the bit clock's edges of one way: this near, in bits, this share of them
TONES = (24, 0.15, 0.9, 1.05)    # a square wave whose frequency changes (a buzzer, a fan's tacho): so many changes,
                                 # each as long as the one before it this near, this share of them; its highest over
                                 # its lowest, at least
NOTE_S = 0.04                    # a note: a frequency kept so long (a fiftieth either way), ...
NOTES = (3, 32, 0.012)           # ... so many of them, those told at most, this near the scale's
SCALE = ("C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B")


def _s(ticks, rate: float) -> float:
    """A time in s, to 0.1 us; a shorter one than 1 us to 1 ns."""
    part = 1e9 if (s := ticks / rate) < 1e-6 else 1e7
    return math.floor(s * part + 0.5) / part


def _ppm(lead, trail, rate: float) -> dict | None:
    """The channels of a radio receiver's line (PPM): frames of as many pulses of one length each, a rest between them;
    each channel's median time."""
    n = min(len(lead), len(trail))
    w = trail[:n] - lead[:n]
    m = float(np.median(w)) if len(w) else 0.0
    if not PPM_PULSE_S[0] * rate <= m <= PPM_PULSE_S[1] * rate or np.any(10 * np.abs(w - m) > max(m, 20)):
        return None
    per = np.diff(lead)
    rests = np.flatnonzero(per > PPM_REST_S * rate)
    frames = [per[a + 1:b] for a, b in zip(rests[:-1], rests[1:])]
    if len(frames) < 2 or not PPM_CHANNELS[0] <= len(frames[0]) <= PPM_CHANNELS[1]:
        return None
    if any(len(f) != len(frames[0]) for f in frames):
        return None
    f = np.stack(frames)
    if f.min() < PPM_S[0] * rate or f.max() > PPM_S[1] * rate:
        return None
    return {"freq_hz": rate * (len(rests) - 1) / float(lead[rests[-1]] - lead[rests[0]]),
            "channels_s": [_s(float(np.median(f[:, k])), rate) for k in range(f.shape[1])]}


def _as_uart(seen, step: int, rate: float) -> dict | None:
    """The characters (8N1, at a usual rate) every change of a line that rests high fits, too few of them or too alike
    for a UART to be claimed: one sent each second, say. Their rate, the first ones and how many."""
    e = seen.tolist()
    for baud in BAUDS:
        bit = rate / baud
        if bit < 6 * step:
            break
        # (run: the changes of the characters sent one after another up to here, whose starts fit the bits as well)
        got, i, most, run = [], 0, 0, 0
        while i < len(e):
            bits, k0, level, j = 0, 0, 0, i + 1
            while j < len(e) and e[j] < e[i] + 9.5 * bit:
                at = (e[j] - e[i]) / bit
                k = math.floor(at + 0.5)
                if k <= k0 or abs(at - k) > OFF[0] + OFF[1] * k + step / bit:
                    break
                bits |= ((1 << k) - (1 << k0)) * level
                k0, level, j = k, 1 - level, j + 1
            if not level or (j < len(e) and e[j] < e[i] + 9.5 * bit):
                break
            got.append((bits | (1 << 10) - (1 << k0)) >> 1 & 0xFF)
            run += j - i
            most = max(most, run)
            at = (e[j] - e[i]) / bit if j < len(e) else math.inf
            if at > 11.5 or abs(at - math.floor(at + 0.5)) > OFF[0] + 10 * OFF[1] + step / bit:
                run = 0
            i = j
        if i >= len(e) and most >= TELLING:
            one = all(x == got[0] for x in got)
            return {"baud": baud, "hex": bytes(got[:1 if one else 16]).hex(), "count": len(got)}
    return None


def _bursts(rises, falls, m: int, step: int, rate: float) -> dict | None:
    """A wave of one period `m`, in bursts with rests between them (an infrared remote's carrier): its frequency, how
    many bursts and how long the shortest and the longest are."""
    per = np.diff(rises)
    rest = per > 2 * m
    if m < 8 * step or np.any(10 * np.abs(per[~rest] - m) > max(m, 10 * step)):
        return None
    ends = np.flatnonzero(rest)
    first, last = np.concatenate(([0], ends + 1)), np.concatenate((ends, [len(rises) - 1]))
    if len(first) < BURSTS[0] or (last - first)[:-1].min() + 1 < BURSTS[1]:
        return None
    # (to its last period's end)
    long = rises[last] - rises[first] + m
    return {"freq_hz": rate * int(np.count_nonzero(~rest)) / float(per[~rest].sum()), "bursts": len(first),
            "burst_s": [_s(int(long[:-1].min()), rate), _s(int(long[:-1].max()), rate)]}


def _logic(c, rate: float) -> dict:
    """A logic line: `still` at a level, a `clock` or a `servo`'s pulses, a radio receiver's channels (`ppm`), a time
    station's seconds (`radio_clock`), `fast` for its rate, or `moves` (so many times)."""
    n = len(c.edges)
    if n == 0:
        return {"line": c.name, "does": "still", "level": int(c.initial)}
    step, seen = max(int(c.step), 1), np.asarray(c.edges[:MOST], np.int64)
    if (d := radio_clock.read(seen, int(c.initial), rate)) is not None:
        return {"line": c.name, **d}
    if (d := _asked(c, rate)) is not None:
        return {"line": c.name, **d}
    rises, falls = seen[int(c.initial)::2], seen[int(c.initial) + 1::2]
    per = np.sort(np.diff(rises))
    if len(per) >= PERIODS or _few_alike(c, step, rate):
        m = int(per[len(per) // 2])
        odd = int(np.count_nonzero(10 * np.abs(per - m) > max(m, 10 * step)))
        if m >= 4 * step and odd * ODD <= len(per):
            span = float(rises[-1] - rises[0])
            highs = falls - rises[:len(falls)]
            high, least, most = int(highs[:len(per)].sum()), int(highs.min()), int(highs.max())
            d = {"line": c.name, "does": "clock", "freq_hz": rate * len(per) / span,
                 "duty": math.floor(high / span * 1e6 + 0.5) / 1e6}
            if (SERVO_HZ[0] <= d["freq_hz"] <= SERVO_HZ[1] and SERVO_S[0] * rate <= least
                    and most <= SERVO_S[1] * rate):
                return {**d, "does": "servo", "high_s": [_s(least, rate), _s(most, rate)]}
            if d["duty"] <= PULSES:
                return {**d, "does": "pulses", "high_s": [_s(least, rate), _s(most, rate)]}
            if d["duty"] >= 1 - PULSES:
                lows = rises[1:] - falls[:len(rises) - 1]
                return {**d, "does": "pulses", "low_s": [_s(int(lows.min()), rate), _s(int(lows.max()), rate)]}
            if drives.a_tacho(c.name) and d["freq_hz"] < TACHO_HZ:
                return {**d, "rpm": float(math.floor(d["freq_hz"] * 30 + 0.5))}
            if most - least > max(STEADY * m, 2 * step):
                d["duty_range"] = [math.floor(min(x / m, 1.0) * 1e4 + 0.5) / 1e4 for x in (least, most)]
            elif n <= 2 * FEW_PULSES and rises[0] > 2 * m:      # (a few, after a rest: a word's clocks, no clock that runs)
                d["pulses"] = (n + 1) // 2
            return d
        d = _bursts(rises, falls, m, step, rate)
        # (five periods, a UART's half: its 'U's)
        us = d is not None and d["burst_s"][1] * d["freq_hz"] < 5.5 and c.initial == 1 and _as_uart(seen, step, rate)
        if d is not None and not us:
            return {"line": c.name, "does": "bursts", **d}
    for k in (int(c.initial), 1 - int(c.initial)):      # (its pulses high, or low)
        if (d := _ppm(seen[k::2], seen[k + 1::2], rate)) is not None:
            return {"line": c.name, "does": "ppm", **d}
    gaps = np.sort(np.diff(seen))
    fast = n >= FAST and int(gaps[len(gaps) * 3 // 5]) <= 3 * step
    d = {"line": c.name, "does": "fast" if fast else "moves", "changes": n}
    if not fast and c.initial == 1 and (u := _as_uart(seen, step, rate)):
        d["as_uart"] = u
    elif not fast and (p := _alike_pulses(seen, int(c.initial), step, rate)):
        d |= p
    elif not fast and n <= HELD:
        for k, first in (("high_s", int(c.initial)), ("low_s", 1 - int(c.initial))):
            runs = np.diff(seen)[first::2]
            if len(runs):
                d[k] = [_s(int(runs.min()), rate), _s(int(runs.max()), rate)]
    return d


def _few_alike(c, step: int, rate: float) -> bool:
    """Whether a line changes a few times only, each period as the others: a light that blinks, once a second."""
    e = np.asarray(c.edges[:MOST], np.int64)
    per = e[2:] - e[:-2]
    if len(per) < FEW[0] or per.max() - per.min() > max(FEW[1] * per.min(), 2 * step):
        return False
    return not (int(c.initial) == 1 and _as_uart(e, step, rate))


def _alike_pulses(seen, initial: int, step: int, rate: float) -> dict | None:
    """Pulses of one length that come as they please: a flow meter's, a wheel's, the steps told a motor's driver. How
    many, how long (the shortest and the longest; high ones, or low), and the times from each to the next."""
    best = None
    for low in (False, True):
        e = seen[int((initial == 1) != low):]
        n = len(e) // 2
        if n < ALIKE:
            continue
        long = e[1:2 * n:2] - e[:2 * n:2]
        m = float(np.median(long))
        off = np.abs(long - m) > max(0.1 * m, 2 * step)
        if (m >= 3 * step and STRAY * np.count_nonzero(off) <= n and np.all((2 * long >= m) & (long <= 2 * m))
                and (best is None or m < best[0])):
            best = m, low, long, np.diff(e[:2 * n:2])
    if best is None:
        return None
    _, low, long, apart = best
    ends = [[_s(int(v.min()), rate), _s(int(v.max()), rate)] for v in (long, apart)]
    return {"pulses": len(long), "low_s" if low else "high_s": ends[0], "apart_s": ends[1]}


def _ultrasonic(trigger, echo, rate: float) -> dict | None:
    """An ultrasonic distance sensor's trigger and its echo: a pulse of the one, and after a while that is always the
    same one of the other, as long as the sound took there and back. How often, how far (the least, the most, the last;
    in cm) and how often nothing came back."""
    def of(c):
        e = np.asarray(c.edges[:MOST], np.int64)[int(c.initial):]
        return e[:len(e) // 2 * 2].reshape(-1, 2)
    t, e, step = of(trigger), of(echo), max(int(trigger.step), int(echo.step), 1) / rate
    if len(t) < ECHOES or len(e) < ECHOES:
        return None
    wide, long = (t[:, 1] - t[:, 0]) / rate, (e[:, 1] - e[:, 0]) / rate
    if wide.min() < TRIGGER_S[0] - step or wide.max() > TRIGGER_S[1] + step or long.min() < ECHO_S[0]:
        return None
    # (each echo after a trigger of its own; the first may be of one before the recording)
    n = np.searchsorted(t[:, 1], e[:, 0], side="right")
    own = n > 0
    own[1:] &= e[:-1, 0] < t[n[1:] - 1, 0]
    late, got = (e[own, 0] - t[n[own] - 1, 1]) / rate, long[own]
    if (len(got) < ECHOES or len(got) + 1 < len(e) or len(got) < 0.8 * (len(t) - 1) or late.min() < ECHO_LATE_S[0]
            or late.max() > ECHO_LATE_S[1] or late.max() - late.min() > ECHO_LATE_S[2] + 2 * step):
        return None
    cm = [math.floor(s * CM_A_S * 10 + 0.5) / 10 for s in got.tolist() if s < ECHO_S[1]]
    return {"does": "ultrasonic", "count": len(got), "out_of_reach": len(got) - len(cm),
            **({"distance_cm": [min(cm), max(cm)], "last_cm": cm[-1]} if cm else {})}


def _contact(c, rate: float) -> dict | None:
    """A button's or a switch's contact, that bounces: each press and release several changes close together, that end
    at the other level. How many presses, how long the longest bounce is, how long it was held."""
    e = np.asarray(c.edges, np.int64)
    if not len(e) or len(e) > MOST:
        return None
    all_ = np.split(e, np.flatnonzero(np.diff(e) >= BOUNCE_S[0] * rate) + 1)
    if (len(all_) < CONTACT[0] or any(len(x) % 2 == 0 or len(x) > BOUNCES for x in all_)
            or sum(len(x) > 1 for x in all_) < CONTACT[1]
            or any(b[0] - a[-1] < BOUNCE_S[1] * rate for a, b in zip(all_, all_[1:]))):
        return None
    held = [int(b[0] - a[0]) for a, b in zip(all_[::2], all_[1::2])]
    return {"does": "contact", "changes": len(e), "presses": (len(all_) + 1) // 2,
            "bounce_s": _s(max(int(x[-1] - x[0]) for x in all_), rate),
            "held_s": [_s(min(held), rate), _s(max(held), rate)]}


def _phases(lines, rate: float) -> dict | None:
    """Four lines as the phases of a stepper motor: one after another in a ring, alone (`wave`), two at a time (`full`)
    or both in turn (`half`). The lines in the ring's order, the way most steps go; the steps that way and back, and how
    many a second."""
    t = sorted((int(e), 1 << k) for k, c in enumerate(lines) for e in c.edges[:MOST])
    gaps = sorted(b[0] - a[0] for a, b in zip(t, t[1:]))
    if not gaps:
        return None
    near = PHASES[3] * gaps[len(gaps) * 3 // 4]
    states, at, last = [sum((int(c.initial) & 1) << k for k, c in enumerate(lines))], [], None
    for e, bit in t:
        if last is None or e - last > near:
            states.append(states[-1])
            at.append(e)
        states[-1] ^= bit
        last = e
    if len(states) < PHASES[1]:
        return None
    for ring in ((0, 1, 2, 3), (0, 1, 3, 2), (0, 2, 1, 3)):
        places = [TURN.get(sum((s >> r & 1) << k for k, r in enumerate(ring))) for s in states]
        for mode, by, odd in (("half", 1, None), ("wave", 2, 0), ("full", 2, 1)):
            by_step = [(b - a + 4) % 8 - 4 for a, b in zip(places, places[1:])
                       if a is not None and b is not None and odd in (None, a % 2)]
            on, back = by_step.count(by), by_step.count(-by)
            if on + back < PHASES[2] * (len(states) - 1) or len(set(places) - {None}) < 8 // by:
                continue
            order = (ring[0], *ring[:0:-1]) if back > on else ring          # (in the order it turns)
            apart = sorted(b - a for a, b in zip(at, at[1:]))
            return {"does": "phases", "phases": [lines[k].name for k in order], "mode": mode,
                    "freq_hz": rate / apart[len(apart) // 2], "steps": [max(on, back), min(on, back)]}
    return None


def _fours(lines):
    """The sets of four lines alike in how often they change."""
    for i, a in enumerate(lines):
        n = len(a.edges)
        rest = [c for c in lines[i + 1:] if abs(len(c.edges) - n) <= max(0.1 * n, 2)]
        if n >= 4 and len(rest) < PHASES[0]:
            yield from ((a, *x) for x in itertools.combinations(rest, 3))


def _sampled(of, slow) -> bool:
    """Whether `slow` is `of` sampled more slowly (the same signal recorded at two rates, to compare them): its changes
    on a grid of time, not one apart each, and each where the other line's level is first another on that grid."""
    e, x = np.asarray(slow.edges, np.int64), np.asarray(of.edges, np.int64)
    d = np.diff(e)
    grid = int(np.gcd.reduce(d)) if len(d) else 0
    if grid < 2 or (d == d[0]).all():
        return False
    at, n = np.unique(x + (e[0] - x) % grid, return_counts=True)
    seen = at[n % 2 == 1]
    # (one more may be too near the end to be seen)
    return len(e) <= len(seen) <= len(e) + 1 and bool((seen[:len(e)] == e).all())


def _encoder(a, b, steady: bool = False) -> tuple[int, int] | None:
    """The steps one way and the other of two lines a quarter of a period apart, as a rotary encoder's are; None where
    they are not. `steady`: both are a steady wave, a PWM's as likely."""
    ea, eb = np.asarray(a.edges[:MOST], np.int64), np.asarray(b.edges[:MOST], np.int64)
    if min(len(ea), len(eb)) * 2 < QUARTER[0]:
        return None
    t = np.concatenate((ea, eb))
    of_b = np.concatenate((np.zeros(len(ea), bool), np.ones(len(eb), bool)))[np.argsort(t, kind="stable")]
    t = np.sort(t)
    turn = of_b[1:] != of_b[:-1]
    if len(t) < QUARTER[0] or np.count_nonzero(turn) < QUARTER[1] * len(turn):
        return None
    # (one line's changes all exactly as far apart: nothing turned by hand)
    steady = steady or any((np.diff(e) == e[1] - e[0]).all() for e in (ea, eb))
    # (a change between two of the other line's, near the middle of them: two halves of a bridge change together)
    g = np.diff(t)
    amid = turn[1:] & turn[:-1]
    near = np.minimum(g[1:], g[:-1])[amid] >= (EVEN[2] if steady else QUARTER[3]) * np.maximum(g[1:], g[:-1])[amid]
    # (one turned by hand rests at each click, a few steps from the last)
    clicks = not steady and len(t) >= CLICKS[0] and np.count_nonzero(turn) >= CLICKS[1] * len(turn)
    if np.count_nonzero(near) < (CLICKS[2] if clicks else QUARTER[2]) * len(near):
        return None
    if _sampled(a, b) or _sampled(b, a):
        return None
    n = np.arange(1, len(t) + 1)
    la = (int(a.initial) + np.cumsum(~of_b)) % 2
    lb = (int(b.initial) + n - np.cumsum(~of_b)) % 2
    # (after its change a line is as the other, or not: which one leads)
    ahead = np.where(of_b, la == lb, la != lb)
    return int(np.count_nonzero(ahead)), int(np.count_nonzero(~ahead))


def _settled(c, near: float) -> tuple[Channel, int]:
    """A line whose changes nearer than so much are one, or none where they end at the level they began at; and the
    longest such bounce."""
    e = np.asarray(c.edges[:MOST], np.int64)
    first = np.flatnonzero(np.concatenate(([True], np.diff(e) >= near)))
    n = np.diff(np.concatenate((first, [len(e)])))
    return Channel(c.name, c.initial, e[first[n % 2 == 1]]), int((e[first + n - 1] - e[first]).max())


def _bouncing_encoder(a, b, rate: float) -> dict | None:
    """A rotary encoder whose contacts bounce, read as its changes settle: its steps, and the longest bounce."""
    for s in SETTLE_S:
        (x, long), (y, long_y) = _settled(a, s * rate), _settled(b, s * rate)
        if min(len(x.edges), len(y.edges)) < SETTLED[0]:
            continue
        gaps = np.diff(np.sort(np.concatenate((x.edges, y.edges))))
        if (float(np.median(gaps)) >= SETTLED[1] * s * rate and (n := _encoder(x, y))
                and not _sampled(a, b) and not _sampled(b, a)):
            return {"steps": n, "bounce_s": _s(max(long, long_y), rate)}
    return None


def _asked(c, rate: float) -> dict | None:
    """A sensor asked again and again, and no answer on the line: a DHT's start, a 1-Wire reset."""
    e, step = [int(x) for x in c.edges[:MOST]], max(int(c.step), 1)
    if not c.initial or len(e) < 4 or len(e) % 2:
        return None
    low = [b - a for a, b in zip(e[::2], e[1::2])]
    apart = min(b - a for a, b in zip(e[1::2], e[2::2]))
    for to, least, most, far in ASKED:
        if least * rate - step <= min(low) and max(low) <= most * rate + step and apart >= far * rate:
            return {"does": "asked", "to": to, "count": len(low), "low_s": [_s(min(low), rate), _s(max(low), rate)]}
    return None


def _i2s_clocks(bit, ws, f: float, fs: float, rate: float) -> int | None:
    """The bits a slot of an I2S whose bit clock (of the frequency `f`) and WS (`fs`) two steady lines are, or None."""
    slot = next((n for n in SLOTS if abs(f / fs / (2 * n) - 1) < 0.5 / (2 * n)), None)
    if slot is None or all(abs(fs / x - 1) > SAMPLE_OFF for x in SAMPLE_HZ):
        return None
    e = np.asarray(bit.edges[:MOST], np.int64)
    w = np.asarray(ws.edges[:MOST], np.int64)
    w = w[(w > e[1]) & (w < e[-2])]
    near = max(IN_STEP[0] * rate / f, float(max(bit.step, 1)))
    for way in (e[::2], e[1::2]):
        k = np.clip(np.searchsorted(way, w), 1, len(way) - 1)
        off = np.minimum(np.abs(way[k] - w), np.abs(w - way[k - 1]))
        if len(w) and np.count_nonzero(off <= near) >= IN_STEP[1] * len(w):
            return slot
    return None


def _voltage(name: str, unit: str, low: float, high: float) -> dict:
    """What a voltage no digital line was made of does: `still` at a level, or a `voltage` between two."""
    # (a current of a few µA, a charge of some mAh are not nothing: another unit's to four digits)
    def r(v):
        return math.floor(v * 100 + 0.5) / 100 if unit == "V" else float(f"{v:.3e}")
    # (a signal from zero up, too small to be read as digital: a probe's x10 that nobody told the scope of)
    small = low <= high / 3 and high - low >= SMALL_SWING_V
    if unit == "V" and high - low < LEAST_SWING_V and not small:
        return {"line": name, "does": "still", "volts": r((low + high) / 2)}
    return {"line": name, "does": "voltage", "low": r(low), "high": r(high), "unit": unit}


def _same(c, lines, used: set, rate: float) -> dict | None:
    """A line of a bus recorded at a second place (after a level shifter, a clock handed back): which, and how much
    later it changes there."""
    if len(c.edges) < copies.FEWEST:
        return None
    for x in lines:
        if x.name in used and (late := copies.lag(x, c)) is not None:
            return {"line": c.name, "does": "same", "with": x.name, "late_s": round(late / rate, 10)}
    return None


def _tones(c, rate: float) -> dict | None:
    """A square wave whose frequency changes: a buzzer's tune or siren, a fan's tacho as it speeds up. The lowest and
    the highest, and the notes where they are the scale's (A4 at 440 Hz)."""
    e, step = [int(x) for x in c.edges[:MOST]], max(int(c.step), 1)
    g = [b - a for a, b in itertools.pairwise(e)]
    if len(g) < TONES[0]:
        return None
    like = [abs(b - a) <= max(TONES[1] * max(a, b), 2 * step) for a, b in itertools.pairwise(g)]
    if sum(like) < TONES[2] * len(like) or sorted(g)[len(g) // 2] < 3 * step:
        return None
    twice = [e[k + 4] - e[k] for k in range(len(g) - 3) if like[k] and like[k + 1] and like[k + 2]]
    if not twice or max(twice) < TONES[3] * min(twice):
        return None
    d = {"does": "tones", "changes": len(c.edges), "freq_hz": [2 * rate / max(twice), 2 * rate / min(twice)]}
    kept, k = [], 0
    while k + 2 < len(e):
        first, j = e[k + 2] - e[k], k + 1
        while j + 2 < len(e) and abs(e[j + 2] - e[j] - first) <= max(first / 50, 2 * step):
            j += 1
        # (the edges from k to j + 1 are its own)
        if e[j + 1] - e[k] >= NOTE_S * rate:
            kept.append((j + 1 - k) / 2 * rate / (e[j + 1] - e[k]))
        k = j + 1
    names = []
    for f in kept:
        n = math.floor(12 * math.log2(f / 440) + 0.5)
        if abs(f / (440 * 2 ** (n / 12)) - 1) > NOTES[2]:
            break
        names.append(f"{SCALE[(n + 9) % 12]}{4 + (n + 9) // 12}")
    if len(names) == len(kept) >= NOTES[0] and len(set(names)) > 1:
        d["notes"] = names[:NOTES[1]]
    return d


def _microphone(clock, data, rate: float) -> dict | None:
    """The bits of a microphone (`pdm`) on the clock beside."""
    m = pdm.read(clock.edges, data.edges, data.initial, rate)
    return m and {"does": "pdm", "freq_hz": m[0], "channels": len(m[1]), "level_db": m[1]}


def of(cap, claims: list = ()) -> list[dict]:
    """What the lines of a part that no claim has do, one entry a line, its voltages too (those a logic line was made of
    are told by it)."""
    used = {line for c in claims for line in c["roles"].values()}
    rate = float(cap.rate)
    out = [_same(c, cap.channels, used, rate) or _logic(c, rate) for c in cap.channels if c.name not in used]
    free = {c.name: c for c in cap.channels if c.name not in used}
    entry = {d["line"]: d for d in out}
    own = [free[d["line"]] for d in out if d["does"] in ("still", "pulses", "moves", "clock", "servo", "fast")]
    for d in matrix.find(own, rate):
        entry[d["line"]].clear()
        entry[d["line"]].update(d)
    for d in drives.find([c for c in own if entry[c.name]["does"] not in ("still", "keys", "digits")], rate):
        entry[d["line"]].clear()
        entry[d["line"]].update(d)
    apart = ("pulses", "moves", "clock", "servo", "fast")
    for d in counter.find([c for c in own if entry[c.name]["does"] in apart], rate):
        entry[d["line"]].clear()
        entry[d["line"]].update(d)
    told = {d["line"]: d for d in out if d["does"] == "moves" or EVEN[0] <= d.get("duty", 0) <= EVEN[1]}
    for k, x in enumerate(a := list(told)):
        for y in a[k + 1:]:
            steady = "duty" in told[x] and "duty" in told[y]
            if "with" not in told[x] and "with" not in told[y] and (n := _encoder(free[x], free[y], steady)):
                for me, other, steps in ((x, y, n), (y, x, n[::-1])):
                    changes = len(free[me].edges)
                    told[me].clear()
                    told[me].update(line=me, does="encoder", changes=changes, steps=list(steps), **{"with": other})
    for x in out:
        for y in out:
            shared = x.get("part") == "trigger"                     # (one trigger may be of several sensors)
            if x is not y and (shared or x["does"] in apart) and y["does"] in apart and (
                    d := _ultrasonic(free[x["line"]], free[y["line"]], rate)):
                a, b = x["line"], y["line"]
                for me, part, line, other in ((x, "trigger", a, b), (y, "echo", b, a))[shared:]:
                    me.clear()
                    me.update(line=line, **d, part=part, **{"with": other})
    entry = {d["line"]: d for d in out}
    for four in _fours([free[d["line"]] for d in out if d["does"] in apart or d["does"] == "encoder"]):
        if all(entry[c.name]["does"] != "phases" for c in four) and (d := _phases(four, rate)):
            for c in four:
                entry[c.name].clear()
                entry[c.name].update(line=c.name, **d)
    for x in out:
        if x["does"] != "clock" or pdm.clock(free[x["line"]].edges, rate) is None:
            continue
        for y in out:
            if y["does"] == "moves" and (d := _microphone(free[x["line"]], free[y["line"]], rate)):
                a, b = x["line"], y["line"]
                for me, part, line, other in ((x, "clock", a, b), (y, "data", b, a)):
                    me.clear()
                    me.update(line=line, **d, part=part, **{"with": other})
                break
    free_yet = [d for d in out if d["does"] == "moves" and "as_uart" not in d]
    for k, x in enumerate(free_yet):
        for y in free_yet[k + 1:]:
            if x["does"] == y["does"] == "moves" and (d := _bouncing_encoder(free[x["line"]], free[y["line"]], rate)):
                a, b = x["line"], y["line"]
                for me, line, other, steps in ((x, a, b, d["steps"]), (y, b, a, d["steps"][::-1])):
                    me.clear()
                    me.update(line=line, does="encoder", changes=len(free[line].edges), steps=list(steps),
                              bounce_s=d["bounce_s"], **{"with": other})
    for d in out:
        if d["does"] == "moves" and "as_uart" not in d and (
                c := _contact(free[d["line"]], rate) or ("pulses" not in d and _tones(free[d["line"]], rate))):
            line = d["line"]
            d.clear()
            d.update(line=line, **c)
    if all(d["does"] in ("still", "clock") for d in out):
        clocks = sorted((d for d in out if EVEN[0] <= d.get("duty", 0) <= EVEN[1]), key=lambda d: -d["freq_hz"])
        for k, x in enumerate(clocks):
            for y in clocks[k + 1:]:
                if x["does"] == y["does"] == "clock" and (n := _i2s_clocks(
                        free[x["line"]], free[y["line"]], x["freq_hz"], y["freq_hz"], float(cap.rate))):
                    fs, both = y["freq_hz"], (x["line"], y["line"])
                    for d, me, other in ((x, *both), (y, *both[::-1])):
                        d.clear()
                        d.update(line=me, does="i2s_clocks", freq_hz=fs, slot_bits=n, **{"with": other})
    own = [free[d["line"]] for d in out if d["does"] in (*apart, "contact", "tones")]
    for d in beside.find(own, [c for c in cap.channels if c.name in used], rate):
        entry[d["line"]].clear()
        entry[d["line"]].update(d)
    names = {c.name for c in cap.channels}
    for a in cap.analog:
        if a.name not in names and (v := a.volts()) is not None and not np.isnan(v).all():
            out.append(_voltage(a.name, a.unit, float(np.nanmin(v)), float(np.nanmax(v))))
    at = {k: i for i, k in enumerate(ORDER)}
    return [dict(sorted(d.items(), key=lambda kv: at.get(kv[0], len(at)))) for d in out]
