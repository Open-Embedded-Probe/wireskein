"""`wireskein gui`: the local server around the web app (web/dist)."""

import http.client
import urllib.parse
from pathlib import Path

import pytest

from wireskein import _fileformat as fileformat, gui as guimod
from wireskein.gui import Gui


@pytest.fixture
def served(tmp_path):
    web = tmp_path / "web"                     # a stand-in for web/dist
    (web / "assets").mkdir(parents=True)
    (web / "index.html").write_text("<!doctype html><title>WireSkein</title>")
    (web / "assets" / "index.js").write_text("export {};")
    (web / "assets" / "core.wasm").write_bytes(b"\0asm\1\0\0\0")
    data = tmp_path / "data"
    (data / "run1").mkdir(parents=True)
    fileformat.write(data / "a.wireskein", 1000, [fileformat.Channel("P0", fileformat.pack(bytes([0, 1] * 8)), 16)])
    fileformat.write(data / "run1" / "c0001.wireskein", 1000, [fileformat.Channel("P0", fileformat.pack(bytes(8)), 8)])
    (data / "run1" / "run.json").write_text('{"captures": [{"file": "c0001.wireskein"}]}')
    (tmp_path / "secret.wireskein").write_bytes(b"outside")
    gui = Gui(data, web=web)
    gui.start()
    yield gui, data
    gui.stop()


def get(gui, path, host=None, cookie=None):
    c = http.client.HTTPConnection("127.0.0.1", gui.port, timeout=5)
    headers = {"Host": host or f"127.0.0.1:{gui.port}"}
    if cookie:
        headers["Cookie"] = cookie
    c.request("GET", path, headers=headers)
    r = c.getresponse()
    return r.status, dict(r.getheaders()), r.read()


def cookie(gui):
    return f"wireskein_token={gui.token}"


def test_token_is_required_and_becomes_a_cookie(served):
    gui, _ = served
    assert get(gui, "/")[0] == 403
    status, headers, _ = get(gui, f"/?file=/files/a.wireskein&token={gui.token}")
    assert status == 303 and headers["Location"] == "/?file=%2Ffiles%2Fa.wireskein"
    assert "HttpOnly" in headers["Set-Cookie"] and "SameSite=Strict" in headers["Set-Cookie"]
    assert get(gui, "/", cookie=cookie(gui))[0] == 200
    assert get(gui, "/", cookie="wireskein_token=wrong")[0] == 403


def test_only_localhost_hosts(served):
    gui, _ = served
    assert get(gui, "/", host=f"evil.example:{gui.port}", cookie=cookie(gui))[0] == 403    # DNS rebinding
    assert get(gui, "/", host=f"localhost:{gui.port}", cookie=cookie(gui))[0] == 200
    assert get(gui, "/", host=f"[::1]:{gui.port}", cookie=cookie(gui))[0] == 200


def test_the_web_app(served):
    gui, _ = served
    status, headers, body = get(gui, "/?file=%2Ffiles%2Fa.wireskein", cookie=cookie(gui))
    assert status == 200 and body.startswith(b"<!doctype html>") and headers["Content-Type"].startswith("text/html")
    # cross-origin isolated, as web/tools/serve.mjs serves it
    assert headers["Cross-Origin-Opener-Policy"] == "same-origin"
    assert headers["Cross-Origin-Embedder-Policy"] == "require-corp"
    status, headers, _ = get(gui, "/assets/index.js", cookie=cookie(gui))
    assert status == 200 and headers["Content-Type"].startswith("text/javascript")
    status, headers, body = get(gui, "/assets/core.wasm", cookie=cookie(gui))
    assert status == 200 and headers["Content-Type"] == "application/wasm" and body.startswith(b"\0asm")
    assert get(gui, "/nothing.js", cookie=cookie(gui))[0] == 404


def test_recordings(served):
    gui, data = served
    status, headers, body = get(gui, "/files/a.wireskein", cookie=cookie(gui))
    assert status == 200 and body == (data / "a.wireskein").read_bytes()
    assert headers["Content-Length"] == str(len(body))
    assert get(gui, "/files/run1/c0001.wireskein", cookie=cookie(gui))[0] == 200
    assert get(gui, "/files/run1/run.json", cookie=cookie(gui))[0] == 404


@pytest.mark.parametrize("path", ["/files/../secret.wireskein", "/files/%2e%2e/secret.wireskein", "/../secret.wireskein"])
def test_nothing_outside_the_served_directories(served, path):
    gui, _ = served
    assert get(gui, path, cookie=cookie(gui))[0] in (403, 404)


def test_sr_and_vcd_are_served_as_they_are(served):
    """The web app reads .sr and VCD itself (wireskein-io in the wasm core): no conversion on the way."""
    gui, data = served
    from wireskein.decode import _load as load, _save as save
    save(data / "b.sr", load(data / "a.wireskein"))
    save(data / "v.vcd", load(data / "a.wireskein"))
    for name in ("b.sr", "v.vcd"):
        status, _, body = get(gui, f"/files/{name}", cookie=cookie(gui))
        assert status == 200 and body == (data / name).read_bytes()


