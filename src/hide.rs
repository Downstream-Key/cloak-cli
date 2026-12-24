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

/// Shorter ones, like `true` or `3000`, are part of many other words, so they're only hidden
/// as a word of their own.
const ANYWHERE: usize = 6;
/// How long the start of what may be a value waits for the rest of it.
const PATIENCE: Duration = Duration::from_millis(200);

const fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// What was just printed, to tell whether a word can start here. In `\x1b[33m3000` the `m` is
/// the end of a color, and in `\n3000` the `n` belongs to the backslash.
#[derive(Clone, Copy, PartialEq)]
enum After {
    Word,
    Other,
    Backslash,
    Escape,
    Color,
}

impl After {
    const fn then(self, byte: u8) -> Self {
        match (self, byte) {
            (_, 0x1b) => Self::Escape,
            (Self::Escape, b'[') => Self::Color,
            (Self::Color, 0x40..=0x7e) | (Self::Escape | Self::Backslash, _) => Self::Other,
            (Self::Color, _) => Self::Color,
            (_, b'\\') => Self::Backslash,
            _ if is_word(byte) => Self::Word,
            _ => Self::Other,
        }
    }
}

#[derive(Clone)]
struct Part {
    value: Vec<u8>,
    instead: Vec<u8>,
}

impl Part {
    fn can_start(&self, after: After) -> bool {
        self.value.len() >= ANYWHERE
            || after == After::Other
            || (after == After::Word && !is_word(self.value[0]))
    }

    /// Whether `rest` starts with it. None when that depends on what comes next.
    fn is_at(&self, rest: &[u8], is_last: bool) -> Option<bool> {
        if !rest.starts_with(&self.value) {
            let is_start = !is_last && self.value.starts_with(rest);
            return if is_start { None } else { Some(false) };
        }
        let ends_in_word = self.value.last().copied().is_some_and(is_word);
        if self.value.len() >= ANYWHERE || !ends_in_word {
            return Some(true);
        }
        match rest.get(self.value.len()) {
            Some(&next) => Some(!is_word(next)),
            None if is_last => Some(true),
            None => None,
        }
    }
}

/// What to look for, longest first, and what to write instead.
#[derive(Clone)]
struct Hidden {
    parts: Vec<Part>,
    after: After,
}

impl Hidden {
    fn new(values: &BTreeMap<String, String>) -> Self {
        let mut parts: Vec<Part> = Vec::new();
        for (name, value) in values {
            let instead = format!("[{name} hidden]").into_bytes();
            let mut hide = |text: &str| {
                parts.push(Part {
                    value: text.as_bytes().to_vec(),
                    instead: instead.clone(),
                });
            };
            let value = value.trim();
            if !value.is_empty() {
                hide(value);
            }
            // Lines too: a key of several lines is often printed with something in between. Not
            // the short ones, like the { and } of a key in JSON.
            for line in value.lines().map(str::trim) {
                if line.len() >= ANYWHERE {
                    hide(line);
                }
            }
        }
        parts.sort_by(|a, b| {
            let longest = b.value.len().cmp(&a.value.len());
            longest.then_with(|| a.value.cmp(&b.value))
        });
        parts.dedup_by(|a, b| a.value == b.value);
        Self {
            parts,
            after: After::Other,
        }
    }

    /// Takes what can be printed out of `waiting`. What may be the start of a value stays,
    /// unless nothing more is coming.
    fn take(&mut self, waiting: &mut Vec<u8>, is_last: bool) -> Vec<u8> {
        let mut ready = Vec::with_capacity(waiting.len());
        let mut at = 0;
        'next: while at < waiting.len() {
            let rest = &waiting[at..];
            for part in &self.parts {
                if !part.can_start(self.after) {
                    continue;
                }
                match part.is_at(rest, is_last) {
                    Some(true) => {
                        ready.extend_from_slice(&part.instead);
                        at += part.value.len();
                        let last = part.value.last().copied().unwrap_or_default();
                        self.after = After::Other.then(last);
                        continue 'next;
                    }
                    Some(false) => {}
                    None => break 'next,
                }
            }
            ready.push(rest[0]);
            self.after = self.after.then(rest[0]);
            at += 1;
        }
        waiting.drain(..at);
        ready
    }

    /// Passes everything on as it comes, until the other side closes.
    fn pass_on(mut self, mut from: impl Read + Send + 'static, mut to: impl Write) {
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
            let mut hidden = hidden.clone();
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
        check(
            &all,
            "on port 3000 sk_test_",
            "on port [PORT hidden] sk_test_",
        );
        check(&all, "> abcdefgh <", "> [CERT hidden] <");
        check(&all, "aaaaaaaab", "aa[REPEATS hidden]");
        check(&all, "é sk_test_12345 é", "é [KEY hidden] é");
        check(&hidden(&[]), "nothing to hide", "nothing to hide");
    }

    #[test]
    fn short_values_are_hidden_as_words() {
        let all = hidden(&[
            ("EMPTY", ""),
            ("JSON", "{\n  \"id\": 1234567\n}"),
            ("NAME", "Maya"),
            ("ONE", "1"),
            ("PORT", "3000"),
            ("SIGN", "a+"),
            ("WORD", "hidden"),
        ]);
        check(
            &all,
            "NAME=Maya PORT=3000",
            "NAME=[NAME hidden] PORT=[PORT hidden]",
        );
        check(&all, "3000", "[PORT hidden]");
        check(
            &all,
            "http://localhost:3000/ (Maya)",
            "http://localhost:[PORT hidden]/ ([NAME hidden])",
        );
        // Part of something else.
        for text in ["13000 30001 3000_ x3000", "Mayas _Maya Maya2", "{ } 21"] {
            check(&all, text, text);
        }
        check(&all, "a+b ba+", "[SIGN hidden]b ba+");
        // A color ends in a letter, and its own numbers stay.
        check(
            &all,
            "\u{1b}[1;33m3000\u{1b}[0m",
            "\u{1b}[1;33m[PORT hidden]\u{1b}[0m",
        );
        check(
            &all,
            r#"{"log":"up\n3000"}"#,
            r#"{"log":"up\n[PORT hidden]"}"#,
        );
        // What was written instead isn't looked at again.
        check(&all, "hidden", "[WORD hidden]");
    }

    #[test]
    fn only_the_start_of_a_value_waits() {
        let mut all = hidden(&[("KEY", "sk_test_12345")]);
        let mut waiting = b"Continue? sk_te".to_vec();
        assert_eq!(all.take(&mut waiting, false), b"Continue? ");
        assert_eq!(waiting, b"sk_te");
    }
}
