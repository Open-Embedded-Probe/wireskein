//! The desktop app's provider of protocol tables (`drafts::TablesProvider`): Python's `python -m wireskein.tables
//! --serve` (src/wireskein/tables.py), started when a table is first run and kept, as the measurements' Python
//! worker is (`custom_process`: a request a line, an answer a line; started again when it has ended, stopped when it
//! does not answer in time). Not in the web app (no processes there). The apps run the tables with the core
//! (`wireskein_core::declared`); this stands in for it where asked (the desktop app's `WIRESKEIN_TABLES=python`), to
//! compare the two.

use crate::custom_process::{Worker, ask_served, served_pid};
use crate::drafts::TablesProvider;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long the worker has to answer a request (a table's patterns are Python's regular expressions: one that
/// backtracks without end is stopped here).
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// A program that runs protocol tables, kept running.
#[derive(Clone)]
pub struct ProcessTables {
    /// the program and its arguments
    pub program: Vec<String>,
    /// the argument that makes it serve
    pub serve: String,
    pub timeout: Duration,
    worker: Arc<Mutex<Option<Worker>>>,
}

impl ProcessTables {
    pub fn new(program: Vec<String>, serve: &str) -> ProcessTables {
        ProcessTables {
            program,
            serve: serve.into(),
            timeout: TIMEOUT,
            worker: Default::default(),
        }
    }

    /// Python's: `PYTHON -m wireskein.tables --serve` (`python`: else WIRESKEIN_PYTHON, else python3, python on
    /// Windows).
    pub fn python(python: Option<String>) -> ProcessTables {
        let py = python
            .or_else(|| std::env::var("WIRESKEIN_PYTHON").ok().filter(|x| !x.is_empty()))
            .unwrap_or_else(|| if cfg!(windows) { "python" } else { "python3" }.into());
        ProcessTables::new(vec![py, "-P".into(), "-m".into(), "wireskein.tables".into()], "--serve")
    }

    /// The process id of the program serving, while it runs.
    pub fn worker_pid(&self) -> Option<u32> {
        served_pid(&self.worker)
    }
}

impl TablesProvider for ProcessTables {
    fn run(&self, request: &Value) -> Result<Value, String> {
        let req = serde_json::to_vec(request).map_err(|e| e.to_string())?;
        ask_served(&self.program, &self.serve, self.timeout, &self.worker, req)
    }
    fn stop(&self) {
        self.worker.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}
