//! `spo2 install`: links `spo2` to this program from a folder that needs no password.

use std::fs;
use std::path::{Path, PathBuf};

use crate::command::{Failure, say, unknown};
use crate::settings::home_dir;

pub fn main(args: &[String]) -> Result<u8, Failure> {
    if let Some(arg) = args.first() {
        return Err(unknown(arg));
    }
    let program = own_path()?;
    let folder = home_dir().join(".local/bin");
    let link = folder.join("spo2");
    link_to(&program, &link)?;
    say(format!("Linked {} to {}", link.display(), program.display()));
    if !std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|p| p == folder)) {
        let file = if cfg!(target_os = "macos") { "~/.zshrc" } else { "~/.profile" };
        say(format!("That folder isn't on your PATH yet. Add this to {file}:\n  export PATH=\"$HOME/.local/bin:$PATH\""));
    }
    say("To teach your coding agents about it: spo2 skill install");
    #[cfg(target_os = "linux")]
    crate::linux::service::tell_power_step();
    Ok(0)
}

/// Where this program is, links resolved.
pub fn own_path() -> Result<PathBuf, Failure> {
    std::env::current_exe().and_then(fs::canonicalize).map_err(|e| Failure::nothing(format!("can't find itself: {e}")))
}

/// Points `link` at `target`, replacing an older link but never a real file.
pub fn link_to(target: &Path, link: &Path) -> Result<(), Failure> {
    let write = |path: &Path, e| Failure::nothing(format!("can't write {}: {e}", path.display()));
    if let Some(folder) = link.parent() {
        fs::create_dir_all(folder).map_err(|e| write(folder, e))?;
    }
    if let Ok(there) = fs::symlink_metadata(link) {
        if !there.is_symlink() {
            return Err(Failure::nothing(format!("{} is already there and isn't a link, so it was left alone", link.display())));
        }
        fs::remove_file(link).map_err(|e| write(link, e))?;
    }
    std::os::unix::fs::symlink(target, link).map_err(|e| write(link, e))
}
