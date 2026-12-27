"""What a radio clock's receiver puts out (docs/analysis-format.md §4.3, `radio_clock`; Rust's `radio_clock.rs`, where
the rules are told): DCF77, MSF, JJY, WWVB. The line may be either way about."""
from __future__ import annotations

import datetime

LEAST, SHARE = 12, 0.8           # seconds at least; the share with an edge at the start, and keyed as a station's
NEAR_S, FLASH_S = 0.06, 0.03     # an edge this near a second from the one before starts the next; shorter is noise
CHANGES, FEW = 40, 0.5           # changes a second at most, and at least (fewer: at rest, or the rate was not given)
MARKS, STRAY = 2, 20             # a JJY's or a WWVB's marks seen; stray ones there may be, one in so many seconds
LONG = 0.03                      # a second on so long is no DCF77's nor MSF's: this share of them at most
# the digits' bits as sent, the least first or the greatest
UP = (1, 2, 4, 8, 10, 20, 40, 80)
DOWN = UP[::-1]
FIELD = (40, 20, 10, 0, 8, 4, 2, 1)     # JJY's and WWVB's bits: a place between two digits, never set


def _times_on(edges: list[int], initial: int, up: bool, rate: float) -> list[list[int]]:
    flash, out = int(FLASH_S * rate), []
    skip = int((initial == 1) == up)
    for a, b in zip(edges[skip::2], edges[skip + 1::2]):
        if out and a - out[-1][1] < flash:
            out[-1][1] = b
        else:
            out.append([a, b])
    return [p for p in out if p[1] - p[0] >= flash]


def _seconds(on, rate: float) -> list[tuple[float, bool, list[bool]]]:
    """The seconds: each its start, whether an edge starts it, and the line at so many tenths and a half into it."""
    best = []
    for first in range(min(len(on), 5)):
        at = [(float(on[first][0]), True)]
        for a, _ in on[first + 1:]:
            last = at[-1][0]
            d = (a - last) / rate
            n = int(d + 0.5)
            if n < 1 or abs(d - n) > NEAR_S:
                continue
            at += [(last + rate * k, False) for k in range(1, n)] + [(float(a), True)]
        if sum(s for _, s in at) > sum(s for _, s in best):
            best = at
    out, j = [], 0
    for at, starts in best:
        lv = []
        for k in range(10):
            t = at + (k + 0.5) / 10 * rate
            while j < len(on) and on[j][1] < t:
                j += 1
            lv.append(j < len(on) and on[j][0] <= t)
        out.append((at, starts, lv))
    return out


class _No(Exception):
    """Not a whole minute, or not its bits."""


def _or_none(read):
    def of(*a):
        try:
            return read(*a)
        except _No:
            return None
    return of


def _bits(s, first: int, read):
    def bit(k: int) -> int:
        if not 0 <= first + k < len(s):
            raise _No
        return int(read(s[first + k][2]))
    return bit


def _number(bit, first: int, weights) -> int:
    set_ = [w for k, w in enumerate(weights) if bit(first + k)]
    if sum(w for w in set_ if w < 10) > 9:
        raise _No
    return sum(set_)


def _ones(bit, first: int, last: int) -> int:
    return sum(bit(k) for k in range(first, last + 1))


def _when(ok: bool, year: int, month: int, day: int, hour: int, minute: int, week: int | None = None):
    try:
        t = datetime.datetime(2000 + year, month, day, hour, minute)
    except ValueError:
        raise _No from None
    if not ok or year > 99 or (week is not None and week != t.isoweekday() % 7):
        raise _No
    return t


@_or_none
def _dcf77(s, end: int):
    b = _bits(s, end - 60, lambda on: on[1])
    ok = b(20) and b(17) != b(18) and not (_ones(b, 21, 28) % 2 or _ones(b, 29, 35) % 2 or _ones(b, 36, 58) % 2)
    return _when(ok, _number(b, 50, UP), _number(b, 45, UP[:5]), _number(b, 36, UP[:6]), _number(b, 29, UP[:6]),
                 _number(b, 21, UP[:7]), _number(b, 42, UP[:3]) % 7), "CEST" if b(17) else "CET", end


@_or_none
def _msf(s, end: int):
    a, b = _bits(s, end - 60, lambda on: on[1]), _bits(s, end - 60, lambda on: on[2])
    odd = all((_ones(a, *r) + b(p)) % 2 for p, r in ((54, (17, 24)), (55, (25, 35)), (56, (36, 38)), (57, (39, 51))))
    ok = odd and not a(52) and _ones(a, 53, 58) == 6 and not a(59)
    return _when(ok, _number(a, 17, DOWN), _number(a, 25, DOWN[3:]), _number(a, 30, DOWN[2:]), _number(a, 39, DOWN[2:]),
                 _number(a, 45, DOWN[1:]), _number(a, 36, DOWN[5:])), "BST" if b(58) else "GMT", end


