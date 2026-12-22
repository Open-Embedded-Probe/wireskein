"""The desktop app as a release ships it (docs/tutorial.md §3.1), from the binaries already built for a target
(`cargo build --release -p wireskein-cli --bin wireskein-rs -p wireskein-gui --bin wireskein-gui --target T`):

- the portable app: wireskein-VERSION-TARGET-portable.zip (Windows) or .tar.gz, with wireskein-gui, wireskein-rs and
  the wireskein-config folder that keeps its settings beside it;
- the installers, by cargo-packager (packaging/packager.toml): deb and appimage on Linux, dmg on macOS, wix (.msi)
  on Windows, named wireskein-VERSION-TARGET.deb / .AppImage / .dmg / .msi;
- a .sha256 beside each.

    python3 packaging/package.py --target x86_64-unknown-linux-gnu --out app [--formats portable,deb,appimage]
        [--binaries DIR]   (default target/TARGET/release)

The installers need cargo-packager (`cargo install --locked cargo-packager`); it fetches its own tools (linuxdeploy
and AppRun for the AppImage, create-dmg for the dmg, WiX 3 for the .msi).
"""

import argparse
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import tomllib
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PORTABLE_DIR = "wireskein-config"  # as wireskein_capture::driver::PORTABLE_DIR
DEFAULT_FORMATS = {"Linux": "portable,deb,appimage", "Darwin": "portable,dmg", "Windows": "portable,wix"}
SUFFIX = {"deb": ".deb", "appimage": ".AppImage", "dmg": ".dmg", "wix": ".msi"}
PORTABLE_README = """\
This folder makes the app beside it portable: WireSkein keeps its settings here (gui.json, the firmware of devices,
the sigrok-cli tools file) and writes nothing to the PC. Take it away to use the PC's own settings instead.

このフォルダがあると、隣のアプリは設定（gui.json、機材のファームウェア、sigrok-cli のツールのファイル）をここに置き、
PC には何も書きません。消すと PC の設定を使います。
"""


def version() -> str:
    return tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]


def sha256(p: Path) -> None:
    h = hashlib.sha256(p.read_bytes()).hexdigest()
    p.with_name(p.name + ".sha256").write_text(f"{h}  {p.name}\n", encoding="utf-8")


def exe(name: str, target: str) -> str:
    return name + (".exe" if "windows" in target else "")


def portable(ver: str, target: str, bins: Path, out: Path) -> Path:
    name = f"wireskein-{ver}-{target}-portable"
    stage = out / name
    if stage.exists():
        shutil.rmtree(stage)
    (stage / PORTABLE_DIR).mkdir(parents=True)
    for b in ("wireskein-gui", "wireskein-rs"):
        shutil.copy2(bins / exe(b, target), stage / exe(b, target))
    for f in ("README.md", "LICENSE"):
        shutil.copy2(ROOT / f, stage / f)
    (stage / PORTABLE_DIR / "README.txt").write_text(PORTABLE_README, encoding="utf-8")
    if "windows" in target:
        arc = out / f"{name}.zip"
        with zipfile.ZipFile(arc, "w", zipfile.ZIP_DEFLATED) as z:
            for p in sorted(stage.rglob("*")):
                z.write(p, p.relative_to(out))
    else:
        arc = out / f"{name}.tar.gz"
        with tarfile.open(arc, "w:gz") as t:
            t.add(stage, arcname=name)
    shutil.rmtree(stage)
    sha256(arc)
    return arc


def config(ver: str, bins: Path, work: Path, msi: bool) -> dict:
    """packager.toml with the version, the directories and whole paths."""
    c = tomllib.loads((ROOT / "packaging" / "packager.toml").read_text(encoding="utf-8"))
    whole = lambda p: str((ROOT / p).resolve())  # noqa: E731
    # the .msi takes numbers only (a pre-release's X.Y.Z)
    c["version"] = ver.split("-")[0].split("+")[0] if msi else ver
    c["binariesDir"] = str(bins.resolve())
    c["outDir"] = str(work.resolve())
    c["icons"] = [whole(p) for p in c["icons"]]
    c["deb"]["desktopTemplate"] = whole(c["deb"]["desktopTemplate"])
    for k in ("deb", "appimage"):
        c[k]["files"] = {whole(s): d for s, d in c[k]["files"].items()}
    c["wix"]["template"] = whole(c["wix"]["template"])
    c["macos"]["infoPlistPath"] = whole(c["macos"]["infoPlistPath"])
    return c


