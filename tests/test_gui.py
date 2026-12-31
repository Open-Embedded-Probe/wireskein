"""`wireskein gui`: the local server around the web app (web/dist)."""

import http.client
import io
import json
import shutil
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
    return f"{gui.cookie}={gui.token}"


def test_token_is_required_and_becomes_a_cookie(served):
    gui, _ = served
    assert get(gui, "/")[0] == 403
    status, headers, _ = get(gui, f"/?file=/files/a.wireskein&token={gui.token}")
    assert status == 303 and headers["Location"] == "/?file=%2Ffiles%2Fa.wireskein"
    assert "HttpOnly" in headers["Set-Cookie"] and "SameSite=Strict" in headers["Set-Cookie"]
    assert get(gui, "/", cookie=cookie(gui))[0] == 200
    assert get(gui, "/", cookie=f"{gui.cookie}=wrong")[0] == 403
    # (an earlier server's cookie, on the same port: the URL printed opens all the same)
    assert get(gui, f"/?token={gui.token}", cookie=f"{gui.cookie}=wrong")[0] == 303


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
    assert 'href="/?run=run1"' in text                                  # the run opens as a run
    # two recordings checked open together: the first, the second as the comparison reference
    assert 'type="checkbox" value="/files/a.wireskein"' in text and "&ref=" in text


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
    assert gui.page_for(data / "run1") == "/?run=run1"
    (data / "sub").mkdir()
    assert gui.page_for(data / "sub") == "/browse?dir=sub"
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


def test_a_run_opens_as_a_run(tmp_path, monkeypatch, capsys):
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
    out, _ = capsys.readouterr()
    assert "/?run=.&token=" in out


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


# ---------------------------------------------------------------------------------------------- what the app asks


def api(gui, method, path, body=b"", headers=None, cookie_=True, origin=True, host=None):
    c = http.client.HTTPConnection("127.0.0.1", gui.port, timeout=30)
    h = {"Host": host or f"127.0.0.1:{gui.port}", "Content-Type": "application/octet-stream"}
    if cookie_:
        h["Cookie"] = cookie(gui)
    if origin:
        h["Origin"] = origin if isinstance(origin, str) else f"http://127.0.0.1:{gui.port}"
    h.update(headers or {})
    c.request(method, path, body=body, headers=h)
    r = c.getresponse()
    return r.status, r.read()


def test_info_says_the_app_is_served_here(served):
    gui, _ = served
    assert get(gui, "/api/info")[0] == 403                              # the token, as everywhere
    status, headers, body = get(gui, "/api/info", cookie=cookie(gui))
    info = json.loads(body)
    assert status == 200 and headers["Content-Type"] == "application/json"
    assert info["api"] == guimod.API and info["save"] and info["runs"]
    # the app's page says it comes from here, so the app asks /api/info only then (a static host has none)
    assert get(gui, "/", cookie=cookie(gui))[1]["X-WireSkein-Gui"] == str(guimod.API)
    assert get(gui, "/api/nothing", cookie=cookie(gui))[0] == 404       # not the app's page


def with_marker(p: Path, where: Path, label="here") -> bytes:
    """The bytes the app would send: the file with a marker written in (as the core writes it)."""
    q = where / ("edited-" + p.name)
    shutil.copy(p, q)
    fileformat.set_markers(q, [{"t": 3, "label": label}])
    out = q.read_bytes()
    q.unlink()
    return out