@_or_none
def _by_the_year(s, first: int, jjy: bool):
    b = _bits(s, first, lambda on: on[3] and not on[6])
    minute, hour = _number(b, 1, FIELD), _number(b, 11, FIELD)
    of_year = 200 * b(22) + 100 * b(23) + _number(b, 25, DOWN[:4]) + _number(b, 30, DOWN[4:])
    year = _number(b, 41, DOWN) if jjy else _number(b, 45, DOWN[:4]) + _number(b, 50, DOWN[4:])
    ok = not any(b(k) for k in (4, 10, 11, 14, 20, 21, 24, 34, 35)) and 1 <= of_year <= 365 + (year % 4 == 0)
    if jjy:
        ok = ok and _ones(b, 12, 18) % 2 == b(36) and _ones(b, 1, 8) % 2 == b(37)
    else:
        ok = ok and not b(44) and not b(54) and b(36) == b(38) != b(37) and b(55) == (year % 4 == 0)
    t = _when(ok, year, 1, 1, hour, minute) + datetime.timedelta(days=of_year - 1)
    if jjy and _number(b, 50, DOWN[5:]) != t.isoweekday() % 7:
        raise _No
    return t, "JST" if jjy else "UTC", first


def _marks(at: list[bool]) -> int | None:
    """The marks' second of ten: every tenth is one, and no other but the one after it as a minute starts."""
    for m in range(10):
        tenth = at[m::10]
        n = sum(tenth)
        starts = sum(at[k] and at[k - 1] and (k + 9 - m) % 10 == 0 for k in range(1, len(at)))
        if (n >= MARKS and len(tenth) - n <= len(tenth) // 10
                and sum(at) - n <= starts + (at[0] and m == 9) + len(at) // STRAY):
            return m
    return None


def _of(s):
    """The stations it may be and the minutes read, or None."""
    share = lambda f: sum(bool(f(x[1], x[2])) for x in s) / len(s)     # noqa: E731
    if len(s) < LEAST or share(lambda starts, on: starts) < SHARE:
        return None
    long = lambda on: all(on[:4]) and not on[6]                       # noqa: E731
    if share(lambda _, on: on[6]) <= LONG:
        if share(lambda starts, on: not starts or long(on) or on[0] and not any(on[3:])) < SHARE:
            return None
        if not any(x[2][1] for x in s) or all(x[2][1] for x in s if x[1]):
            return None
        marks = [k for k in range(1, len(s)) if long(s[k][2])]
        missed = [k for k in range(1, len(s)) if s[k][1] and not s[k - 1][1]]
        # (which of the two: the one whose minutes read, else whose mark alone is seen; noise makes a few of either)
        a, b = [t for k in marks if (t := _msf(s, k))], [t for k in missed if (t := _dcf77(s, k))]
        if a or b:
            return (["MSF"], a) if len(a) >= len(b) else (["DCF77"], b)
        return ["DCF77"] * (bool(missed) or not marks) + ["MSF"] * (bool(marks) or not missed), []
    brief = lambda x: x[1] and x[2][0] and not x[2][3]                # noqa: E731
    whole = lambda x: x[1] and x[2][6]                                # noqa: E731
    if share(lambda starts, on: starts and (on[6] or on[3] or on[0]) and not on[9]) < SHARE:
        return None
    for jjy, mark in ((True, brief), (False, whole)):
        if (m := _marks([bool(mark(x)) for x in s])) is not None:
            starts = [k for k in range((m + 1) % 10, len(s), 10) if mark(s[k])]
            return ["JJY" if jjy else "WWVB"], [t for k in starts if (t := _by_the_year(s, k, jjy))]
    return None


def read(edges, initial: int, rate: float) -> dict | None:
    """A line that is a radio clock's, or None: the stations it may be, its seconds, the time of a minute's start."""
    if len(edges) < LEAST:
        return None
    span = float(edges[-1] - edges[0]) / rate
    if span < LEAST - 1 or not FEW * span <= len(edges) <= CHANGES * span:
        return None
    edges = [int(e) for e in edges]
    for up in (True, False):
        s = _seconds(_times_on(edges, initial, up, rate), rate)
        if (of := _of(s)) is None:
            continue
        d, minutes = {"does": "radio_clock", "stations": of[0], "seconds": len(s)}, of[1]
        if minutes:
            # (minutes that disagree, one read wrong: what most of them say)
            start = [t.timestamp() - s[k][0] / rate for t, _, k in
                     ((t.replace(tzinfo=datetime.timezone.utc), z, k) for t, z, k in minutes)]
            agree = [sum(abs(o - m) < 6 for o in start) for m in start]
            t, zone, k = minutes[agree.index(max(agree))]
            d |= {"time": t.strftime("%Y-%m-%d %H:%M"), "zone": zone, "time_s": int(s[k][0] / rate * 1e3 + 0.5) / 1e3,
                  "minutes": max(agree)}
        return d
    return None
