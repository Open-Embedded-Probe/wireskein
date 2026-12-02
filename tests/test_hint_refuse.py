"""Hints that refuse a reading ("reject": a viewer's "not this") and name lines one bus ("groups"): the analysis
reads the part again without that reading, in both engines."""
import os

import pytest

from wireskein._engine.staged import _hint_keeps, _refused
from wireskein.decode import analyze_file

EX = os.path.join(os.path.dirname(__file__), "data", "examples", "mixed-0.wireskein")


def test_refusals_and_groups_read():
    rejects, groups = _refused({"reject": [{"protocol": "uart", "lines": ["A"]},
                                           {"protocol": "spi", "pins": {"clk": "C", "data0": "D"}}],
                                "groups": [["C", "D", "E"]]})
    assert rejects == [("uart", {"A"}), ("spi", {"C", "D"})] and groups == [{"C", "D", "E"}]
    assert not _hint_keeps("uart", {"A"}, rejects, groups)
    assert _hint_keeps("uart", {"B"}, rejects, groups)
    assert not _hint_keeps("spi", {"C", "D"}, rejects, groups)
    assert _hint_keeps("spi", {"C", "D", "E"}, rejects, groups)
    assert not _hint_keeps("i2c", {"C", "F"}, rejects, groups)  # across the group's edge
    assert _refused(None) == ([], [])


@pytest.mark.parametrize("engine", ["rust", "python"])
def test_a_claim_refused_is_not_read_again(engine, monkeypatch):
    if engine == "python":
        monkeypatch.setenv("WIRESKEIN_ENGINE", "python")
    else:
        monkeypatch.delenv("WIRESKEIN_ENGINE", raising=False)

    def claims(doc):
        return [(c["protocol"], set(c["roles"].values())) for c in doc["parts"][0]["claims"]]

    before = claims(analyze_file(EX))
    assert ("i2c", {"D6", "D11"}) in before
    after = claims(analyze_file(EX, {"reject": [{"protocol": "i2c", "lines": ["D6", "D11"]}]}))
    assert ("i2c", {"D6", "D11"}) not in after
    # the other buses are read as before
    assert [c for c in before if c[0] != "i2c"] == [c for c in after if c[0] != "i2c"]
    grouped = claims(analyze_file(EX, {"groups": [["D6", "D11"]]}))
    assert all(not (ls & {"D6", "D11"}) or ls <= {"D6", "D11"} for _, ls in grouped)