def test_a_recording_is_written_back_in_place(served, tmp_path):
    gui, data = served
    p = data / "a.wireskein"
    new = with_marker(p, tmp_path)
    status, body = api(gui, "PUT", "/api/file?path=/files/a.wireskein", new)
    assert status == 200 and json.loads(body) == {"saved": "a.wireskein", "bytes": len(new),
                                                  "etag": guimod.etag(p.stat())}
    assert p.read_bytes() == new and [m["label"] for m in fileformat.markers(p)] == ["here"]
    assert sorted(x.name for x in data.iterdir()) == ["a.wireskein", "run1"]      # no temporary file left
    # a name quoted, in a directory below
    q = data / "run1" / "c0001.wireskein"
    status, _ = api(gui, "PUT", "/api/file?path=" + urllib.parse.quote("/files/run1/c0001.wireskein"),
                    with_marker(q, tmp_path, "in run"))
    assert status == 200 and fileformat.markers(q)[0]["label"] == "in run"


@pytest.mark.parametrize("why, kw, code", [
    ("no cookie", {"cookie_": False}, 403),
    ("no Origin", {"origin": False}, 403),
    ("another page", {"origin": "http://evil.example"}, 403),
    ("another port", {"origin": "http://127.0.0.1:1"}, 403),
    ("another Host", {"host": "evil.example"}, 403),
    ("a form's body", {"headers": {"Content-Type": "text/plain"}}, 415),
])
def test_a_write_from_elsewhere_is_refused(served, tmp_path, why, kw, code):
    gui, data = served
    p = data / "a.wireskein"
    before = p.read_bytes()
    status, _ = api(gui, "PUT", "/api/file?path=/files/a.wireskein", with_marker(p, tmp_path), **kw)
    assert status == code, why
    assert p.read_bytes() == before


def test_the_token_in_the_url_does_not_write(served, tmp_path):
    gui, data = served
    p = data / "a.wireskein"
    before = p.read_bytes()
    status, _ = api(gui, "PUT", f"/api/file?path=/files/a.wireskein&token={gui.token}", with_marker(p, tmp_path),
                    cookie_=False)
    assert status == 403 and p.read_bytes() == before
    assert api(gui, "PUT", "/api/file?path=/files/a.wireskein", with_marker(p, tmp_path),
               headers={"Cookie": f"{gui.cookie}=wrong"}, cookie_=False)[0] == 403


@pytest.mark.parametrize("target", ["/files/../secret.wireskein", "/files/%2e%2e/secret.wireskein",
                                    "/files/new.wireskein", "/secret.wireskein", "../secret.wireskein",
                                    "/files/run1"])
def test_nothing_is_written_outside_what_is_served(served, tmp_path, target):
    gui, data = served
    secret = tmp_path / "secret.wireskein"
    status, _ = api(gui, "PUT", "/api/file?path=" + urllib.parse.quote(target),
                    with_marker(data / "a.wireskein", tmp_path))
    assert status in (403, 404)
    assert secret.read_bytes() == b"outside" and not (data / "new.wireskein").exists()


