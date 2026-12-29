"""What wireskein-rs's MCP server serves, from Python's (the two are one server in two languages): the tools with their
schemas, the prompts, the resources and the instructions, in crates/wireskein-cli/src/mcp/data.json. Run after changing
them in src/wireskein/mcp.py (tests/test_mcp.py says when the file is behind): python tools/mcp_data.py"""
from __future__ import annotations

import json
from pathlib import Path

OUT = Path(__file__).resolve().parents[1] / "crates/wireskein-cli/src/mcp/data.json"


def text() -> str:
    from wireskein import mcp as m
    doc = {
        "protocols": m.PROTOCOL_VERSIONS, "default_protocol": m.DEFAULT_PROTOCOL, "log_levels": m.LOG_LEVELS,
        "instructions": m.INSTRUCTIONS,
        "tools": [{"name": n, "title": t["title"], "description": t["description"], "inputSchema": t["schema"],
                   "annotations": t["annotations"]} for n, t in m.TOOLS.items()],
        "prompts": [{"name": n, "title": p["title"], "description": p["description"], "arguments": p["arguments"],
                     "text": p["text"], "app": bool(p.get("app"))} for n, p in m.PROMPTS.items()],
        "templates": m.RESOURCE_TEMPLATES, "file_resources": m.FILE_RESOURCES,
        "event_resources": m.EVENT_RESOURCES, "list_events": m.LIST_EVENTS,
        "capture_options": m.CAPTURE_OPTIONS, "recordings": m.RECORDING_SUFFIXES}
    return json.dumps(doc, ensure_ascii=False, indent=1) + "\n"


if __name__ == "__main__":
    OUT.write_text(text(), encoding="utf-8")
    print(f"{OUT}: {OUT.stat().st_size} bytes")
