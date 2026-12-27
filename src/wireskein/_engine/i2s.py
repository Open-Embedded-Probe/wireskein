"""I2S and its kin (left- / right-justified, and TDM: a frame sync once a frame of three slots or more): a bit clock (SCK / BCLK), a word select (WS / LRCLK)
changing once a slot, and a serial data line, both moving on the bit clock. WS is one of the clock's data lines to
the survey (it changes on the clock's edges), so the plugin takes a clocked group of two data lines or more and tries
each as WS beside each other as SD.

The word's place in its slot is told by the padding: a word shorter than its slot leaves the same bits 0 (or a sign
copy) in every slot, at its end (I2S: the MSB a bit after WS changes; left-justified: at the change) or at its start
(right-justified). A word filling its slot tells nothing: I2S, the common one, is taken and said (`format_assumed`).
"""
from __future__ import annotations

import math

import numpy as np

from .scoring import divided
from .stack import Node, Stream

I2S_SLOT_MIN = 8          # bits a slot at least ...
I2S_LINES_MAX = 8         # data lines a group has at most for I2S to be tried on it
I2S_WORD_MAX = 32         # bits a word at most
I2S_SLOT_MAX = 64         # ... and at most (a longer one is a TDM frame: read_tdm)
I2S_REGULAR = 0.9         # of WS's runs, this share or more of one length (the slot)
I2S_SLOTS = 8             # slots for full evidence (q)


