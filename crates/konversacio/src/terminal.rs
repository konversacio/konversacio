// SPDX-License-Identifier: AGPL-3.0-or-later
//! Lines typed while others arrive. On a terminal what is being typed stays in the last line, and what arrives goes above it;
//! otherwise – a pipe – lines are read and written as they are.
//!
//! The terminal is set with `stty`, which every Unix has: without it the terminal's own line editing is used, and what arrives
//! breaks into what is being typed.

use std::io::{BufRead as _, IsTerminal as _, Read as _, Write as _, stdin, stdout};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

/// What was typed.
#[derive(Debug, PartialEq, Eq)]
pub enum Typed {
    Line(String),
    /// Ctrl+C, Ctrl+D or the end of the input.
    End,
}

/// The line being typed.
#[derive(Debug, Default)]
struct Editor {
    text: String,
    /// The bytes of a character that is not whole yet.
    part: Vec<u8>,
    escape: Escape,
}

/// Where in a key's sequence (an arrow, say) the input is; such keys do nothing here.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Escape {
    #[default]
    None,
    Begun,
    Inside,
}

impl Editor {
    /// Takes a byte from the keyboard; gives what is finished with it.
    fn take(&mut self, byte: u8) -> Option<Typed> {
        match (self.escape, byte) {
            (Escape::Begun, b'[' | b'O') => {
                self.escape = Escape::Inside;
                return None;
            }
            (Escape::Begun, _) => {
                self.escape = Escape::None;
                return None;
            }
            (Escape::Inside, _) => {
                if (0x40..=0x7e).contains(&byte) {
                    self.escape = Escape::None;
                }
                return None;
            }
            (Escape::None, _) => {}
        }
        match byte {
            0x1b => self.escape = Escape::Begun,
            b'\r' | b'\n' => return Some(Typed::Line(std::mem::take(&mut self.text))),
            0x03 => return Some(Typed::End),
            0x04 if self.text.is_empty() => return Some(Typed::End),
            0x08 | 0x7f => {
                self.text.pop();
            }
            // Ctrl+U: the whole line; Ctrl+W: the last word.
            0x15 => self.text.clear(),
            0x17 => {
                let kept = self.text.trim_end().rfind(char::is_whitespace).map_or(0, |at| at + 1);
                self.text.truncate(kept);
            }
            b'\t' => self.text.push(' '),
            0..0x20 => {}
            _ => {
                self.part.push(byte);
                match std::str::from_utf8(&self.part) {
                    Ok(whole) => {
                        self.text.push_str(whole);
                        self.part.clear();
                    }
                    Err(error) if error.error_len().is_some() => self.part.clear(),
                    Err(_) => {}
                }
            }
        }
        None
    }

    /// The end of the line, as far as it fits into `columns`.
    fn shown(&self, columns: usize) -> &str {
        let mut left = columns.saturating_sub(3);
        for (at, c) in self.text.char_indices().rev() {
            // Roughly: from Hangul on, most are two columns wide.
            let wide = if c >= '\u{1100}' { 2 } else { 1 };
            if wide > left {
                return &self.text[at + c.len_utf8()..];
            }
            left -= wide;
        }
        &self.text
    }
}

#[derive(Debug)]
struct Inner {
    editor: Editor,
    /// The terminal's width; none if what is typed is not drawn here.
    columns: Option<usize>,
    /// Whether the program waits for the network: what is typed now is only answered later.
    busy: bool,
}

impl Inner {
    fn draw(&self, above: &str) -> std::io::Result<()> {
        let mut out = stdout().lock();
        match self.columns {
            Some(columns) => write!(out, "\r\x1b[K{above}> {}", self.editor.shown(columns))?,
            None => out.write_all(above.as_bytes())?,
        }
        out.flush()
    }
}

/// The terminal, or what stands for it; as it was before when dropped.
#[derive(Debug)]
pub struct Terminal {
    inner: Arc<Mutex<Inner>>,
    /// How `stty` restores it.
    before: Option<String>,
}

fn stty(arguments: &[&str]) -> Option<String> {
    let done = Command::new("stty").args(arguments).stdin(Stdio::inherit()).stderr(Stdio::null()).output().ok()?;
    done.status.success().then(|| String::from_utf8_lossy(&done.stdout).trim().to_owned())
}

