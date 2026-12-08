"""The moving median of math lines (`median(x, W)`, docs/interface.md §7): the two heaps that wide windows go through
give the same values, to the bit, as sorting each window (numpy's median), zeros of either sign, infinities and values
that are not numbers among them."""

import numpy as np
import pytest

from wireskein._engine import mathexpr


def _same(a: np.ndarray, b: np.ndarray) -> bool:
    return len(a) == len(b) and all(x == y and np.signbit(x) == np.signbit(y) or (x != x and y != y)
                                    for x, y in zip(a.tolist(), b.tolist()))


@pytest.mark.parametrize("n", [0, 1, 7, 100, 1500])
def test_the_heaps_are_the_sorted_windows(n):
    rng = np.random.default_rng(n)
    pick = rng.integers(0, 40, n)
    x = np.where(pick < 20, rng.integers(-2, 3, n).astype(np.float64), rng.integers(0, 100000, n) / 7.0 - 7000.0)
    x[pick == 0] = np.nan
    x[pick == 1] = -0.0
    x[pick == 2] = 0.0
    x[pick == 3] = np.inf
    x[pick == 4] = -np.inf
    for k in (1, 2, 3, 4, 9, 64, 65, 500, 5000):
        with np.errstate(all="ignore"):                    # inf - inf: not a number, as in eval_lines
            h, s = mathexpr._median_heaps(x, k), mathexpr._median_sorted(x, k)
        assert _same(h, s), (n, k)


def test_a_wide_window_goes_through_the_heaps():
    x = np.arange(1000, dtype=np.float64) % 17
    e = mathexpr.parse("median(A0, 0.1)")
    got = mathexpr.eval_lines(e, [(x, 0.0, 1.0)], 1e-3)               # 100 samples a window
    assert mathexpr.window(0.1, 1e-3) > mathexpr.MEDIAN_SORTED_MAX
    assert _same(got, mathexpr._median_sorted(x, 100))