def appimage_tools(target: str) -> None:
    """The AppImage's tools where cargo-packager looks for them first (`<cache>/.cargo-packager/AppImage`, the
    same URLs), readable and runnable by all: cargo-packager 0.11.8 writes them 0764, and appimagetool refuses an
    AppRun that others cannot run ("found 1 ERROR(S) in the AppDir")."""
    arch = target.split("-")[0]
    cache = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / ".cargo-packager" / "AppImage"
    cache.mkdir(parents=True, exist_ok=True)
    tools = {
        f"AppRun-{arch}": f"https://github.com/tauri-apps/binary-releases/releases/download/apprun-old/AppRun-{arch}",
        f"linuxdeploy-{arch}.AppImage":
            f"https://github.com/tauri-apps/binary-releases/releases/download/linuxdeploy/linuxdeploy-{arch}.AppImage",
        "linuxdeploy-plugin-appimage.AppImage": "https://github.com/linuxdeploy/linuxdeploy-plugin-appimage/releases/"
                                                f"download/continuous/linuxdeploy-plugin-appimage-{arch}.AppImage",
    }
    for name, url in tools.items():
        p = cache / name
        if not p.exists():
            tmp = p.with_suffix(".part")
            with urllib.request.urlopen(url, timeout=120) as r, open(tmp, "wb") as f:
                shutil.copyfileobj(r, f)
            tmp.replace(p)
        p.chmod(0o755)


def installer(fmt: str, ver: str, target: str, bins: Path, out: Path) -> Path:
    work = out / f"packager-{fmt}"
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(parents=True)
    cfg = work / "packager.json"
    cfg.write_text(json.dumps(config(ver, bins, work, fmt == "wix"), indent=2), encoding="utf-8")
    env = dict(os.environ)
    if fmt == "appimage":
        appimage_tools(target)
        # linuxdeploy runs its plugin, an AppImage too: unpacked where FUSE is missing (as on CI)
        env["APPIMAGE_EXTRACT_AND_RUN"] = "1"
    cargo = shutil.which("cargo") or "cargo"
    subprocess.run([cargo, "packager", "--config", str(cfg), "--formats", fmt, "--target", target], check=True,
                   cwd=ROOT, env=env)
    made = [p for p in work.rglob("*" + SUFFIX[fmt]) if p.is_file()]
    if len(made) != 1:
        raise SystemExit(f"{fmt}: want one {SUFFIX[fmt]} in {work}, found {made}")
    dest = out / f"wireskein-{ver}-{target}{SUFFIX[fmt]}"
    shutil.move(str(made[0]), dest)
    shutil.rmtree(work)
    sha256(dest)
    return dest


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--target", required=True)
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--binaries", type=Path, help="where the built binaries are (target/TARGET/release)")
    ap.add_argument("--formats", default=DEFAULT_FORMATS.get(platform.system(), "portable"),
                    help="portable, deb, appimage, dmg, wix (comma-separated)")
    a = ap.parse_args(argv)
    bins = a.binaries or ROOT / "target" / a.target / "release"
    a.out.mkdir(parents=True, exist_ok=True)
    ver = version()
    for fmt in [f for f in a.formats.split(",") if f]:
        if fmt == "portable":
            p = portable(ver, a.target, bins, a.out)
        elif fmt in SUFFIX:
            p = installer(fmt, ver, a.target, bins, a.out)
        else:
            raise SystemExit(f"unknown format {fmt}")
        print(p)
    return 0


if __name__ == "__main__":
    sys.exit(main())
