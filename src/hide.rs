//! Starts a program for an AI, and hides the values of its secrets in what it prints.
//!
//! It keeps values out of the conversation when a program logs them. It isn't a wall: a
//! program can print one backwards, or send it somewhere.

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;

/// Shorter ones, like `true` or `3000`, are part of too many other words.
const SHORTEST: usize = 6;
/// How long the start of what may be a value waits for the rest of it.
const PATIENCE: Duration = Duration::from_millis(200);

/// What to look for, longest first, and what to write instead.
#[derive(Clone)]
struct Hidden(Vec<(Vec<u8>, Vec<u8>)>);

impl Hidden {
    fn new(values: &BTreeMap<String, String>) -> Self {
        let mut all = Vec::new();
        for (name, value) in values {
            let instead = format!("[{name} hidden]").into_bytes();
            // Lines too: a key of several lines is often printed with something in between.
            for part in std::iter::once(value.as_str()).chain(value.lines()) {
                let part = part.trim();
                if part.len() >= SHORTEST {
                    all.push((part.as_bytes().to_vec(), instead.clone()));
                }
            }
        }
        all.sort_by(|(a, _), (b, _)| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        all.dedup_by(|(a, _), (b, _)| a == b);
        Self(all)
    }

    /// Takes what can be printed out of `waiting`. What may be the start of a value stays,
    /// unless nothing more is coming.
    fn take(&self, waiting: &mut Vec<u8>, is_last: bool) -> Vec<u8> {
        let mut ready = Vec::with_capacity(waiting.len());
        let mut at = 0;
        'next: while at < waiting.len() {
            let rest = &waiting[at..];
            for (value, instead) in &self.0 {
                if rest.starts_with(value) {
                    ready.extend_from_slice(instead);
                    at += value.len();
                    continue 'next;
                }
                if !is_last && value.starts_with(rest) {
                    break 'next;
                }
            }
            ready.push(rest[0]);
            at += 1;
        }
        waiting.drain(..at);
        ready
    }

    /// Passes everything on as it comes, until the other side closes.
    fn pass_on(self, mut from: impl Read + Send + 'static, mut to: impl Write) {
        let (send, receive) = channel::<Vec<u8>>();
        thread::spawn(move || {
            let mut chunk = [0; 16 * 1024];
            loop {
                match from.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(count) => {
                        if send.send(chunk[..count].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        });
        let mut waiting = Vec::new();
        loop {
            // A question may end in what looks like the start of a value, so don't wait long.
            let next = if waiting.is_empty() {
                receive.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                receive.recv_timeout(PATIENCE)
            };
            let ready = match &next {
                Ok(more) => {
                    waiting.extend_from_slice(more);
                    self.take(&mut waiting, false)
                }
                Err(_) => self.take(&mut waiting, true),
            };
            // Keep reading if nobody listens anymore, or the program would get stuck.
            let _ = to.write_all(&ready).and_then(|()| to.flush());
            if matches!(next, Err(RecvTimeoutError::Disconnected)) {
                break;
            }
        }
    }
}

pub fn run(command: &mut Command, values: &BTreeMap<String, String>) -> io::Result<ExitCode> {
    let hidden = Hidden::new(values);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    signals::pass_on(&child)?;
    let printed = [
        child.stdout.take().map(|from| {
            let hidden = hidden.clone();
            thread::spawn(move || hidden.pass_on(from, io::stdout()))
        }),
        child.stderr.take().map(|from| {
            let hidden = hidden.clone();
            thread::spawn(move || hidden.pass_on(from, io::stderr()))
        }),
    ];
    let status = child.wait()?;
    // Something it left running may hold these open, so don't wait for them forever.
    let (done, all) = channel();
    thread::spawn(move || {
        for one in printed.into_iter().flatten() {
            let _ = one.join();
        }
        let _ = done.send(());
    });
    let _ = all.recv_timeout(Duration::from_secs(2));
    Ok(ExitCode::from(signals::code(status)))
}

/// `cloak` stays in between here, so what's meant for the program has to reach it.
#[cfg(unix)]
mod signals {
    use std::io;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Child, ExitStatus};
    use std::thread;

    use rustix::process::{Pid, Signal, kill_process};
    use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};
    use signal_hook::iterator::Signals;

    pub fn pass_on(child: &Child) -> io::Result<()> {
        let mut signals = Signals::new([SIGHUP, SIGINT, SIGQUIT, SIGTERM])?;
        let child = Pid::from_child(child);
        thread::spawn(move || {
            for signal in &mut signals {
                let signal = match signal {
                    SIGTERM => Signal::TERM,
                    SIGHUP => Signal::HUP,
                    // Ctrl+C goes to both already. `cloak` only has to outlive it.
                    _ => continue,
                };
                let _ = kill_process(child, signal);
            }
        });
        Ok(())
    }

    /// What a shell would answer: 128 and the signal for a program that was stopped by one.
    pub fn code(status: ExitStatus) -> u8 {
        let code = status
            .code()
            .or_else(|| status.signal().map(|signal| 128 + signal));
        code.and_then(|code| u8::try_from(code).ok()).unwrap_or(1)
    }
}

#[cfg(not(unix))]
mod signals {
    use std::io;
    use std::process::{Child, ExitStatus};