def test_only_a_wireskein_file_is_written_and_only_with_one(served, tmp_path):
    gui, data = served
    from wireskein.decode import _load as load, _save as save
    save(data / "b.sr", load(data / "a.wireskein"))
    sr = (data / "b.sr").read_bytes()
    assert api(gui, "PUT", "/api/file?path=/files/b.sr", with_marker(data / "a.wireskein", tmp_path))[0] == 403
    assert (data / "b.sr").read_bytes() == sr
    p = data / "a.wireskein"
    before = p.read_bytes()
    for bad in (b"not a recording", sr, before[: len(before) // 2]):
        assert api(gui, "PUT", "/api/file?path=/files/a.wireskein", bad)[0] == 422
        assert p.read_bytes() == before
    assert sorted(x.name for x in data.iterdir()) == ["a.wireskein", "b.sr", "run1"]


def test_write_back_is_atomic(tmp_path):
    """A body that ends short, or is not a WireSkein file, leaves the file as it was and no temporary file."""
    d = tmp_path / "d"
    d.mkdir()
    p = d / "x.wireskein"
    fileformat.write(p, 1000, [fileformat.Channel("P0", fileformat.pack(bytes(8)), 8)])
    p.chmod(0o640)
    before = p.read_bytes()
    new = with_marker(p, tmp_path)
    with pytest.raises(ValueError, match="short"):
        guimod.write_back(p, io.BytesIO(new[:100]), len(new))
    with pytest.raises(ValueError, match="not a WireSkein"):
        guimod.write_back(p, io.BytesIO(b"x" * 10), 10)
    assert p.read_bytes() == before and [x.name for x in d.iterdir()] == ["x.wireskein"]
    guimod.write_back(p, io.BytesIO(new), len(new))
    assert p.read_bytes() == new and p.stat().st_mode & 0o777 == 0o640
    assert [x.name for x in d.iterdir()] == ["x.wireskein"]


# ---------------------------------------------------------------------------------------------- a file changed since


def api_h(gui, path, body=b"", headers=None):
    """A PUT from the app's page, with the answer's headers."""
    c = http.client.HTTPConnection("127.0.0.1", gui.port, timeout=30)
    h = {"Host": f"127.0.0.1:{gui.port}", "Content-Type": "application/octet-stream", "Cookie": cookie(gui),
         "Origin": f"http://127.0.0.1:{gui.port}"}
    h.update(headers or {})
    c.request("PUT", path, body=body, headers=h)
    r = c.getresponse()
    return r.status, dict(r.getheaders()), r.read()


def test_a_recording_comes_with_its_etag(served):
    gui, data = served
    status, headers, _ = get(gui, "/files/a.wireskein", cookie=cookie(gui))
    tag = headers["ETag"]
    assert status == 200 and tag == guimod.etag((data / "a.wireskein").stat()) and tag.startswith('"')
    assert get(gui, "/files/a.wireskein", cookie=cookie(gui))[1]["ETag"] == tag        # the same while unchanged


def test_a_write_on_a_matching_etag_gives_its_new_etag(served, tmp_path):
    gui, data = served
    p = data / "a.wireskein"
    tag = get(gui, "/files/a.wireskein", cookie=cookie(gui))[1]["ETag"]
    new = with_marker(p, tmp_path)
    status, headers, body = api_h(gui, "/api/file?path=/files/a.wireskein", new, {"If-Match": tag})
    j = json.loads(body)
    assert status == 200 and p.read_bytes() == new
    assert headers["ETag"] == j["etag"] == guimod.etag(p.stat()) != tag
    # the next save with the new one is written; with the old one it is not
    newer = with_marker(p, tmp_path, "again")
    assert api_h(gui, "/api/file?path=/files/a.wireskein", newer, {"If-Match": tag})[0] == 412
    assert p.read_bytes() == new
    assert api_h(gui, "/api/file?path=/files/a.wireskein", newer, {"If-Match": j["etag"]})[0] == 200
    assert p.read_bytes() == newer


def test_a_changed_file_is_refused_with_412(served, tmp_path):
    """Another tool wrote the file after the app read it (a note added): 412, nothing written, no temporary file."""
    gui, data = served
    p = data / "a.wireskein"
    tag = get(gui, "/files/a.wireskein", cookie=cookie(gui))[1]["ETag"]
    new = with_marker(p, tmp_path)
    fileformat.note(p, "written by another tool")
    theirs = p.read_bytes()
    for t in (tag, "W/" + tag, '"nothing"'):
        status, _, body = api_h(gui, "/api/file?path=/files/a.wireskein", new, {"If-Match": t})
        assert status == 412 and b"changed" in body
        assert p.read_bytes() == theirs
    assert sorted(x.name for x in data.iterdir()) == ["a.wireskein", "run1"]
    # one of several ETags matching is enough (RFC 9110)
    now = guimod.etag(p.stat())
    assert api_h(gui, "/api/file?path=/files/a.wireskein", new, {"If-Match": f"{tag}, {now}"})[0] == 200


def test_if_match_star_overwrites(served, tmp_path):
    """The app's "overwrite anyway": `If-Match: *` writes over whatever is there (as none does)."""
    gui, data = served
    p = data / "a.wireskein"
    new = with_marker(p, tmp_path)
    fileformat.note(p, "written by another tool")
    status, headers, _ = api_h(gui, "/api/file?path=/files/a.wireskein", new, {"If-Match": "*"})
    assert status == 200 and p.read_bytes() == new and headers["ETag"] == guimod.etag(p.stat())


def test_a_change_while_the_body_comes_is_not_written_over(tmp_path):
    """The check is asked again just before the rename (`expect`)."""
    d = tmp_path / "d"
    d.mkdir()
    p = d / "x.wireskein"
    fileformat.write(p, 1000, [fileformat.Channel("P0", fileformat.pack(bytes(8)), 8)])
    tag = guimod.etag(p.stat())
    new = with_marker(p, tmp_path)

    class Body(io.BytesIO):
        def read(self, n=-1):
            if self.tell() == 0:
                fileformat.note(p, "meanwhile")                 # another tool, while the body comes in
            return super().read(n)
    with pytest.raises(guimod.Changed):
        guimod.write_back(p, Body(new), len(new), expect=lambda st: guimod.if_match(tag, guimod.etag(st)))
    assert [n["content"] for n in fileformat.notes(p)] == ["meanwhile"]
    assert [x.name for x in d.iterdir()] == ["x.wireskein"]


RUN = Path(__file__).parent / "data" / "i2c_bench" / "x035_100k"


@pytest.fixture
def run_served(tmp_path):
    web = tmp_path / "web"
    web.mkdir()
    (web / "index.html").write_text("<!doctype html>")
    data = tmp_path / "data"
    shutil.copytree(RUN, data / "bench" / "x035")
    gui = Gui(data, web=web)
    gui.start()
    yield gui, data
    gui.stop()


def test_a_run_and_its_report(run_served):
    gui, data = run_served
    status, _, body = get(gui, "/api/run?dir=bench/x035", cookie=cookie(gui))
    run = json.loads(body)
    assert status == 200
    assert run == {"dir": "bench/x035", "captures": ["c0001.wireskein"],
                   "urls": ["/files/bench/x035/c0001.wireskein"], "first": 0}
    assert get(gui, run["urls"][0], cookie=cookie(gui))[0] == 200
    # the verification: verify's results and summary (the engine in use), the run's sections
    from wireskein import verify
    status, _, body = get(gui, "/api/run/report?dir=bench/x035", cookie=cookie(gui))
    rep = json.loads(body)
    want = json.loads(verify.dumps(verify.verify(data / "bench" / "x035")))
    assert status == 200 and "error" not in rep
    assert rep["summary"] == want["summary"]
    assert rep["results"] == [{k: r.get(k) for k in ("path", "capture", "check", "status", "reason")}
                              for r in want["results"]]
    assert rep["sections"] and all(set(s) == {"path", "file", "part", "window", "why"} for s in rep["sections"])
    assert any(s["file"] == "c0001.wireskein" for s in rep["sections"])


def test_a_run_refused_or_failed(run_served):
    gui, data = run_served
    assert get(gui, "/api/run?dir=bench", cookie=cookie(gui))[0] == 404             # not a run
    assert get(gui, "/api/run?dir=../..", cookie=cookie(gui))[0] == 403             # outside
    assert get(gui, "/api/run/report?dir=../..", cookie=cookie(gui))[0] == 403
    assert get(gui, "/api/run?dir=bench/x035")[0] == 403                            # no token
    (data / "bench" / "x035" / "run.json").write_text('{"format": "nothing/1", "captures": []}')
    status, _, body = get(gui, "/api/run/report?dir=bench/x035", cookie=cookie(gui))
    assert status == 200 and "nothing/1" in json.loads(body)["error"]               # the run panel says why


def _poll(gui, job, every=0.02, limit=1500):
    """A background report's states until it is finished (the last one carries the report)."""
    import time
    seen = []
    for _ in range(limit):
        status, _, body = get(gui, f"/api/run/report?job={job}", cookie=cookie(gui))
        assert status == 200, body
        st = json.loads(body)
        seen.append(st)
        if st["finished"]:
            return seen
        time.sleep(every)
    raise AssertionError(f"never finished: {seen[-1]}")


def test_a_run_report_made_in_the_background_with_its_progress(run_served):
    gui, data = run_served
    status, _, body = get(gui, "/api/run/report?dir=bench/x035&progress=1", cookie=cookie(gui))
    assert status == 200
    job = json.loads(body)["job"]
    seen = _poll(gui, job)
    last = seen[-1]
    assert last["phase"] == "done" and last["progress"] == 1.0 and "error" not in last
    # the same report as the one given at once
    want = json.loads(get(gui, "/api/run/report?dir=bench/x035", cookie=cookie(gui))[2])
    assert {k: last[k] for k in ("results", "summary", "sections")} == want
    # the expected sections judged, all of them; the progress never goes back
    n = len(json.loads((data / "bench" / "x035" / "run.json").read_text())["expect"])
    assert last["judged"] == [n, n]
    ps = [s["progress"] for s in seen]
    assert ps == sorted(ps) and all(0.0 <= p <= 1.0 for p in ps)
    assert all(set(s) >= {"job", "phase", "done", "total", "judged", "progress", "finished"} for s in seen)
    # let go once its report was fetched; another's id, or none, is no job
    assert get(gui, f"/api/run/report?job={job}", cookie=cookie(gui))[0] == 404
    assert get(gui, "/api/run/report?job=nope", cookie=cookie(gui))[0] == 404
    # the token is needed, and the run is a run below the directory served
    assert get(gui, "/api/run/report?dir=bench/x035&progress=1")[0] == 403
    assert get(gui, "/api/run/report?dir=../..&progress=1", cookie=cookie(gui))[0] == 403
    assert get(gui, "/api/run/report?dir=bench&progress=1", cookie=cookie(gui))[0] == 404


def test_a_run_report_in_the_background_cancelled_or_failed(run_served):
    gui, data = run_served
    # one verification at a time: a job waits for the one before; cancelled meanwhile, it is not made
    with gui.verifying:
        job = json.loads(get(gui, "/api/run/report?dir=bench/x035&progress=1", cookie=cookie(gui))[2])["job"]
        st = json.loads(get(gui, f"/api/run/report?job={job}&cancel=1", cookie=cookie(gui))[2])
        assert st["phase"] == "queued" and not st["finished"]
    last = _poll(gui, job)[-1]
    assert last["error"] == "cancelled" and "results" not in last
    # verify's own failure: the run panel's to show
    (data / "bench" / "x035" / "run.json").write_text('{"format": "nothing/1", "captures": [], "expect": {}}')
    job = json.loads(get(gui, "/api/run/report?dir=bench/x035&progress=1", cookie=cookie(gui))[2])["job"]
    last = _poll(gui, job)[-1]
    assert "nothing/1" in last["error"]


def test_a_run_report_stopped_by_its_step():
    from wireskein import gui as g, verify
    with pytest.raises(verify.Cancelled):
        g.run_report(RUN, judge=lambda d, t: False)
    with pytest.raises(verify.Cancelled):
        g.run_report(RUN, place=lambda d, t: d < 1)
    seen = []
    rep = g.run_report(RUN, judge=lambda d, t: seen.append(("judge", d, t)) or True,
                       place=lambda d, t: seen.append(("place", d, t)) or True)
    assert rep == g.run_report(RUN)
    judged = [x for x in seen if x[0] == "judge"]
    placed = [x for x in seen if x[0] == "place"]
    assert judged[-1][1] == judged[-1][2] and placed[-1][1] == placed[-1][2] > 0
    assert seen.index(judged[-1]) < seen.index(placed[0])
