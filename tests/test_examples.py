"""The examples in tests/data/examples, as analyze reads them: real RVSWD / SWIO from a WCH-LinkE (wireskein-captures) and
generated mixed buses, each with the buses it holds (truth.json). analysis-format §4 points at them."""

import json
from pathlib import Path

import pytest

from wireskein.decode import analyze_file

D = Path(__file__).parent / "data" / "examples"


@pytest.mark.parametrize("name", ["swio-v003-target-info", "rvswd-v203-target-info", "mixed-0", "mixed-1"])
def test_analyze_finds_the_buses_of_an_example(name):
    truth = json.loads((D / f"{name}.truth.json").read_text())["buses"]
    doc = analyze_file(D / f"{name}.wireskein")
    claims = doc["parts"][0]["claims"]
    for bus in truth:                                   # every bus, on its pins (SPI's data lines: mosi / miso, or data0 / data1)
        assert any(c["protocol"] == bus["protocol"] and set(c["roles"].values()) == set(bus["roles"].values())
                   and c["verdict"] in ("confirmed", "likely") for c in claims), (bus, claims)
    if name.startswith("rvswd"):                        # above the frames: the RISC-V debug module's accesses
        (c,) = [c for c in claims if c["protocol"] == "rvswd"]
        assert c["result"]


def test_the_demo_run_of_the_ai_guide(tmp_path, capsys, monkeypatch):
    """examples/demo_run.py: the test run docs/ai-guide.md §3.2 measures, 17 results and 4 of them NG (each of the
    fourth section's checks), from the demo device."""
    import importlib.util
    from wireskein import cli
    spec = importlib.util.spec_from_file_location("demo_run", Path(__file__).parent.parent / "examples" / "demo_run.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    run = tmp_path / "demo-run"
    mod.main(str(run))
    capsys.readouterr()
    monkeypatch.setattr("sys.argv", ["wireskein", "verify", str(run), "--quiet"])
    with pytest.raises(SystemExit) as e:
        cli.main()
    out = capsys.readouterr().out.splitlines()
    assert e.value.code == 1
    assert [line.split("  ")[:3] for line in out[:-1]] == [
        ["NG", "test_demo/expected_otherwise", c] for c in ("uart", "i2c", "spi", "ends")], out
    assert out[-1].startswith("13 ok, 4 ng, 0 unchecked"), out
