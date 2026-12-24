//! `spo2 install` and `spo2 skill`: making the command and its instructions easy to find.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

use super::{Failure, unknown};

const SKILL: &str = include_str!("../../../skill/spo2/SKILL.md");

fn home() -> PathBuf { env::var_os("HOME").unwrap_or_default().into() }

fn failed(what: &Path) -> impl Fn(io::Error) -> Failure + '_ {
    move |e| Failure::nothing(format!("can't write {}: {e}", what.display()))
}

/// Links `spo2` to this program from a folder that needs no password.
pub fn install(args: &[String]) -> Result<i32, Failure> {
    if let Some(flag) = args.first() {
        return Err(unknown(flag));
    }
    let program = env::current_exe().and_then(fs::canonicalize).map_err(|e| Failure::nothing(format!("can't find itself: {e}")))?;
    let folder = home().join(".local/bin");
    let link = folder.join("spo2");
    link_to(&program, &link)?;
    println!("Linked {} to {}", link.display(), program.display());
    if !env::var_os("PATH").is_some_and(|path| env::split_paths(&path).any(|p| p == folder)) {
        println!("That folder isn't on your PATH yet. Add this to ~/.zshrc:\n  export PATH=\"$HOME/.local/bin:$PATH\"");
    }
    println!("To teach your coding agents about it: spo2 skill install");
    Ok(0)
}

/// Points `link` at `target`, replacing an older link but never a real file.
fn link_to(target: &Path, link: &Path) -> Result<(), Failure> {
    if let Some(folder) = link.parent() {
        fs::create_dir_all(folder).map_err(failed(folder))?;
    }
    match fs::symlink_metadata(link) {
        Ok(old) if old.is_symlink() => fs::remove_file(link).map_err(failed(link))?,
        Ok(_) => return Err(Failure::nothing(format!("{} is already there and isn't a link, so it was left alone", link.display()))),
        Err(_) => {}
    }
    std::os::unix::fs::symlink(target, link).map_err(failed(link))
}

/// Prints the skill, or writes it where agents look: `.agents/skills`, which several share, and
/// Claude Code's own folder.
pub fn skill(args: &[String]) -> Result<i32, Failure> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let root = match words[..] {
        [] => {
            print!("{SKILL}");
            return Ok(0);
        }
        ["install"] => home(),
        ["install", "--project"] => env::current_dir().map_err(|e| Failure::nothing(format!("no current folder: {e}")))?,
        _ => return Err(Failure::misuse("try: spo2 skill, spo2 skill install, or spo2 skill install --project")),
    };
    let folder = root.join(".agents/skills/spo2");
    let file = folder.join("SKILL.md");
    fs::create_dir_all(&folder).map_err(failed(&folder))?;
    fs::write(&file, SKILL).map_err(failed(&file))?;
    println!("Wrote {}", file.display());
    // Where the whole skills folder is already shared, a link would point at itself.
    let claude = root.join(".claude");
    let link = claude.join("skills/spo2");
    if claude.is_dir() && fs::canonicalize(&link).ok() != fs::canonicalize(&folder).ok() {
        link_to(Path::new("../../.agents/skills/spo2"), &link)?;
        println!("Linked {}", link.display());
    }
    println!("Agents pick it up in their next session.");
    Ok(0)
}
