"""A clocked bus of no kind known here (`unknown-sync`): what each of its transfers carries is given all the same."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine import gen


@pytest.mark.parametrize("bits", [11, 13, 14])
def test_what_a_transfer_carries(bits):
    """A converter without a select: a word of 11 to 14 bits, the highest first, the clock at rest between."""
    r = np.random.default_rng(bits)
    values = r.integers(0, 1 << bits, 30).tolist()
    clk, dat, t = gen.Wave(0), gen.Wave(0), 1e-4
    for v in values:
        for k in reversed(range(bits)):
            dat.set(t, v >> k & 1)
            clk.set(t + 1e-6, 1)
            clk.set(t + 2e-6, 0)
            t += 2e-6
        t += 3e-5
    cap = gen.quantize({"CK": clk, "DO": dat}, 16e6, t + 1e-4, r)
    (c,) = decode.export(decode.analyze(cap), cap)["claims"]
    assert c["protocol"] == "sync_unknown" and c["verdict"] == "unknown-sync"
    got = c["result"]["transfers"]
    assert [int(x["DO"], 16) for x in got] == values and {x["bits"] for x in got} == {bits}
    assert list(got[0]) == ["s", "e", "bits", "DO"] and len(got[0]["DO"]) == (bits + 3) // 4