def test_browse_lists_recordings_and_runs(served):
    gui, _ = served
    status, _, body = get(gui, "/browse", cookie=cookie(gui))
    text = body.decode()
    assert status == 200 and "a.wireskein" in text and "run1/c0001.wireskein" in text and "recorded run" in text
    assert 'href="/?file=/files/run1/c0001.wireskein"' in text


def test_captures_are_found_by_content(served):
    gui, data = served
    import shutil
    import zipfile
    shutil.copy(data / "a.wireskein", data / "renamed.dat")
    with zipfile.ZipFile(data / "other.wireskein", "w") as z:          # a zip, but not a WireSkein file
        z.writestr("readme.txt", "hi")
    text = get(gui, "/browse", cookie=cookie(gui))[2].decode()
    assert "renamed.dat" in text and "other.wireskein" not in text
    assert get(gui, "/files/renamed.dat", cookie=cookie(gui))[0] == 200
    assert get(gui, "/files/other.wireskein", cookie=cookie(gui))[0] == 404


def test_page_for(served):
    gui, data = served
    assert gui.page_for(data / "a.wireskein") == "/?file=/files/a.wireskein"
    assert gui.page_for(data / "a b.wireskein") == "/?file=/files/a%20b.wireskein"
    assert gui.page_for(data) == "/browse"
    assert gui.page_for(data / "run1") == "/browse?dir=run1"
    assert gui.url("/browse").endswith(f"/browse?token={gui.token}")


def test_a_run_opens_its_first_capture(tmp_path):
    run = tmp_path / "run"
    run.mkdir()
    for n in ("c0001.wireskein", "c0002.wireskein"):
        fileformat.write(run / n, 1000, [fileformat.Channel("P0", fileformat.pack(bytes(8)), 8)])
    (run / "run.json").write_text('{"captures": [{"file": "gone.wireskein"}, {"file": "c0002.wireskein"}]}')
    assert guimod.is_run(run) and guimod.first_capture(run) == run / "c0002.wireskein"
    (run / "run.json").write_text("{}")                                 # none named: the first recording there
    assert guimod.first_capture(run) == run / "c0001.wireskein"


def test_a_run_is_said_on_stderr(tmp_path, monkeypatch, capsys):
    web = tmp_path / "web"
    web.mkdir()
    (web / "index.html").write_text("<!doctype html>")
    monkeypatch.setenv("WIRESKEIN_WEB_DIR", str(web))
    run = tmp_path / "run"
    run.mkdir()
    fileformat.write(run / "c0001.wireskein", 1000, [fileformat.Channel("P0", fileformat.pack(bytes(8)), 8)])
    (run / "run.json").write_text('{"captures": [{"file": "c0001.wireskein"}]}')
    monkeypatch.setattr(Gui, "serve", lambda self: None)                # print the URL, then stop
    guimod.main(run, open_browser=False)
    out, err = capsys.readouterr()
    assert "does not open runs" in err and "c0001.wireskein" in err
    assert "/?file=/files/c0001.wireskein&token=" in out


def test_a_missing_build_says_how_to_build_it(tmp_path, monkeypatch):
    monkeypatch.delenv("WIRESKEIN_WEB_DIR", raising=False)
    monkeypatch.setattr(guimod, "PACKAGED", tmp_path / "pkg" / "web")
    checkout = tmp_path / "checkout" / "web"
    checkout.mkdir(parents=True)
    (checkout / "build.sh").write_text("")
    monkeypatch.setattr(guimod, "CHECKOUT", checkout)
    with pytest.raises(FileNotFoundError, match=r"sh web/build\.sh"):
        guimod.web_dir()
    (checkout / "dist").mkdir()                                         # a checkout's build is taken
    (checkout / "dist" / "index.html").write_text("<!doctype html>")
    assert guimod.web_dir() == checkout / "dist"
    monkeypatch.setenv("WIRESKEIN_WEB_DIR", str(tmp_path / "nowhere"))
    with pytest.raises(FileNotFoundError, match="WIRESKEIN_WEB_DIR"):
        guimod.web_dir()


def test_the_cli_says_it(tmp_path, monkeypatch):
    """`wireskein gui` without a build: the message, not a traceback."""
    import subprocess
    import sys
    env = {**__import__("os").environ, "WIRESKEIN_WEB_DIR": str(tmp_path / "nowhere")}
    r = subprocess.run([sys.executable, "-m", "wireskein", "gui", str(tmp_path), "--no-browser"],
                       capture_output=True, text=True, env=env, timeout=60)
    assert r.returncode != 0 and "wireskein gui:" in r.stderr and "Traceback" not in r.stderr


def test_the_wheel_takes_the_web_app():
    """pyproject's include carries src/wireskein/web (git ignores it, so maturin would leave it out)."""
    import tomllib
    root = Path(__file__).parents[1]
    include = tomllib.loads((root / "pyproject.toml").read_text())["tool"]["maturin"]["include"]
    assert {"path": "src/wireskein/web/**/*", "format": ["wheel", "sdist"]} in include
    assert guimod.PACKAGED == root / "src" / "wireskein" / "web" and guimod.CHECKOUT == root / "web"
    assert "src/wireskein/web/" in (root / ".gitignore").read_text().splitlines()
