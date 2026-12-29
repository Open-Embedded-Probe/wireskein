//! `wireskein-rs mcp`: the MCP server (Model Context Protocol, stdio) for AI agents, as Python's `wireskein mcp`
//! (docs/interface.md §7.2): the desktop app's automation API behind the `gui_*` tools (`app`), and files analysed and
//! recorded by this command line itself, run again for each. Newline-delimited JSON-RPC 2.0 on stdin / stdout. What it
//! serves (the tools, their schemas, the prompts) is Python's, in data.json (tools/mcp_data.py).

mod app;
mod server;
mod shape;
mod tools;

use crate::{Args, Takes, usage_error};
use std::process::ExitCode;

pub fn mcp(args: &[String]) -> ExitCode {
    let takes = Takes {
        values: &["--file", "--timeout"],
        flags: &[],
        lists: &[],
    };
    let a = match Args::parse(args, &takes) {
        Ok(a) => a,
        Err(e) => return usage_error("mcp", &e),
    };
    if let Some(x) = a.pos.first() {
        return usage_error("mcp", &format!("unrecognized arguments: {x}"));
    }
    let timeout = match a.get("--timeout").map(|v| (v, v.parse::<f64>())) {
        None => 30.0,
        Some((_, Ok(x))) if x.is_finite() && x > 0.0 => x,
        Some((v, _)) => return usage_error("mcp", &format!("argument --timeout: {v}: seconds over 0 are needed")),
    };
    server::serve(a.get("--file").map(Into::into), timeout);
    ExitCode::SUCCESS
}
