"""Protocol tables written in an app run on its analysis (the desktop app's definitions written there: gui-study
§18.140).

A table here is what `protocols/NAME.toml` of a definitions directory holds (wireskein-protocol/1: docs/protocols.md),
given as text rather than a file. It is read as wireskein._declared reads a directory's, and run on the buses the app
analysed as `wireskein --definitions DIR analyze` runs it (wireskein._upper: the protocols on each bus, then those on
each UART pair), so a table gives in the app what it gives on the command line.

The app gives the buses as the analysis exports them, their lowest layers only (`bytes`, `transfers`,
`transactions`, `frames`, `packets`), and reads back what each table found on each (a JSON request a line,
`wireskein-tables/1`: crates/wireskein-view/src/drafts.rs):

    {"format": "wireskein-tables/1", "tables": [{"path": "protocols/link.toml", "text": "..."}], "tick_hz": HZ,
     "claims": [{"protocol", "roles", "params", "score", "layers"}, ...]}
    -> {"tables": [{"path", "name"} | {"path", "error"}],                   each table read, or why it is not
        "claims": [{NAME: {"messages", "checks_passed", "checks_failed", "score"[, "error"]}}, ...],  a bus each
        "relations": [{"protocol", "roles", "score", "messages", "user": true, ...}, ...]}   on UART pairs
    or {"error": "why"}

No code of the user's runs here: a table is data, read by WireSkein's own reader.

    python -m wireskein.tables            a request on standard input, its answer on standard output
    python -m wireskein.tables --serve    a request a line until standard input ends, an answer a line
"""

from __future__ import annotations

import contextlib
import json
import sys
import tomllib

__all__ = ["FORMAT", "run", "serve"]

FORMAT = "wireskein-tables/1"


def _read(tables: list[dict]) -> tuple[dict, list[dict]]:
    """The tables read: name -> protocol, and each one's name or why it is not read."""
    from . import _declared
    protos, said = {}, []
    for t in tables:
        path = str(t.get("path", "?"))
        try:
            p = _declared.Declared(tomllib.loads(str(t.get("text", ""))), path)
            if p.name in protos:
                raise ValueError(f"{path}: {p.name} is declared twice ({protos[p.name].path})")
            protos[p.name] = p
            said.append({"path": path, "name": p.name})
        except Exception as e:  # noqa: BLE001 - a table in error is said so; the others run
            said.append({"path": path, "error": str(e)})
    return protos, said


def run(request: dict) -> dict:
    """One request answered (the module's docstring)."""
    from . import _upper
    from . import plugins as P
    if request.get("format") != FORMAT:
        return {"error": f"not a {FORMAT} request"}
    protos, said = _read(list(request.get("tables") or []))
    claims = list(request.get("claims") or [])
    rate = request.get("tick_hz")
    rate = None if rate is None else float(rate)
    with P.only_protocols(protos):
        ups = [_upper.Upper(float(c.get("score", 0))) for c in claims]
        for c, up in zip(claims, ups):
            _upper._protocols(c, up, rate)
        rels = _upper.pairs(list(zip(claims, ups)), rate)
    return {
        "tables": said,
        "claims": [up.user for up in ups],
        "relations": [r for r in rels if r.get("user")],
    }


def _answer(line: str) -> dict:
    try:
        with contextlib.redirect_stdout(sys.stderr):
            return run(json.loads(line))
    except Exception as e:  # noqa: BLE001 - said in the answer, the worker goes on
        return {"error": f"{type(e).__name__}: {e}"}


def serve(inp=None, out=None) -> int:
    """A request a line from `inp` (standard input) answered a line on `out` (standard output) until it ends."""
    inp = sys.stdin if inp is None else inp
    out = sys.stdout if out is None else out
    for line in inp:
        if not line.strip():
            continue
        out.write(json.dumps(_answer(line)) + "\n")
        out.flush()
    return 0


def main(argv: list[str] | None = None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    if "--serve" in args:
        return serve()
    print(json.dumps(_answer(sys.stdin.read())))
    return 0


if __name__ == "__main__":
    sys.exit(main())
