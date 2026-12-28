"""--hint takes JSON, @file.json, or protocol names alone ("rvswd", "uart,spi"); anything else says why."""
import pytest

from wireskein.cli import parse_hint


def test_names_and_json(tmp_path):
    assert parse_hint("rvswd") == {"protocols": ["rvswd"]}
    assert parse_hint("uart, spi") == {"protocols": ["uart", "spi"]}
    assert parse_hint('{"protocols": ["i2c"]}') == {"protocols": ["i2c"]}
    f = tmp_path / "h.json"
    f.write_text('{"pins": {"TX": {"protocol": "uart", "baud": 9600}}}')
    assert parse_hint(f"@{f}") == {"pins": {"TX": {"protocol": "uart", "baud": 9600}}}
    assert parse_hint(None) is None


def test_bad_hint_says_why():
    with pytest.raises(ValueError, match="not JSON"):
        parse_hint('{"protocols": [')
    with pytest.raises(ValueError, match="neither JSON nor protocol names"):
        parse_hint("rv swd!")
    with pytest.raises(ValueError, match="no protocol uatr, did you mean uart"):
        parse_hint("spi,uatr")
    with pytest.raises(ValueError, match="no protocol nosuch \\(those there are: "):
        parse_hint('{"protocols": ["nosuch"]}')
    with pytest.raises(ValueError, match="modbus_rtu is read from what a bus carries: name the bus \\(uart\\)"):
        parse_hint("modbus_rtu")
    with pytest.raises(ValueError, match="--hint @hints.json"):
        parse_hint("hints.json")
    for wrong, said in (('{"protocol": ["i2c"]}', "no key protocol, did you mean protocols"),
                        ('["i2c"]', "not an object"), ('{"protocols": "i2c"}', "protocols: not a list"),
                        ('{"pins": {"TX": {"protocol": "uatr"}}}', "no protocol uatr, did you mean uart")):
        with pytest.raises(ValueError, match=said):
            parse_hint(wrong)


def test_a_definitions_directorys_protocol_is_a_name(monkeypatch):
    from wireskein import plugins
    monkeypatch.setattr(plugins, "protocols", lambda: {"acme.link": None})
    assert parse_hint("acme.link") == {"protocols": ["acme.link"]}
    with pytest.raises(ValueError, match="no protocol acme.lnk, did you mean acme.link"):
        parse_hint("acme.lnk")
