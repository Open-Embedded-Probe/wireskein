"""wireskein-rs's help is written from Python's parser (tools/cli_help.py): the file as it would be written now."""
import importlib.util
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def test_the_rust_command_s_help_is_up_to_date():
    spec = importlib.util.spec_from_file_location("cli_help", ROOT / "tools/cli_help.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    assert m.OUT.read_text(encoding="utf-8") == m.text(), "run: python tools/cli_help.py"