    #[allow(clippy::unnecessary_wraps)]
    pub fn pass_on(_: &Child) -> io::Result<()> {
        Ok(())
    }

    pub fn code(status: ExitStatus) -> u8 {
        let code = status.code().unwrap_or(1);
        // Windows has larger ones. Never turn a failure into a zero.
        u8::try_from(code).unwrap_or(1)
    }
}

#[cfg(test)]
mod tests {
    use super::Hidden;
    use std::collections::BTreeMap;

    fn hidden(values: &[(&str, &str)]) -> Hidden {
        let values: BTreeMap<_, _> = values
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        Hidden::new(&values)
    }

    /// The same text in pieces of every size has to come out the same.
    fn check(hidden: &Hidden, text: &str, expected: &str) {
        for size in 1..=text.len() {
            let (mut waiting, mut out) = (Vec::new(), Vec::new());
            for piece in text.as_bytes().chunks(size) {
                waiting.extend_from_slice(piece);
                out.extend(hidden.take(&mut waiting, false));
            }
            out.extend(hidden.take(&mut waiting, true));
            assert_eq!(String::from_utf8(out).unwrap(), expected, "size {size}");
        }
    }

    #[test]
    fn values_are_hidden_however_they_arrive() {
        let all = hidden(&[
            ("KEY", "sk_test_12345"),
            ("LONGER", "sk_test_12345_and_more"),
            ("PORT", "3000"),
            ("CERT", "-----BEGIN-----\r\nabcdefgh\r\n-----END-----\n"),
            ("REPEATS", "aaaaaab"),
        ]);
        check(&all, "key=sk_test_12345;", "key=[KEY hidden];");
        check(
            &all,
            "sk_test_12345_and_more sk_test_12345_and",
            "[LONGER hidden] [KEY hidden]_and",
        );
        check(&all, "on port 3000 sk_test_", "on port 3000 sk_test_");
        check(&all, "> abcdefgh <", "> [CERT hidden] <");
        check(&all, "aaaaaaaab", "aa[REPEATS hidden]");
        check(&all, "é sk_test_12345 é", "é [KEY hidden] é");
        check(&hidden(&[]), "nothing to hide", "nothing to hide");
    }

    #[test]
    fn only_the_start_of_a_value_waits() {
        let all = hidden(&[("KEY", "sk_test_12345")]);
        let mut waiting = b"Continue? sk_te".to_vec();
        assert_eq!(all.take(&mut waiting, false), b"Continue? ");
        assert_eq!(waiting, b"sk_te");
    }
}