fn columns() -> usize {
    let size = stty(&["size"]);
    size.and_then(|size| size.split_once(' ')?.1.parse().ok()).filter(|columns| *columns > 0).unwrap_or(80)
}

fn lock(inner: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Terminal {
    /// Begins to read; what is typed comes out of the receiver.
    pub fn open() -> (Terminal, Receiver<Typed>) {
        let mut before = None;
        if stdin().is_terminal() && stdout().is_terminal() {
            before = stty(&["-g"])
                .filter(|_| stty(&["-icanon", "-echo", "-isig", "-ixon", "min", "1", "time", "0"]).is_some());
        }
        let columns = before.is_some().then(columns);
        let inner = Arc::new(Mutex::new(Inner { editor: Editor::default(), columns, busy: false }));
        let (typed, receiver) = channel();
        let of_reader = inner.clone();
        thread::spawn(move || if columns.is_some() { keys(&of_reader, &typed) } else { lines(&typed) });
        (Terminal { inner, before }, receiver)
    }

    /// Writes lines above the one being typed.
    pub fn print(&self, lines: &[String]) -> std::io::Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        lock(&self.inner).draw(&(lines.join("\n") + "\n"))
    }

    /// Says whether the program waits for the network.
    pub fn busy(&self, busy: bool) {
        lock(&self.inner).busy = busy;
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Some(before) = &self.before {
            print!("\r\x1b[K");
            let _ = stdout().flush();
            stty(&[before]);
        }
    }
}

fn lines(typed: &Sender<Typed>) {
    for line in stdin().lock().lines() {
        let Ok(line) = line else { break };
        if typed.send(Typed::Line(line)).is_err() {
            return;
        }
    }
    let _ = typed.send(Typed::End);
}

fn keys(inner: &Mutex<Inner>, typed: &Sender<Typed>) {
    let (mut keyboard, mut bytes) = (stdin().lock(), [0; 1024]);
    while let Ok(read @ 1..) = keyboard.read(&mut bytes) {
        let mut inner = lock(inner);
        for byte in &bytes[..read] {
            let Some(done) = inner.editor.take(*byte) else { continue };
            let waits = match &done {
                Typed::Line(line) if inner.busy && !line.is_empty() => format!("… {line}\n"),
                _ => String::new(),
            };
            let ends = done == Typed::End;
            inner.columns = Some(columns());
            if inner.draw(&waits).is_err() || typed.send(done).is_err() || ends {
                return;
            }
        }
        if inner.draw("").is_err() {
            break;
        }
    }
    let _ = typed.send(Typed::End);
}

#[cfg(test)]
mod tests {
    use super::{Editor, Typed};

    fn typed(keys: &[u8]) -> (Vec<Typed>, String) {
        let mut editor = Editor::default();
        let done = keys.iter().filter_map(|byte| editor.take(*byte)).collect();
        (done, editor.text)
    }

    #[test]
    fn a_line_is_edited_by_whole_characters() {
        let line = |text: &str| Typed::Line(text.into());
        assert_eq!(typed("grüß\u{7f}n\n".as_bytes()), (vec![line("grün")], String::new()));
        assert_eq!(typed(b"one two\x17three\rrest"), (vec![line("one three")], "rest".into()));
        assert_eq!(typed(b"gone\x15a\x1b[Db\x1bOA\x1b[1;5Cc"), (vec![], "abc".into()));
        // A byte that belongs to no character is passed over.
        assert_eq!(typed(b"a\xffb"), (vec![], "ab".into()));
    }

    #[test]
    fn control_d_ends_only_an_empty_line() {
        assert_eq!(typed(b"a\x04"), (vec![], "a".into()));
        assert_eq!(typed(b"\x04"), (vec![Typed::End], String::new()));
        assert_eq!(typed(b"a\x03"), (vec![Typed::End], "a".into()));
    }

    #[test]
    fn of_a_long_line_the_end_is_shown() {
        let editor = Editor { text: "0123456789".into(), ..Editor::default() };
        assert_eq!(editor.shown(8), "56789");
        assert_eq!(editor.shown(80), "0123456789");
        let wide = Editor { text: "a漢字".into(), ..Editor::default() };
        assert_eq!(wide.shown(6), "字");
    }
}
