//! Notices when an AI started `cloak`, so that it uses its own access and not the login of
//! the person at the computer.
//!
//! This is for AIs that mean well. One that wants to can hide the signs, as it runs as the
//! same user and can do whatever they can.

use std::env;

/// What AI tools set for the commands they run, and not for a terminal people type in.
const MARKS: [&str; 10] = [
    "AI_AGENT",
    "CLAUDECODE",
    "CODEX_SANDBOX",
    "CODEX_THREAD_ID",
    "CODEX_CI",
    "ANTIGRAVITY_CONVERSATION_ID",
    "GEMINI_CLI",
    "OPENCODE",
    "COPILOT_CLI",
    "CURSOR_AGENT",
];

/// Tools that are a program in the terminal. An editor isn't here: people type in it too.
#[cfg(unix)]
const PROGRAMS: [&str; 4] = ["claude", "codex", "agy", "opencode"];

pub fn started_this() -> bool {
    MARKS
        .iter()
        .any(|name| env::var_os(name).is_some_and(|value| !value.is_empty()))
        || is_above()
}

/// Whether one of the programs is above this one, whatever they cleared on the way.
#[cfg(unix)]
fn is_above() -> bool {
    let Ok(listed) = std::process::Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,comm="])
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return false;
    };
    above(&String::from_utf8_lossy(&listed.stdout), std::process::id())
}

#[cfg(not(unix))]
fn is_above() -> bool {
    false
}

#[cfg(unix)]
fn above(listed: &str, start: u32) -> bool {
    let all: std::collections::HashMap<u32, (u32, &str)> = listed
        .lines()
        .filter_map(|line| {
            let (pid, rest) = line.trim().split_once(char::is_whitespace)?;
            let (parent, program) = rest.trim_start().split_once(char::is_whitespace)?;
            Some((pid.parse().ok()?, (parent.parse().ok()?, program.trim())))
        })
        .collect();
    let mut pid = start;
    // Deep enough for anything real, and it ends if the list goes in a circle.
    for _ in 0..64 {
        let Some((parent, _)) = all.get(&pid) else {
            return false;
        };
        pid = *parent;
        let program = all.get(&pid).map_or("", |(_, program)| program);
        let name = program.rsplit('/').next().unwrap_or_default();
        if PROGRAMS.contains(&name) {
            return true;
        }
    }
    false
}

#[cfg(all(test, unix))]
mod tests {
    use super::above;

    #[test]
    fn finds_a_tool_above_however_deep() {
        let listed = "    1     0 /sbin/launchd\n   10     1 /Applications/Some App.app/Contents/MacOS/Some App\n   20    10 -zsh\n   30    20 /Users/maya/.local/bin/claude\n   40    30 /bin/zsh\n   50    40 cloak\n   60    20 cloak\n   70    71 a\n   71    70 b\n";
        assert!(above(listed, 50));
        // Its neighbour in the same terminal isn't started by it.
        assert!(!above(listed, 60));
        assert!(!above(listed, 70));
        assert!(!above(listed, 99));
        assert!(!above("", 50));
        // A folder or a longer name isn't the tool.
        assert!(!above("30 1 /opt/claude/bin/node\n50 30 cloak\n", 50));
        assert!(!above("30 1 claudette\n50 30 cloak\n", 50));
    }
}
