//! How `cloak` looks in a terminal. Scripts and agents get plain text instead: no colours,
//! symbols or questions.

use std::fmt::{self, Display};
use std::io::{self, IsTerminal, Write};
use std::sync::LazyLock;

use anyhow::{Context, Result};
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, read};
use crossterm::{cursor, execute, terminal};

/// Mostly the terminal's own colours, which its theme keeps readable.
#[derive(Clone, Copy)]
pub enum Style {
    Violet,
    Green,
    Amber,
    Red,
    Grey,
    Bold,
}

impl Style {
    fn code(self) -> &'static str {
        match self {
            Self::Violet => "38;5;141",
            Self::Green => "32",
            Self::Amber => "33",
            Self::Red => "31",
            Self::Grey => "90",
            Self::Bold => "1",
        }
    }
}

fn is_plain(stream: &impl IsTerminal) -> bool {
    !stream.is_terminal() || std::env::var_os("TERM").is_some_and(|term| term == "dumb")
}

/// Whether what's printed goes to a person.
pub static FANCY: LazyLock<bool> = LazyLock::new(|| supported() && !is_plain(&io::stdout()));
static FANCY_ERRORS: LazyLock<bool> = LazyLock::new(|| supported() && !is_plain(&io::stderr()));
/// <https://no-color.org>: symbols stay, colours go.
static COLOUR: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty()));

#[cfg(windows)]
fn supported() -> bool {
    // Also what turns it on there.
    crossterm::ansi_support::supports_ansi()
}
#[cfg(not(windows))]
fn supported() -> bool {
    true
}

struct Painted<T>(Style, T, bool);

impl<T: Display> Display for Painted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(style, text, on) = self;
        if *on {
            write!(f, "\x1b[{}m{text}\x1b[0m", style.code())
        } else {
            text.fmt(f)
        }
    }
}

/// In that style when a person reads it, and as it is otherwise.
pub fn paint(style: Style, text: impl Display) -> impl Display {
    Painted(style, text, *FANCY && *COLOUR)
}

/// Something worked. `text` comes without a full stop.
pub fn success(text: impl Display) {
    if *FANCY {
        println!("{} {text}", paint(Style::Green, "✓"));
    } else {
        println!("{text}.");
    }
}

pub fn failure(text: impl Display) {
    if *FANCY_ERRORS {
        eprintln!("{} {text}", Painted(Style::Red, "✗", *COLOUR));
    } else {
        eprintln!("error: {text}");
    }
}

/// The first of several connected steps.
pub fn start(title: &str) {
    println!(
        "{}  {}",
        paint(Style::Violet, "◆"),
        paint(Style::Bold, title)
    );
    line("");
}

/// A line inside the steps.
pub fn line(text: impl Display) {
    let text = format!("{}  {text}", paint(Style::Grey, "│"));
    println!("{}", text.trim_end());
}

/// The last of the steps.
pub fn end(text: impl Display) {
    println!("{}  {text}", paint(Style::Grey, "└"));
}

/// They left a list without picking. It has been said on screen already.
#[derive(Debug)]
pub struct Canceled;

impl Display for Canceled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Canceled. Nothing was changed.")
    }
}
impl std::error::Error for Canceled {}

/// Puts the terminal back however the list ends.
struct Raw;

impl Raw {
    fn new() -> Result<Self> {
        terminal::enable_raw_mode().context("Could not ask in this terminal")?;
        let raw = Self;
        execute!(io::stdout(), cursor::Hide)?;
        Ok(raw)
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), cursor::Show);
        let _ = terminal::disable_raw_mode();
    }
}

/// One step: which of `options` they pick with the arrow keys.
pub fn pick(question: &str, options: &[(String, Style)], start: usize) -> Result<usize> {
    let mut at = start.min(options.len().saturating_sub(1));
    let mut drawn = 0;
    let picked = {
        let _raw = Raw::new()?;
        loop {
            drawn = draw(&list(question, options, at), drawn)?;
            let Event::Key(key) = read()? else {
                continue;
            };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    at = at.checked_sub(1).unwrap_or(options.len() - 1);
                }
                KeyCode::Down | KeyCode::Char('j') => at = (at + 1) % options.len(),
                KeyCode::Enter => break true,
                KeyCode::Esc => break false,
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => break false,
                _ => {}
            }
        }
    };
    draw(&[], drawn)?;
    println!(
        "{}  {}",
        paint(Style::Grey, "◇"),
        paint(Style::Grey, question)
    );
    if !picked {
        line("");
        end(Canceled);
        return Err(Canceled.into());
    }
    line(paint(Style::Grey, &options[at].0));
    line("");
    Ok(at)
}

/// The size, for terminals that don't say too.
fn size() -> (usize, usize) {
    match terminal::size() {
        Ok((width, height)) if width > 0 && height > 0 => (width.into(), height.into()),
        _ => (80, 24),
    }
}

/// Cut to fit: a line that wraps would throw off what's drawn over it next.
fn fit(text: &str, room: usize) -> String {
    if text.chars().count() <= room {
        return text.to_owned();
    }
    let kept: String = text.chars().take(room.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

fn list(question: &str, options: &[(String, Style)], at: usize) -> Vec<String> {
    let (width, height) = size();
    let hint = if width < 44 {
        "↑↓ enter esc"
    } else {
        "↑↓ move   enter select   esc cancel"
    };
    let bar = paint(Style::Violet, "│").to_string();
    let mut lines = vec![format!(
        "{}  {}",
        paint(Style::Violet, "◆"),
        paint(Style::Bold, fit(question, width.saturating_sub(4)))
    )];
    // Only as many as fit, moving along with what's picked.
    let shown = options.len().min(height.saturating_sub(6).max(1));
    let first = (at + 1).saturating_sub(shown);
    for (index, (name, style)) in options.iter().enumerate().skip(first).take(shown) {
        let name = fit(name, width.saturating_sub(6));
        lines.push(if index == at {
            format!("{bar}  {} {}", paint(*style, "●"), paint(Style::Bold, name))
        } else {
            format!("{bar}  {} {}", paint(*style, "○"), paint(Style::Grey, name))
        });
    }
    lines.push(bar);
    lines.push(format!(
        "{}  {}",
        paint(Style::Violet, "└"),
        paint(Style::Grey, fit(hint, width.saturating_sub(4)))
    ));
    lines
}

/// Draws over what was drawn last time, and says how many lines it is now.
fn draw(lines: &[String], over: u16) -> Result<u16> {
    let mut out = io::stdout().lock();
    if over > 0 {
        execute!(out, cursor::MoveToPreviousLine(over))?;
    }
    execute!(out, terminal::Clear(terminal::ClearType::FromCursorDown))?;
    for line in lines {
        write!(out, "{line}\r\n")?;
    }
    out.flush()?;
    Ok(u16::try_from(lines.len())?)
}
