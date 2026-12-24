//! Finds a program the way a terminal does.
//!
//! On Windows, Rust only looks for `.exe` by itself. But npm, npx, pnpm and yarn are `.cmd`
//! files there. Given the whole name of one, Rust starts it with its arguments quoted safely.

use std::ffi::OsStr;
use std::process::Command;

#[cfg(not(windows))]
pub fn command(name: &OsStr) -> Command {
    Command::new(name)
}

#[cfg(windows)]
pub fn command(name: &OsStr) -> Command {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = find(name, std::env::split_paths(&path))
        // Whole, and with Windows' own slashes, as batch files are started by cmd.exe.
        .and_then(|file| std::path::absolute(file).ok());
    Command::new(found.as_deref().map_or(name, |file| file.as_os_str()))
}

#[cfg(any(windows, test))]
use std::path::{Path, PathBuf};

/// What Windows can start, in the order it looks for them in each folder.
#[cfg(any(windows, test))]
const ENDINGS: [&str; 4] = ["com", "exe", "bat", "cmd"];

/// None when it says its ending itself, or isn't there. The current folder isn't searched, as
/// what's in there may come from anyone.
#[cfg(any(windows, test))]
fn find(name: &OsStr, mut folders: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    let path = Path::new(name);
    let own = path.extension().unwrap_or_default();
    if ENDINGS
        .iter()
        .any(|ending| own.eq_ignore_ascii_case(ending))
    {
        return None;
    }
    let find_in = |folder: &Path| {
        ENDINGS.iter().find_map(|ending| {
            let mut file = name.to_owned();
            file.push(".");
            file.push(ending);
            let file = folder.join(file);
            // Programs from the Microsoft Store are links that can't be followed.
            let is_there = file.symlink_metadata().is_ok_and(|found| !found.is_dir());
            is_there.then_some(file)
        })
    };
    if path.components().count() > 1 {
        return find_in(Path::new(""));
    }
    folders.find_map(|folder| {
        if folder.as_os_str().is_empty() {
            return None;
        }
        find_in(&folder)
    })
}

#[cfg(test)]
mod tests {
    use super::find;
    use std::ffi::OsStr;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn it_finds_what_a_terminal_would() {
        let root = std::env::temp_dir().join(format!("cloak-find-{}", std::process::id()));
        let [first, second] = ["first", "second"].map(|name| root.join(name));
        fs::create_dir_all(first.join("folder.exe")).unwrap();
        fs::create_dir_all(&second).unwrap();
        for file in ["pnpm", "pnpm.cmd", "pnpm.ps1", "both.cmd", "both.exe"] {
            fs::write(first.join(file), "").unwrap();
        }
        for file in ["pnpm.exe", "folder.cmd", "python3.12.exe"] {
            fs::write(second.join(file), "").unwrap();
        }
        let folders = || [PathBuf::new(), first.clone(), second.clone()].into_iter();
        let found = |name: &str| find(OsStr::new(name), folders());

        assert_eq!(found("pnpm"), Some(first.join("pnpm.cmd")));
        assert_eq!(found("both"), Some(first.join("both.exe")));
        assert_eq!(found("folder"), Some(second.join("folder.cmd")));
        assert_eq!(found("python3.12"), Some(second.join("python3.12.exe")));
        assert_eq!(found("pnpm.CMD"), None);
        assert_eq!(found("nothing"), None);
        // With a path it's only there.
        let path = second.join("folder");
        assert_eq!(
            find(path.as_os_str(), folders()),
            Some(second.join("folder.cmd"))
        );
        assert_eq!(find(second.join("both").as_os_str(), folders()), None);
        fs::remove_dir_all(root).unwrap();
    }
}
