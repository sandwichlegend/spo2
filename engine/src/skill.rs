//! `spo2 skill`: prints the skill, or writes it where agents look: `.agents/skills`, which several
//! share, and Claude Code's own folder.

use std::fs;
use std::io::Write;
use std::path::Path;

use crate::command::{Failure, say};
use crate::install::link_to;
use crate::settings::home_dir;

const SKILL: &str = include_str!("../../skill/spo2/SKILL.md");

pub fn main(args: &[String]) -> Result<u8, Failure> {
    let root = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => {
            std::io::stdout().write_all(SKILL.as_bytes()).ok();
            return Ok(0);
        }
        ["install"] => home_dir(),
        ["install", "--project"] => {
            fs::canonicalize(".").map_err(|e| Failure::nothing(format!("no current folder: {e}")))?
        }
        _ => return Err(Failure::misuse("try: spo2 skill, spo2 skill install, or spo2 skill install --project")),
    };
    let folder = root.join(".agents/skills/spo2");
    let file = folder.join("SKILL.md");
    fs::create_dir_all(&folder)
        .and_then(|()| fs::write(&file, SKILL))
        .map_err(|e| Failure::nothing(format!("can't write {}: {e}", file.display())))?;
    say(format!("Wrote {}", file.display()));
    // Where the whole skills folder is already shared, a link would point at itself.
    let claude = root.join(".claude");
    let link = claude.join("skills/spo2");
    if claude.is_dir() && fs::canonicalize(&link).ok() != fs::canonicalize(&folder).ok() {
        link_to(Path::new("../../.agents/skills/spo2"), &link)?;
        say(format!("Linked {}", link.display()));
    }
    say("Agents pick it up in their next session.");
    Ok(0)
}