def _runs(ws: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
    """Where WS (bits at the sampling edges) changes, and the lengths of its runs between changes."""
    ch = np.flatnonzero(np.diff(ws.astype(np.int8)) != 0) + 1
    return ch, np.diff(ch)


def _kl(a: float, q: float) -> float:
    """The Kullback-Leibler divergence of a share a from a chance q (nats a trial)."""
    out = a * math.log(a / q) if a > 0 else 0.0
    return out + ((1 - a) * math.log((1 - a) / (1 - q)) if a < 1 else 0.0)


PAD_NOISE = 0.25          # a padding bit holds its value in all slots but this share at most (a data bit: half)


def _pad_end(held: list[int], n: int) -> tuple[int, float]:
    """The padding at one end, its positions from that end (`held` of n slots holding each one's commonest value):
    the run of those held - in all slots but PAD_NOISE at most, and above a data bit's chance of a half by more than
    ln n of evidence (n * KL against 1/2) - and the evidence of the run, its positions' summed."""
    p, ev = 0, 0.0
    lim = math.log(n)
    for k in held:
        a = k / n
        e = n * _kl(a, 0.5)
        if a < 1 - PAD_NOISE or e <= lim:
            break
        p, ev = p + 1, ev + e
    return p, ev


def _padding_ev(sd_slots: np.ndarray) -> tuple[int, int, float]:
    """(padding at the slot's end, at its start, the evidence of the longer) over the slots (rows of bits, MSB first):
    at each end the positions each holding its commonest value in nearly every slot (`_pad_end`). A word shorter than
    its slot leaves them the same in every slot; a noise (a bounce, a spike read at a sampling edge) flips one in a
    slot now and then, which a rule of bits the same in every slot takes as no padding: a TDM frame's 12-bit words read
    as 16 (rust plan notes §70: synth-audio-53 + bounce:0.1). Slots all alike: the whole slot at both ends."""
    n, w = sd_slots.shape
    if n <= 1:
        return 0, 0, 0.0
    ones = sd_slots.sum(0)
    held = np.maximum(ones, n - ones).tolist()            # slots holding each position's commonest value
    if all(k == n for k in held):
        return w, w, 0.0
    tail, et = _pad_end(held[::-1], n)
    head, eh = _pad_end(held, n)
    return tail, head, max(et, eh)


def _padding(sd_slots: np.ndarray) -> tuple[int, int]:
    """(padding at the slot's end, at its start): `_padding_ev`."""
    tail, head, _ = _padding_ev(sd_slots)
    return tail, head


def _square_words(frames: list[dict], bits: int) -> float:
    """1 unless the words are nearly all steps (at most one change of bit inside: 0x00, 0xff, 0x07, 0xf8 - a square
    wave read as data, its changes anywhere in a word) of two values or more: then down to 0.05 as their share goes
    from 0.9 to 1. A word held the same (a test pattern) or silence is no step of two values."""
    vals = [v for f in frames for v in (f["slots"] if "slots" in f else (f.get("left"), f.get("right"))) if v is not None]
    if len(vals) < 8 or bits <= 1:
        return 1.0
    mask = (1 << bits) - 1
    v = np.asarray(vals, np.int64) & mask
    x = (v ^ (v >> 1)) & (mask >> 1)                       # the changes between neighbouring bits
    changes = np.zeros(len(v), np.int64)
    for k in range(bits - 1):
        changes += (x >> k) & 1
    step = changes <= 1
    if len(np.unique(v[step])) < 2:
        return 1.0
    share = float(step.mean())
    return 1.0 if share <= 0.9 else max(0.05, 1 - (share - 0.9) / 0.1)


I2S_BURSTS = 4            # a bit clock's bursts this many at most, or no more than its frames: it runs on
I2S_SLOTS_USUAL = (16, 18, 20, 24, 32)   # an I2S slot's bits
I2S_ODD_SLOT = 0.6        # the score so much for a slot of other bits
I2S_MIN_WORD = 8          # audio words this many bits at least (8-bit PCM and up)
I2S_OTHER_CLOCK = 0.1     # a share off for each line whose changes meet another clock's edges, not this one's


def _own_clock(sv, clock: str, lines) -> float:
    """1, less I2S_OTHER_CLOCK for each line meeting another clock's edges (survey's coincide) more than this one's."""
    f = 1.0
    for x in lines:
        mine = sv.pairs.get((clock, x))
        other = max((r.coincide for (k, o), r in sv.pairs.items() if o == x and k != clock and k != x), default=0.0)
        if mine is not None and other - mine.coincide > 0.5:
            f *= 1 - I2S_OTHER_CLOCK
    return f


def _regular(t: np.ndarray, at: np.ndarray, edges=None, whole: bool = False) -> tuple[int, float, float]:
    """The commonest length between a sync's changes (`at`: their places among the sampling edges `t`) and the share of
    them that length in time: within a bit of it in the clock's edges, and within half a bit of its time. A bit clock
    rebuilt through bounces gains or loses an edge now and then (WS's runs 31 to 34 edges where 32 were sent: rust plan
    notes §74, audio-31 + bounce:0.1), the sync's own changes keep their time: each change at the line's first change
    (`edges`, the line's own) after the sampling edge before it, where it has one. `whole`: a run of whole lengths in
    time and edges (each within a bit of it and half a bit of its time) is as regular - a TDM frame sync's pulse of a
    bit, merged into its line by a bounce's view, leaves two frames between its neighbours (rust plan notes §75:
    audio-346 + bounce:0.1). (slot, that share, the share of exactly the slot's edges: how cleanly the clock reads the
    slots, the reading's score)"""
    lens = np.diff(at)
    vals, cnt = np.unique(lens, return_counts=True)
    slot = int(vals[np.argmax(cnt)])
    t = np.asarray(t, np.int64)
    when = t[at]
    if edges is not None and len(edges):
        e = np.asarray(edges, np.int64)
        j = np.searchsorted(e, t[np.maximum(at - 1, 0)], side="right")
        got = e[np.minimum(j, len(e) - 1)]
        when = np.where((j < len(e)) & (got <= when), got, when)
    dur = np.diff(when).astype(float)
    span = float(np.median(dur[lens == slot]))
    m = np.maximum(np.round(dur / span), 1) if whole else np.ones(len(dur))
    ok = (np.abs(lens - m * slot) <= m) & (np.abs(dur - m * span) <= m * span / slot / 2)
    return slot, float(ok.mean()), float(cnt.max() / len(lens))


def read_i2s(t: np.ndarray, ws: np.ndarray, sd: np.ndarray, ws_edges=None):
    """The frames of an I2S-like stream from WS and SD sampled at the bit clock's sampling edges: (frames, metrics,
    params) or None when WS changes at no regular slot."""
    ch, runs = _runs(ws)
    if len(runs) < 4:
        return None
    slot, timed, regular = _regular(t, ch, ws_edges)
    if not I2S_SLOT_MIN <= slot <= I2S_SLOT_MAX or timed < I2S_REGULAR:
        return None
    # the slots as WS has them, each starting where WS changed: whole ones only
    starts = ch[:-1][runs == slot]
    if len(ws) - ch[-1] >= slot:
        starts = np.append(starts, ch[-1])          # the last slot, whole though no change closes it
    # I2S's word starts a bit after the change, left-justified at it: both read, the padding (bits never changing at
    # the slot's end) says which; with none, I2S
    def rows(off):
        s = starts + off
        s = s[s + slot <= len(sd)]
        return s, sd[s[:, None] + np.arange(slot)]
    s1, r1 = rows(1)
    s0, r0 = rows(0)
    tail1, head1 = _padding(r1)
    tail0, head0 = _padding(r0)
    if head1 > 0 and head1 >= tail1 and head1 >= tail0:
        fmt, s_, r_, bits = "right", s0, r0, slot - head0
    elif tail0 > tail1:
        fmt, s_, r_, bits = "left", s0, r0, slot - tail0
    else:
        fmt, s_, r_, bits = "i2s", s1, r1, slot - tail1
    bits = max(1, bits)
    if bits > I2S_WORD_MAX:
        return None           # (audio words are 32 bits at most; a 64-bit one overflowed: sigrok-dumps' signature/7791)
    assumed = tail0 == tail1 == head1 == 0
    if fmt == "right":
        r_ = r_[:, slot - bits:]
    else:
        r_ = r_[:, :bits]
    words = (r_.astype(np.int64) << np.arange(bits - 1, -1, -1)).sum(1)
    words = np.where(words >= 1 << (bits - 1), words - (1 << bits), words)       # two's complement
    # the channel a slot carries: WS's level through it (I2S: low left; justified formats: high left)
    lvl = ws[np.clip(s_ + bits // 2, 0, len(ws) - 1)]
    left_level = 0 if fmt == "i2s" else 1
    frames, cur = [], None

    def ends(k):                      # (the edge the next slot begins at)
        return int(t[min(k, len(t) - 1)])
    for st, w, lv in zip(s_.tolist(), words.tolist(), lvl.tolist()):
        if lv == left_level:
            cur = {"s": int(t[st]), "e": ends(st + slot), "left": int(w)}
            frames.append(cur)
        elif cur is not None and "right" not in cur:
            cur["e"], cur["right"] = ends(st + slot), int(w)
    m = {"slot": slot, "regular": regular, "slots": int(len(s_)), "bits": bits}
    params = {"format": fmt, "slot_bits": slot, "word_bits": bits, **({"format_assumed": True} if assumed else {})}
    return frames, m, params


TDM_SLOTS = (32, 24, 16, 8)   # slot widths tried in a TDM frame (one dividing it); 32 taken where no padding tells
TDM_FRAME_MAX = 1024         # bits a TDM frame at most (16 slots of 64)
TDM_SLOTS_MAX = 32           # slots a TDM frame holds at most (TDM32 of 8-bit slots)
TDM_DISTINCT = 4             # distinct slots, at least, for their padding to tell the slot and the word's place
TDM_WORD_BITS = (8, 12, 16, 20, 24, 32)   # word lengths a TDM slot carries


def _frame_starts(t: np.ndarray, fs: np.ndarray, fs_edges=None):
    """A TDM frame sync's frame starts (at the sampling edges): where FS turns to its active level, the level of its
    shorter run (a pulse a bit or a slot long; at 50 % duty, high). (starts, frame bits, its share in time and
    exactly (_regular), active level) or None."""
    ch, runs = _runs(fs)
    if len(runs) < 4:
        return None
    lv = fs[ch[:-1]]
    hi, lo = runs[lv == 1], runs[lv == 0]
    if not len(hi) or not len(lo):
        return None
    active = 1 if np.median(hi) <= np.median(lo) else 0
    starts = ch[fs[ch] == active]
    if len(starts) < 3:
        return None
    frame, timed, regular = _regular(t, starts, fs_edges, whole=True)
    return starts, frame, timed, regular, active


def read_tdm(t: np.ndarray, fs: np.ndarray, sd: np.ndarray, fs_edges=None):
    """TDM: a frame sync (FS) once a frame of three slots or more, the frame's slots one after another on SD. The
    frame starts where FS turns active; its first slot's MSB at that edge (DSP mode B, `offset` 0) or a bit after
    (DSP mode A and I2S-style TDM, `offset` 1), told by the padding as in I2S. The slot width is the one whose
    slots share padding at their end (or start); with none, 32 bits where the frame holds three or more of them.
    (frames, metrics, params) or None. A frame sync of two equal runs of up to I2S_SLOT_MAX each is I2S's."""
    fr = _frame_starts(t, fs, fs_edges)
    if fr is None:
        return None
    starts, frame, timed, regular, active = fr
    ch, runs = _runs(fs)
    lv = fs[ch[:-1]]
    hi, lo = float(np.median(runs[lv == 1])), float(np.median(runs[lv == 0]))
    two_equal = hi == lo and hi <= I2S_SLOT_MAX
    if two_equal or timed < I2S_REGULAR or not 3 * I2S_SLOT_MIN <= frame <= TDM_FRAME_MAX:
        return None
    best = None
    for off in (1, 0):
        s = starts + off
        s = s[s + frame <= len(sd)]
        if len(s) < 2:
            continue
        rows = sd[s[:, None] + np.arange(frame)]
        for slot in TDM_SLOTS:
            if frame % slot or frame // slot < 3:
                continue
            tail, head, ev = _padding_ev(rows.reshape(-1, slot))
            pad = max(tail, head)
            # the padding of more evidence first (two slots of 16 with the same padding read as one of 32 show it only
            # once, at its end, in half the slots; 8-bit slots of 16-bit ones, a word's end and its padding in turn,
            # show it in half of them: of less evidence); slots all alike (no evidence: a test pattern, silence) by
            # the length; then the offset whose padding is at the end; then the narrower slot
            key = (ev, min(pad, slot - 1), tail >= head, off == 1, -slot)
            if best is None or key > best[0]:
                best = (key, off, slot, s, rows, tail, head)
    if best is None:
        return None
    (_, pad, _, _, _), off, slot, s, rows, tail, head = best
    # slots of a few values (a test pattern, silence) leave their own leading zeros "padding": no evidence
    few = len(np.unique(rows.reshape(-1, slot), axis=0)) < TDM_DISTINCT
    assumed = pad == 0 or few
    if assumed:
        # no padding tells the slot or the offset: 32 bits where the frame holds three or more, a bit after FS
        slot = 32 if frame % 32 == 0 and frame // 32 >= 3 else slot
        off, tail, head = 1, 0, 0
        s = starts + off
        s = s[s + frame <= len(sd)]
        rows = sd[s[:, None] + np.arange(frame)]
    n_slots = frame // slot
    cells = rows.reshape(len(s), n_slots, slot)
    right = head > tail
    # a word's length is one of the usual ones: padding of a bit or two is a test pattern's even values more often
    # than a word of 15 bits
    bits = min([b for b in TDM_WORD_BITS if b >= slot - (head if right else tail)] + [slot])
    cells = cells[:, :, slot - bits:] if right else cells[:, :, :bits]
    words = (cells.astype(np.int64) << np.arange(bits - 1, -1, -1)).sum(2)
    words = np.where(words >= 1 << (bits - 1), words - (1 << bits), words)
    frames = [{"s": int(t[st]), "e": int(t[min(st + frame, len(t) - 1)]), "slots": [int(w) for w in row]}
              for st, row in zip(s.tolist(), words.tolist())]
    # FS active for a bit (DSP mode A / B), a slot or half the frame (the usual shapes; a bit either way of a slot's or
    # the half's length): a pulse train of another duty, a PWM whose period by chance is near a whole number of bits,
    # frames nothing (audio-302: a PWM at 280.006 bits a period, active 18 bits, read as 35 slots of 8 bits beside the
    # real FS of 8 slots of 32; rust plan notes §77); and a frame of TDM_SLOTS_MAX slots at most (a clock divided,
    # 1000 bits a period, read as 125 slots of 8 bits: divclk-29 + xtalk:0.3, rust plan notes §81)
    width = min(hi, lo)
    usual_fs = (width <= 2 or abs(width - slot) <= 1 or abs(width - frame / 2) <= 1) and n_slots <= TDM_SLOTS_MAX
    m = {"slot": slot, "regular": regular, "slots": int(len(s) * n_slots), "bits": bits, "frame": frame,
         "usual_fs": usual_fs}
    params = {"format": "tdm", "slot_bits": slot, "word_bits": bits, "slots_per_frame": n_slots, "offset": off,
              "fs_active": int(active), **({"justify": "right"} if right else {}),
              **({"format_assumed": True} if assumed else {})}
    return frames, m, params


def _runs_through(stops, frames: list[dict], unit: float) -> float:
    """1, or where the bit clock stops (`stops`: the ticks it goes on at) inside over half the frames, the others'
    share."""
    s, e = (np.asarray([f[k] for f in frames], np.float64) for k in ("s", "e"))
    stops = np.asarray(stops, np.float64)
    cut = np.searchsorted(stops, e - 2.5 * unit) > np.searchsorted(stops, s + 2.5 * unit, "right")
    share = float(cut.mean()) if len(cut) else 0.0
    return 1.0 - share if share > 0.5 else 1.0


class I2sPlugin:
    """I2S (or TDM) on a clocked group: WS (FS) one of its data lines, SD another."""
    name = "i2s"
    consumes = ("frames.gap",)

    def run(self, c, fr, g):
        sb = fr.source
        if len(sb.data) < 2 or len(sb.data) > I2S_LINES_MAX:
            return []         # (an audio bus is a WS and an SD or a few: 22 lines of a Z80's bus tried in pairs took 22 s)
        clk = c.sv.clocks[sb.clock].clock_score
        unit = float(np.median(np.diff(np.asarray(sb.t, np.float64)))) if len(sb.t) >= 2 else 0.0
        out = []
        for wi, w in enumerate(sb.data):
            for si, d in enumerate(sb.data):
                if si == wi:
                    continue
                we = getattr(sb, "view", c.cap).channel(w).edges
                r = read_i2s(sb.t, sb.bits[wi], sb.bits[si], we) or read_tdm(sb.t, sb.bits[wi], sb.bits[si], we)
                if r is None:
                    continue
                frames, m, params = r
                if (params.get("word_bits") or m.get("bits") or 0) < I2S_MIN_WORD:
                    continue          # a word of a bit or two: three free clocks of related rates, no audio (spivar-19)
                pair = float(c.sv.pairs[(sb.clock, d)].data_score)
                q = 1 - 0.5 ** (m["slots"] / I2S_SLOTS)
                # words all 0s or all 1s, both kinds (another bus's WS, a square wave in step with the frame, read as
                # SD by a clock at twice its own: 2026-11-21, synth-protomix-145) carry nothing; a word held the same
                # (a test pattern, 0x12121212 in every slot of sigrok's TDM capture) or silence (all 0s) does
                tv = _square_words(frames, int(params.get("word_bits") or m.get("bits") or 0))
                # and an SD whose runs are of one length for each level is the bit clock divided (a counter's bit:
                # SD the clock / 2 reads 0x5555 in every slot), no audio; a word held the same of other bits is
                # (scoring.divided, a bit the median between sampling edges; rust plan notes §79)
                dv = divided(getattr(sb, "view", c.cap).channel(d).edges, unit, c.cap.channel(d).edges)
                # a line whose changes fall on another clock's edges, not on this one's, is that bus's (two audio
                # buses whose bit clocks are 1 : 2 each read the other's WS as their own in step: protomix-145)
                own = _own_clock(c.sv, sb.clock, (w, d))
                # and a bit clock runs on: one that stops more often than once a frame is another bus's (an I2C's
                # SCL, 97 bursts for 11 "frames" of a GPIO counter's outputs: sigrok-dumps' mcp23017 captures)
                nb = len(sb.burst_start)
                runs_on = 1.0 if nb <= max(I2S_BURSTS, len(frames)) else len(frames) / nb
                if params.get("format") == "tdm":
                    # and a TDM's stops at its frame sync if anywhere: stopped inside most frames, it is an SPI's, its
                    # transfers all of one length, the "sync" a line of its data (an SD card's R1 on MISO)
                    runs_on *= _runs_through(sb.t[np.asarray(sb.burst_start, np.int64)], frames, unit)
                # and an I2S slot is a usual length (16, 18, 20, 24 or 32 bits): another is a bit clock that lost or
                # gained periods (bounces rebuilt into a grid: 28-bit slots of 15-bit words where 32 / 16 were sent,
                # 2026-11-22, synth-protocols-177 with bounces); a TDM frame sync a usual shape (read_tdm's usual_fs)
                tdm = params.get("format") == "tdm"
                usual = 1.0 if (m.pop("usual_fs") if tdm else params.get("slot_bits") in I2S_SLOTS_USUAL) \
                    else I2S_ODD_SLOT
                score = m["regular"] * q * (0.5 + 0.5 * clk) * (0.5 + 0.5 * pair) * tv * dv * own * runs_on * usual
                m.update(clk=clk, pair=pair, square_words=tv, divided=dv, own_clock=own, runs_on=runs_on, usual_slot=usual)
                out.append(Node("i2s", {"sample_edge": sb.sample_edge, **params}, {"sck": sb.clock, "ws": w, "sd": d},
                                Stream("i2s.frames", frames), m, layer_score=score, total=score))
        return sorted(out, key=lambda n: -n.total)[:1]
