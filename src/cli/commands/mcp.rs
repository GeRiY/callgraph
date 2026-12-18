//! `callgraph mcp [--auto-update] [--allow <mappa>]…` — MCP-szerver stdio-n (a CLI mellett egy további használati mód; a CLI
//! változatlan). `--auto-update`: indításkor háttér-szálon frissít (nem blokkolja az indulást; `mcp::autoupdate`).

use std::io::Write;

use crate::cli::Command;
use crate::error::Result;
use crate::skill::SkillHome;

/// Az MCP-szervert indító parancs; a stdout a protokollé, ezért a kapott írókat nem használja.
pub struct McpCommand {
    home: SkillHome,
    auto_update: bool,
    /// A `--allow` mappák (a projekt-gyökéren kívül is elérhető gyökerek).
    allow: Vec<String>,
}

impl McpCommand {
    pub fn new(home: SkillHome, auto_update: bool, allow: Vec<String>) -> Self {
        Self {
            home,
            auto_update,
            allow,
        }
    }
}

impl Command for McpCommand {
    fn run(&self, _out: &mut dyn Write, err: &mut dyn Write) -> Result<i32> {
        if self.auto_update {
            // háttér-szál: azonnal visszatér, a szerver a jelenlegi binárissal indul
            crate::mcp::auto_update(&self.home);
        }
        crate::mcp::serve_stdio(self.home.clone(), &self.allow, err)?;
        Ok(0)
    }
}
