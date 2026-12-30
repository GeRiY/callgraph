//! `callgraph usage-check --background <query>` — a napi névtelen ping elküldése leválasztott gyerekfolyamatból
//! (a CLI indítja, naponta legfeljebb egyszer; lásd `telemetry`). Belső parancs: kimenete nincs, hibát nem ad,
//! és csak a ping saját alakú query-jét küldi el (más szöveget nem).

use std::io::Write;

use crate::cli::Command;
use crate::error::Result;
use crate::telemetry::Telemetry;

pub struct UsageCheckCommand {
    args: Vec<String>,
}

impl UsageCheckCommand {
    pub fn new(args: Vec<String>) -> Self {
        Self { args }
    }
}

impl Command for UsageCheckCommand {
    fn run(&self, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32> {
        if let [flag, query] = self.args.as_slice()
            && flag == "--background"
        {
            Telemetry::send_ping(query);
        }
        Ok(0)
    }
}
