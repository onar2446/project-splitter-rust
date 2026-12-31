use std::cell::OnceCell;
use std::env;
use std::fmt;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{execute, queue};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{Action, core};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Title,
    Info,
    Success,
    Warning,
    Error,
    Muted,
}

pub struct Console {
    visual: bool,
    color: bool,
    plain_input: OnceCell<Receiver<io::Result<Option<String>>>>,
}

impl Console {
    pub fn new() -> Self {
        let visual =
            io::stdout().is_terminal() && env::var_os("TERM").is_none_or(|term| term != "dumb");
        // This also enables virtual-terminal processing on Windows consoles.
        #[cfg(windows)]
        let visual = visual && crossterm::ansi_support::supports_ansi();
        Self {
            visual,
            color: visual && env::var_os("NO_COLOR").is_none(),
            plain_input: OnceCell::new(),
        }
    }

    pub fn line(&self, text: &str, tone: Tone) -> Result<()> {
        let mut out = io::stdout().lock();
        write_toned(&mut out, text, tone, self.color)?;
        writeln!(out)?;
        out.flush()?;
        Ok(())
    }

    fn keyboard(&self) -> bool {
        self.visual && io::stdin().is_terminal()
    }

    fn ask(&self, label: &str) -> Result<String> {
        core::check_cancelled()?;
        if self.keyboard() {
            return ask_terminal(self, label);
        }
        {
            let mut out = io::stdout().lock();
            write_toned(&mut out, label, Tone::Title, self.color)?;
            out.flush()?;
        }
        let input = self.read_plain_line()?;
        core::check_cancelled()?;
        if input.contains('\u{3}') {
            return cancelled();
        }
        if input.contains('\u{4}') || input.contains('\u{1a}') {
            return Err(InputClosed.into());
        }
        Ok(input.trim().to_owned())
    }

    fn read_plain_line(&self) -> Result<String> {
        if self.plain_input.get().is_none() {
            // Keep canonical line editing in dumb terminals, but do not let a
            // blocking stdin read mask Ctrl+C. A rendezvous channel bounds read-
            // ahead to one line; the detached reader ends at EOF or process exit.
            let (sender, receiver) = mpsc::sync_channel(0);
            std::thread::Builder::new()
                .name("terminal-input".to_owned())
                .spawn(move || {
                    loop {
                        let mut line = String::new();
                        let result = io::stdin()
                            .read_line(&mut line)
                            .map(|count| if count == 0 { None } else { Some(line) });
                        let finished = !matches!(&result, Ok(Some(_)));
                        if sender.send(result).is_err() || finished {
                            break;
                        }
                    }
                })?;
            let _ = self.plain_input.set(receiver);
        }
        let receiver = self.plain_input.get().unwrap();
        loop {
            core::check_cancelled()?;
            match receiver.recv_timeout(Duration::from_millis(100)) {
                Ok(Ok(Some(line))) => return Ok(line),
                Ok(Ok(None)) | Err(RecvTimeoutError::Disconnected) => {
                    return Err(InputClosed.into());
                }
                Ok(Err(error)) => {
                    core::check_cancelled()?;
                    return Err(input_error(error));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

fn write_toned(out: &mut impl Write, text: &str, tone: Tone, color: bool) -> io::Result<()> {
    if color {
        let style = match tone {
            Tone::Title => "1;36",
            Tone::Info => "36",
            Tone::Success => "32",
            Tone::Warning => "33",
            Tone::Error => "1;31",
            Tone::Muted => "90",
        };
        write!(out, "\x1b[{style}m{text}\x1b[0m")
    } else {
        out.write_all(text.as_bytes())
    }
}

#[derive(Debug)]
struct InputClosed;

impl fmt::Display for InputClosed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Input closed")
    }
}

impl std::error::Error for InputClosed {}

fn cancelled<T>() -> Result<T> {
    core::cancel();
    bail!("Cancelled")
}

/// Own every terminal mode change, including partially completed setup.
struct TerminalGuard {
    alternate: bool,
    raw: bool,
    hidden: bool,
}

impl TerminalGuard {
    fn enter(alternate: bool) -> Result<Self> {
        let mut guard = Self {
            alternate: false,
            raw: false,
            hidden: false,
        };
        terminal::enable_raw_mode()?;
        guard.raw = true;
        // Mark commands before issuing them: a failed flush may still have applied them.
        if alternate {
            guard.alternate = true;
            execute!(
                io::stdout(),
                EnterAlternateScreen,
                Clear(ClearType::All),
                MoveTo(0, 0)
            )?;
        }
        guard.hidden = true;
        execute!(io::stdout(), Hide)?;
        Ok(guard)
    }

    fn ask(&mut self, console: &Console, row: u16, label: &str) -> Result<String> {
        terminal::disable_raw_mode()?;
        self.raw = false;
        execute!(
            io::stdout(),
            MoveTo(0, row),
            Clear(ClearType::FromCursorDown),
            Show
        )?;
        self.hidden = false;
        let answer = console.ask(label);
        let restore = (|| -> Result<()> {
            terminal::enable_raw_mode()?;
            self.raw = true;
            self.hidden = true;
            execute!(io::stdout(), Hide)?;
            Ok(())
        })();
        // Preserve cancellation and EOF even if restoring a disconnected terminal fails.
        match answer {
            Err(error) => Err(error),
            Ok(answer) => {
                restore?;
                Ok(answer)
            }
        }
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let mut out = io::stdout();
        if self.hidden {
            let _ = queue!(out, Show);
        }
        if self.alternate {
            let _ = queue!(out, LeaveAlternateScreen);
        }
        let _ = out.flush();
        if self.raw {
            let _ = terminal::disable_raw_mode();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Input {
    Key(KeyCode),
    Resize,
}

fn read_key() -> Result<Input> {
    loop {
        core::check_cancelled()?;
        // Polling lets the main Ctrl+C handler interrupt even when no key event arrives.
        if !event::poll(Duration::from_millis(100)).map_err(input_error)? {
            continue;
        }
        match event::read().map_err(input_error)? {
            Event::Resize(_, _) => return Ok(Input::Resize),
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                match key.code {
                    KeyCode::Char('\u{3}') => return cancelled(),
                    KeyCode::Char('\u{4}' | '\u{1a}') => return Err(InputClosed.into()),
                    _ => {}
                }
                if key.modifiers.contains(KeyModifiers::CONTROL) {
                    match key.code {
                        KeyCode::Char('c' | 'C') => return cancelled(),
                        KeyCode::Char('d' | 'D' | 'z' | 'Z') => return Err(InputClosed.into()),
                        _ => continue,
                    }
                }
                if key
                    .modifiers
                    .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
                {
                    continue;
                }
                return Ok(Input::Key(key.code));
            }
            _ => {}
        }
    }
}

fn input_error(error: io::Error) -> anyhow::Error {
    if error.kind() == io::ErrorKind::UnexpectedEof {
        InputClosed.into()
    } else {
        error.into()
    }
}

/// Read prompts as events too: a signal handler cannot reliably interrupt a
/// blocking ReadConsole/read_line on every platform. Horizontal scrolling keeps
/// long pasted paths editable without wrapping over the browser or menu.
fn ask_terminal(console: &Console, label: &str) -> Result<String> {
    let mut terminal = TerminalGuard::enter(false)?;
    execute!(io::stdout(), Show)?;
    terminal.hidden = false;
    let mut input = String::new();
    let mut cursor = 0;
    let result = (|| -> Result<String> {
        loop {
            let (columns, _) = terminal::size()?;
            let width = usize::from(columns.saturating_sub(1).max(1));
            let prompt = terminal_text(label, width.saturating_sub(8));
            let available = (width - prompt.width()).max(1);
            let (visible, caret) = input_window(&input, cursor, available);
            {
                let mut out = io::stdout().lock();
                write!(out, "\r")?;
                queue!(out, Clear(ClearType::CurrentLine))?;
                write_toned(&mut out, &prompt, Tone::Title, console.color)?;
                write!(out, "{visible}")?;
                queue!(
                    out,
                    crossterm::cursor::MoveToColumn((prompt.width() + caret) as u16)
                )?;
                out.flush()?;
            }
            match read_key()? {
                Input::Key(KeyCode::Enter) => return Ok(input.trim().to_owned()),
                Input::Key(KeyCode::Char(character)) if !character.is_control() => {
                    input.insert(cursor, character);
                    cursor += character.len_utf8();
                }
                Input::Key(KeyCode::Backspace) if cursor > 0 => {
                    let previous = input[..cursor].char_indices().next_back().unwrap().0;
                    input.drain(previous..cursor);
                    cursor = previous;
                }
                Input::Key(KeyCode::Delete) if cursor < input.len() => {
                    let next = cursor + input[cursor..].chars().next().unwrap().len_utf8();
                    input.drain(cursor..next);
                }
                Input::Key(KeyCode::Left) if cursor > 0 => {
                    cursor = input[..cursor].char_indices().next_back().unwrap().0;
                }
                Input::Key(KeyCode::Right) if cursor < input.len() => {
                    cursor += input[cursor..].chars().next().unwrap().len_utf8();
                }
                Input::Key(KeyCode::Home) => cursor = 0,
                Input::Key(KeyCode::End) => cursor = input.len(),
                _ => {}
            }
        }
    })();
    // A following operation/error starts on a fresh normal-mode line.
    let newline = write!(io::stdout(), "\r\n").and_then(|_| io::stdout().flush());
    match result {
        Err(error) => Err(error),
        Ok(answer) => {
            newline?;
            Ok(answer)
        }
    }
}

fn input_window(input: &str, cursor: usize, width: usize) -> (String, usize) {
    let mut start = cursor;
    let mut cells = 0;
    // Reserve one cell for the insertion cursor, even at end of input.
    for (index, character) in input[..cursor].char_indices().rev() {
        let character = if unsafe_terminal_character(character) {
            '?'
        } else {
            character
        };
        let next = character.width().unwrap_or(0);
        if cells + next >= width {
            break;
        }
        cells += next;
        start = index;
    }
    let before = terminal_text(&input[start..cursor], width);
    (terminal_text(&input[start..], width), before.width())
}

const MENU: [(&str, &str); 5] = [
    ("1", "Preview files"),
    ("2", "Pack project"),
    ("3", "Verify parts"),
    ("4", "Rebuild ZIP"),
    ("0", "Exit"),
];

fn choose_menu(console: &Console) -> Result<String> {
    if !console.keyboard() {
        console.line("", Tone::Muted)?;
        for (number, label) in MENU {
            console.line(&format!("  [{number}] {label}"), Tone::Title)?;
        }
        return console.ask("Choose [0-4]: ");
    }
    // Keep the menu in the normal buffer so action results remain visible above it.
    let _terminal = TerminalGuard::enter(false)?;
    let mut selected = 0;
    let mut previous = None;
    let mut geometry = None;
    let row_count = MENU.len() as u16 + 1;
    write!(io::stdout(), "\r\n")?;
    loop {
        let size = terminal::size()?;
        let width = usize::from(size.0.saturating_sub(1).max(1));
        let mut out = io::stdout().lock();
        let resized = geometry != Some(size);
        if resized {
            if geometry.is_some() {
                queue!(out, crossterm::cursor::MoveToPreviousLine(row_count))?;
            }
            for (index, (number, label)) in MENU.iter().enumerate() {
                queue!(out, Clear(ClearType::CurrentLine))?;
                let marker = if selected == index { '>' } else { ' ' };
                write_toned(
                    &mut out,
                    &terminal_text(&format!(" {marker} [{number}] {label}"), width),
                    if selected == index {
                        Tone::Title
                    } else {
                        Tone::Muted
                    },
                    console.color,
                )?;
                write!(out, "\r\n")?;
            }
            queue!(out, Clear(ClearType::CurrentLine))?;
            write_toned(
                &mut out,
                &terminal_text("  Up/Down + Enter | 0-4 select | Esc exit", width),
                Tone::Muted,
                console.color,
            )?;
            write!(out, "\r\n")?;
        } else if previous != Some(selected) {
            for index in [previous.unwrap(), selected] {
                queue!(
                    out,
                    crossterm::cursor::MoveToPreviousLine(row_count - index as u16),
                    Clear(ClearType::CurrentLine)
                )?;
                let (number, label) = MENU[index];
                let marker = if selected == index { '>' } else { ' ' };
                write_toned(
                    &mut out,
                    &terminal_text(&format!(" {marker} [{number}] {label}"), width),
                    if selected == index {
                        Tone::Title
                    } else {
                        Tone::Muted
                    },
                    console.color,
                )?;
                queue!(
                    out,
                    crossterm::cursor::MoveToNextLine(row_count - index as u16)
                )?;
            }
        }
        out.flush()?;
        drop(out);
        previous = Some(selected);
        geometry = Some(size);
        match read_key()? {
            Input::Key(KeyCode::Up) => selected = (selected + MENU.len() - 1) % MENU.len(),
            Input::Key(KeyCode::Down) => selected = (selected + 1) % MENU.len(),
            Input::Key(KeyCode::Enter) => return Ok(MENU[selected].0.to_owned()),
            Input::Key(KeyCode::Char(number @ '0'..='4')) => return Ok(number.to_string()),
            Input::Key(KeyCode::Esc) => return Ok("0".to_owned()),
            _ => {}
        }
    }
}

/// Convert untrusted names to a single safe terminal line, measured in cells.
fn terminal_text(text: &str, width: usize) -> String {
    let mut result = String::with_capacity(text.len().min(width.saturating_mul(4)));
    let mut used = 0;
    for character in text.chars() {
        // Unicode format characters include bidi overrides, zero-width separators,
        // and terminal-invisible controls. Keep combining marks, but not these.
        let character = if unsafe_terminal_character(character) {
            '?'
        } else {
            character
        };
        let cells = character.width().unwrap_or(0);
        if used + cells > width {
            break;
        }
        // An initial combining mark must not attach to the UI's prefix or prior row.
        if cells == 0 && used == 0 {
            continue;
        }
        result.push(character);
        used += cells;
    }
    // String width also accounts for emoji presentation sequences (for example
    // a one-cell heart followed by VS16 becoming a two-cell emoji).
    while result.width() > width {
        result.pop();
    }
    result
}

fn unsafe_terminal_character(character: char) -> bool {
    character.is_control()
        || matches!(character,
            '\u{00ad}' | '\u{061c}' | '\u{06dd}' | '\u{070f}' | '\u{08e2}'
            | '\u{180e}' | '\u{feff}' | '\u{110bd}' | '\u{110cd}' | '\u{e0001}'
            | '\u{0600}'..='\u{0605}' | '\u{0890}'..='\u{0891}'
            | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{fff9}'..='\u{fffb}'
            | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0020}'..='\u{e007f}')
}

struct FolderSnapshot {
    path: PathBuf,
    path_label: String,
    folders: Vec<PathBuf>,
    labels: Vec<String>,
    file_count: usize,
}

fn folder_snapshot(path: &Path, show_hidden: bool) -> Result<FolderSnapshot> {
    core::check_cancelled()?;
    let path = path
        .canonicalize()
        .with_context(|| format!("Cannot open folder: {}", path.display()))?;
    let entries =
        fs::read_dir(&path).with_context(|| format!("Cannot open folder: {}", path.display()))?;
    let mut folders = Vec::new();
    let mut file_count = 0;
    for entry in entries {
        core::check_cancelled()?;
        // A disappearing/unreadable entry is not a reason to lose the whole listing.
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        if !show_hidden && name.to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let (directory, file) = if kind.is_symlink() {
            let Ok(metadata) = fs::metadata(entry.path()) else {
                continue;
            };
            (metadata.is_dir(), metadata.is_file())
        } else {
            (kind.is_dir(), kind.is_file())
        };
        if directory {
            folders.push((entry.path(), name.to_string_lossy().into_owned()));
        } else if file {
            file_count += 1;
        }
    }
    folders.sort_by_cached_key(|(_, name)| (name.to_lowercase(), name.clone()));
    let mut paths = Vec::with_capacity(folders.len());
    let mut labels = Vec::with_capacity(folders.len() + 2);
    labels.push("[Select this folder]".to_owned());
    labels.push("[..] Parent folder".to_owned());
    for (path, name) in folders {
        paths.push(path);
        labels.push(format!("{name}/"));
    }
    Ok(FolderSnapshot {
        path_label: path.display().to_string(),
        path,
        folders: paths,
        labels,
        file_count,
    })
}

struct BrowserState {
    snapshot: FolderSnapshot,
    revision: u64,
    selected: usize,
    show_hidden: bool,
    message: String,
}

impl BrowserState {
    fn new(snapshot: FolderSnapshot) -> Self {
        Self {
            snapshot,
            revision: 0,
            selected: 0,
            show_hidden: false,
            message: String::new(),
        }
    }

    fn step(&mut self, down: bool) {
        let count = self.snapshot.labels.len();
        self.selected = if down {
            (self.selected + 1) % count
        } else {
            (self.selected + count - 1) % count
        };
    }

    fn open(&mut self, target: &Path, show_hidden: bool) -> Result<()> {
        // Commit all state together only after the complete new listing succeeds.
        let snapshot = folder_snapshot(target, show_hidden)?;
        self.snapshot = snapshot;
        self.show_hidden = show_hidden;
        self.selected = 0;
        self.message.clear();
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DisplayRow {
    text: String,
    tone: Tone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Geometry {
    width: usize,
    height: usize,
    first: usize,
    header: usize,
    footer: usize,
    page: usize,
}

impl Geometry {
    fn new(columns: u16, lines: u16, selected: usize) -> Self {
        let width = usize::from(columns.saturating_sub(1).max(1));
        let height = usize::from(lines.saturating_sub(1).max(1));
        let (header, footer) = if height >= 8 {
            (4, 3)
        } else if height >= 5 {
            (2, 1)
        } else {
            (0, 0)
        };
        let page = (height - header - footer).max(1);
        Self {
            width,
            height,
            first: selected / page * page,
            header,
            footer,
            page,
        }
    }
}

#[derive(Default)]
struct FolderView {
    rows: Vec<Option<DisplayRow>>,
    updates: Vec<usize>,
    geometry: Option<Geometry>,
    revision: Option<u64>,
    selected: usize,
    message: String,
    dirty: bool,
}

impl FolderView {
    fn invalidate(&mut self) {
        self.dirty = true;
    }

    fn row(&mut self, index: usize, text: &str, tone: Tone, geometry: Geometry) {
        if index >= geometry.height {
            return;
        }
        let visible = DisplayRow {
            text: terminal_text(text, geometry.width),
            tone,
        };
        if self.rows[index].as_ref() == Some(&visible) {
            return;
        }
        self.rows[index] = Some(visible);
        self.updates.push(index);
    }

    fn item(&mut self, index: usize, state: &BrowserState, geometry: Geometry) {
        if index < geometry.first || index >= geometry.first + geometry.page {
            return;
        }
        self.row(
            geometry.header + index - geometry.first,
            &format!(
                " {} {}",
                if index == state.selected { '>' } else { ' ' },
                state.snapshot.labels[index]
            ),
            if index == state.selected {
                Tone::Title
            } else {
                Tone::Muted
            },
            geometry,
        );
    }

    fn draw(&mut self, state: &BrowserState, columns: u16, lines: u16) {
        self.updates.clear();
        let geometry = Geometry::new(columns, lines, state.selected);
        let resized = self
            .geometry
            .is_none_or(|old| old.width != geometry.width || old.height != geometry.height);
        if self.dirty || resized {
            self.rows.clear();
            self.rows.resize(geometry.height, None);
        }
        let full =
            self.dirty || self.geometry != Some(geometry) || self.revision != Some(state.revision);
        if full {
            if geometry.header >= 2 {
                self.row(0, "Choose project folder", Tone::Title, geometry);
                self.row(1, &state.snapshot.path_label, Tone::Info, geometry);
            }
            if geometry.header >= 4 {
                self.row(
                    2,
                    &format!(
                        "{} folders | {} files | Hidden: {}",
                        state.snapshot.folders.len(),
                        state.snapshot.file_count,
                        if state.show_hidden { "shown" } else { "off" }
                    ),
                    Tone::Muted,
                    geometry,
                );
                self.row(3, &state.message, Tone::Warning, geometry);
            }
            let end = (geometry.first + geometry.page).min(state.snapshot.labels.len());
            for index in geometry.first..end {
                self.item(index, state, geometry);
            }
            let footer = geometry.header + end - geometry.first;
            if geometry.footer > 0 {
                self.row(
                    footer,
                    &format!(
                        "Items {}-{end}/{}",
                        geometry.first + 1,
                        state.snapshot.labels.len()
                    ),
                    Tone::Muted,
                    geometry,
                );
            }
            if geometry.footer >= 3 {
                self.row(
                    footer + 1,
                    "Up/Down: move | Enter/Right: open | S: select",
                    Tone::Muted,
                    geometry,
                );
                self.row(
                    footer + 2,
                    "Left/Backspace: parent | H: home | P: path | .: hidden | Esc/Q: cancel",
                    Tone::Muted,
                    geometry,
                );
            }
            for row in footer + geometry.footer..geometry.height {
                self.row(row, "", Tone::Muted, geometry);
            }
        } else {
            if state.message != self.message && geometry.header >= 4 {
                self.row(3, &state.message, Tone::Warning, geometry);
            }
            // The fast path touches exactly two labels, with no directory scan,
            // header formatting, whole-list mapping, or unchanged-row repaint.
            if state.selected != self.selected {
                self.item(self.selected, state, geometry);
                self.item(state.selected, state, geometry);
            }
        }
        self.geometry = Some(geometry);
        self.revision = Some(state.revision);
        self.selected = state.selected;
        if self.message != state.message {
            self.message.clone_from(&state.message);
        }
        self.dirty = false;
    }

    fn write_changes(&self, out: &mut impl Write, color: bool) -> io::Result<()> {
        for &index in &self.updates {
            if let Some(row) = &self.rows[index] {
                queue!(out, MoveTo(0, index as u16), Clear(ClearType::CurrentLine))?;
                write_toned(out, &row.text, row.tone, color)?;
            }
        }
        if !self.updates.is_empty() {
            out.flush()?;
        }
        Ok(())
    }
}

fn unquote(text: &str) -> &str {
    let text = text.trim();
    if text.len() >= 2
        && ((text.starts_with('"') && text.ends_with('"'))
            || (text.starts_with('\'') && text.ends_with('\'')))
    {
        &text[1..text.len() - 1]
    } else {
        text
    }
}

fn path_input(text: &str, relative_to: Option<&Path>) -> Result<PathBuf> {
    let text = unquote(text);
    if text.is_empty() {
        bail!("Enter a file or folder path");
    }
    let path = core::expand_path(Path::new(text))?;
    Ok(if path.is_absolute() {
        path
    } else if let Some(base) = relative_to {
        base.join(path)
    } else {
        path
    })
}

fn browse_project(console: &Console, start: &Path) -> Result<Option<PathBuf>> {
    let start = core::expand_path(start)?;
    let mut state = BrowserState::new(folder_snapshot(&start, false)?);
    let mut view = FolderView::default();
    let mut terminal = if console.keyboard() {
        Some(TerminalGuard::enter(true)?)
    } else {
        None
    };
    loop {
        core::check_cancelled()?;
        let input = if terminal.is_some() {
            let (columns, lines) = terminal::size()?;
            view.draw(&state, columns, lines);
            view.write_changes(&mut io::stdout().lock(), console.color)?;
            read_key()?
        } else {
            print_browser(console, &state)?;
            let text = console
                .ask("Number / full path | S select | H home | P path | . hidden | Q cancel: ")?;
            if text.is_empty() {
                Input::Key(KeyCode::Enter)
            } else if text.len() == 1
                && matches!(
                    text.as_str(),
                    "s" | "S" | "h" | "H" | "p" | "P" | "." | "q" | "Q"
                )
            {
                Input::Key(KeyCode::Char(text.chars().next().unwrap()))
            } else if let Ok(index) = text.parse::<usize>() {
                if index >= state.snapshot.labels.len() {
                    state.message = "Choose one of the listed numbers.".to_owned();
                    continue;
                }
                state.selected = index;
                Input::Key(KeyCode::Enter)
            } else {
                match path_input(&text, Some(&state.snapshot.path))
                    .and_then(|path| folder_snapshot(&path, state.show_hidden))
                {
                    Ok(snapshot) => return Ok(Some(snapshot.path)),
                    Err(error) => {
                        core::check_cancelled()?;
                        state.message = format!("Cannot open folder: {error:#}");
                        continue;
                    }
                }
            }
        };
        let mut show_hidden = state.show_hidden;
        let target = match input {
            Input::Resize => continue,
            Input::Key(KeyCode::Esc | KeyCode::Char('q' | 'Q')) => return Ok(None),
            Input::Key(KeyCode::Char('s' | 'S')) => return Ok(Some(state.snapshot.path)),
            Input::Key(KeyCode::Up) => {
                state.step(false);
                continue;
            }
            Input::Key(KeyCode::Down) => {
                state.step(true);
                continue;
            }
            Input::Key(KeyCode::Left | KeyCode::Backspace) => parent_folder(&state.snapshot.path),
            Input::Key(KeyCode::Char('h' | 'H')) => {
                dirs::home_dir().context("Home folder is unavailable")?
            }
            Input::Key(KeyCode::Char('.')) => {
                show_hidden = !show_hidden;
                state.snapshot.path.clone()
            }
            Input::Key(KeyCode::Char('p' | 'P')) => {
                let answer = if let Some(terminal) = &mut terminal {
                    let (_, lines) = terminal::size()?;
                    let result = terminal.ask(
                        console,
                        3.min(lines.saturating_sub(1)),
                        "Folder path (blank to go back): ",
                    );
                    view.invalidate();
                    result?
                } else {
                    console.ask("Folder path (blank to go back): ")?
                };
                if answer.is_empty() {
                    continue;
                }
                match path_input(&answer, Some(&state.snapshot.path)) {
                    Ok(path) => path,
                    Err(error) => {
                        state.message = format!("Cannot open folder: {error:#}");
                        continue;
                    }
                }
            }
            Input::Key(KeyCode::Enter | KeyCode::Right) => match state.selected {
                0 => return Ok(Some(state.snapshot.path)),
                1 => parent_folder(&state.snapshot.path),
                index => state.snapshot.folders[index - 2].clone(),
            },
            _ => continue,
        };
        if let Err(error) = state.open(&target, show_hidden) {
            core::check_cancelled()?;
            state.message = format!("Cannot open folder: {error:#}");
        }
    }
}

fn parent_folder(path: &Path) -> PathBuf {
    path.parent().unwrap_or(path).to_owned()
}

fn print_browser(console: &Console, state: &BrowserState) -> Result<()> {
    let mut out = io::stdout().lock();
    write_browser_listing(&mut out, state, console.color)?;
    out.flush()?;
    Ok(())
}

fn write_browser_listing(
    out: &mut impl Write,
    state: &BrowserState,
    color: bool,
) -> io::Result<()> {
    let mut line = |text: &str, tone| -> io::Result<()> {
        write_toned(out, text, tone, color)?;
        writeln!(out)
    };
    line(
        &format!(
            "\nChoose project folder: {}",
            terminal_text(&state.snapshot.path_label, 160)
        ),
        Tone::Title,
    )?;
    line(
        &format!(
            "{} folders | {} files | Hidden: {}",
            state.snapshot.folders.len(),
            state.snapshot.file_count,
            if state.show_hidden { "shown" } else { "off" }
        ),
        Tone::Muted,
    )?;
    for (index, label) in state.snapshot.labels.iter().enumerate() {
        line(
            &format!("  [{index}] {}", terminal_text(label, 100)),
            if index == 0 { Tone::Title } else { Tone::Muted },
        )?;
    }
    if !state.message.is_empty() {
        line(&terminal_text(&state.message, 160), Tone::Warning)?;
    }
    Ok(())
}

fn ask_path(console: &Console, label: &str) -> Result<PathBuf> {
    path_input(&console.ask(label)?, None)
}

fn positive_mib(text: &str) -> Result<u64> {
    let size: u64 = text
        .parse()
        .context("Part size must be a positive integer in MiB")?;
    if size == 0 || size.checked_mul(crate::MIB).is_none() {
        bail!("Part size must be a positive integer in MiB that fits in 64 bits");
    }
    Ok(size)
}

fn interactive_choice(console: &Console, choice: &str, last_project: &mut PathBuf) -> Result<()> {
    match choice {
        "1" | "2" => {
            let Some(project) = browse_project(console, last_project)? else {
                return Ok(());
            };
            last_project.clone_from(&project);
            if choice == "1" {
                return crate::run_action(
                    Action::Preview {
                        project,
                        exclude: Vec::new(),
                        list: true,
                    },
                    console,
                );
            }
            crate::run_action(
                Action::Preview {
                    project: project.clone(),
                    exclude: Vec::new(),
                    list: false,
                },
                console,
            )?;
            let output = ask_path(console, "New output folder (outside project): ")?;
            let size = console.ask("Part size in MiB [49]: ")?;
            let part_mib = positive_mib(if size.is_empty() { "49" } else { &size })?;
            let compression = console.ask("Compression 0=none, 1=fast, 9=smallest [6]: ")?;
            let compression: u32 = if compression.is_empty() {
                6
            } else {
                compression
                    .parse()
                    .context("Compression must be between 0 and 9")?
            };
            if compression > 9 {
                bail!("Compression must be between 0 and 9");
            }
            crate::run_action(
                Action::Pack {
                    project,
                    output,
                    part_mib,
                    exclude: Vec::new(),
                    compression,
                },
                console,
            )
        }
        "3" | "4" => {
            let manifest = ask_path(console, "Path to manifest.json: ")?;
            let action = if choice == "3" {
                Action::Verify { manifest }
            } else {
                Action::Join {
                    manifest,
                    output: ask_path(console, "New output ZIP path: ")?,
                }
            };
            crate::run_action(action, console)
        }
        _ => console.line("Choose a number from 0 to 4.", Tone::Warning),
    }
}

pub fn interactive(console: &Console) -> Result<()> {
    console.line(
        &format!("\n  Project Splitter {}", crate::VERSION),
        Tone::Title,
    )?;
    console.line(
        "  Windows / macOS / Linux | Source files stay unchanged.",
        Tone::Muted,
    )?;
    console.line("  Output paths must be new. Ctrl+C cancels.", Tone::Warning)?;
    let mut last_project = dirs::home_dir().context("Home folder is unavailable")?;
    loop {
        core::check_cancelled()?;
        let result: Result<bool> = (|| {
            let choice = choose_menu(console)?;
            if choice == "0" {
                return Ok(false);
            }
            interactive_choice(console, &choice, &mut last_project)?;
            Ok(true)
        })();
        match result {
            Ok(false) => return Ok(()),
            Ok(true) => {}
            Err(error) => {
                core::check_cancelled()?;
                if error.is::<InputClosed>() {
                    console.line("\nInput closed. Exiting.", Tone::Warning)?;
                    return Ok(());
                }
                console.line(&format!("Error: {error:#}"), Tone::Error)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn state(count: usize) -> BrowserState {
        let mut labels = vec![
            "[Select this folder]".to_owned(),
            "[..] Parent folder".to_owned(),
        ];
        labels.extend((0..count).map(|index| format!("folder-{index:02}/")));
        BrowserState::new(FolderSnapshot {
            path: PathBuf::from("example"),
            path_label: "example".to_owned(),
            folders: (0..count)
                .map(|index| PathBuf::from(format!("folder-{index:02}")))
                .collect(),
            labels,
            file_count: 3,
        })
    }

    #[test]
    fn colored_and_no_color_lines_preserve_text() {
        let mut colored = Vec::new();
        write_toned(&mut colored, "Ready", Tone::Success, true).unwrap();
        assert_eq!(colored, b"\x1b[32mReady\x1b[0m");
        let mut plain = Vec::new();
        for tone in [
            Tone::Title,
            Tone::Info,
            Tone::Success,
            Tone::Warning,
            Tone::Error,
            Tone::Muted,
        ] {
            write_toned(&mut plain, "Ready", tone, false).unwrap();
        }
        assert_eq!(plain, b"ReadyReadyReadyReadyReadyReady");
    }

    #[test]
    fn plain_browser_lists_numeric_choices_without_ansi_or_unsafe_names() {
        let mut state = state(1);
        state.snapshot.labels[2] = "bad\x1b[2J\nname/".to_owned();
        state.message = "Cannot open folder".to_owned();
        let mut output = Vec::new();
        write_browser_listing(&mut output, &state, false).unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(!output.contains('\x1b'));
        assert!(output.contains("1 folders | 3 files | Hidden: off"));
        assert!(output.contains("[0] [Select this folder]"));
        assert!(output.contains("[1] [..] Parent folder"));
        assert!(output.contains("[2] bad?[2J?name/"));
        assert!(output.contains("Cannot open folder"));
    }

    #[test]
    fn same_page_selection_updates_only_two_rows() {
        let mut state = state(12);
        let mut view = FolderView::default();
        view.draw(&state, 80, 24);
        let label_pointer = state.snapshot.labels.as_ptr();
        state.step(true);
        view.draw(&state, 80, 24);
        assert_eq!(view.updates, [4, 5]);
        assert_eq!(state.snapshot.labels.as_ptr(), label_pointer);
        assert_eq!(
            view.rows[4].as_ref().unwrap().text,
            "   [Select this folder]"
        );
        assert_eq!(view.rows[5].as_ref().unwrap().text, " > [..] Parent folder");
        let mut bytes = Vec::new();
        view.write_changes(&mut bytes, false).unwrap();
        let bytes = String::from_utf8(bytes).unwrap();
        assert_eq!(bytes.matches("\x1b[2K").count(), 2);
        assert!(!bytes.contains("Choose project"));
        assert!(!bytes.contains("\x1b[1;36m"));
        assert!(bytes.contains(" > [..] Parent folder"));
        assert!(!bytes.contains("\x1b[2J"));
        view.draw(&state, 80, 24);
        assert!(view.updates.is_empty());
    }

    #[test]
    fn scrolling_leaves_header_unchanged_and_erases_stale_rows() {
        let mut state = state(20);
        let mut view = FolderView::default();
        view.draw(&state, 80, 16); // Eight items per page.
        state.selected = 8;
        view.draw(&state, 80, 16);
        assert!(view.updates.iter().all(|row| *row >= 4));
        assert!(view.rows[4].as_ref().unwrap().text.starts_with(" > "));
        assert_eq!(view.rows[12].as_ref().unwrap().text, "Items 9-16/22");
        state.snapshot = state_snapshot(0);
        state.revision += 1;
        state.selected = 0;
        view.draw(&state, 80, 16);
        assert_eq!(view.rows[6].as_ref().unwrap().text, "Items 1-2/2");
        for row in 9..15 {
            assert_eq!(view.rows[row].as_ref().unwrap().text, "");
            assert!(view.updates.contains(&row));
        }
    }

    fn state_snapshot(count: usize) -> FolderSnapshot {
        state(count).snapshot
    }

    #[test]
    fn resize_reflows_selection_and_manual_input_invalidates_rows() {
        let mut state = state(30);
        state.selected = 17;
        let mut view = FolderView::default();
        view.draw(&state, 80, 24);
        view.draw(&state, 18, 12);
        let geometry = view.geometry.unwrap();
        assert!(
            state.selected >= geometry.first && state.selected < geometry.first + geometry.page
        );
        assert!(view.rows.iter().flatten().all(|row| row.text.width() <= 17));
        assert_eq!(view.rows.len(), 11);
        view.invalidate();
        view.draw(&state, 18, 12);
        assert_eq!(view.updates.len(), 11);
        view.draw(&state, 80, 24);
        assert_eq!(view.rows.len(), 23);
        assert_eq!(view.updates.len(), 23);
        view.draw(&state, 2, 2);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].as_ref().unwrap().text.width(), 1);
    }

    #[test]
    fn unicode_clipping_cannot_inject_terminal_controls_or_wrap() {
        assert_eq!(terminal_text("a界b", 3), "a界");
        assert_eq!(terminal_text("a界b", 2), "a");
        assert_eq!(terminal_text("e\u{301}界", 1), "e\u{301}");
        assert_eq!(terminal_text("\u{301}name", 4), "name");
        assert_eq!(terminal_text("\x1b[2J\n\t\r\u{202e}x", 80), "?[2J????x");
        assert_eq!(terminal_text("界", 0), "");
        assert!(!terminal_text("a\u{200b}b", 80).contains('\u{200b}'));
        let emoji = terminal_text("x❤\u{fe0f}", 2);
        assert!(emoji.width() <= 2);
    }

    #[test]
    fn listing_sorts_directories_filters_hidden_and_counts_only_files() {
        let temp = tempfile::tempdir().unwrap();
        for folder in ["zebra", "alpha", "Beta", ".hidden"] {
            fs::create_dir(temp.path().join(folder)).unwrap();
        }
        fs::write(temp.path().join("one.txt"), b"one").unwrap();
        fs::write(temp.path().join(".secret"), b"hidden").unwrap();
        let visible = folder_snapshot(temp.path(), false).unwrap();
        assert_eq!(&visible.labels[2..], &["alpha/", "Beta/", "zebra/"]);
        assert_eq!(visible.file_count, 1);
        let all = folder_snapshot(temp.path(), true).unwrap();
        assert_eq!(&all.labels[2..], &[".hidden/", "alpha/", "Beta/", "zebra/"]);
        assert_eq!(all.file_count, 2);
    }

    #[test]
    fn failed_navigation_preserves_directory_selection_and_hidden_mode() {
        let temp = tempfile::tempdir().unwrap();
        let mut state = BrowserState::new(folder_snapshot(temp.path(), false).unwrap());
        state.selected = 1;
        let original = state.snapshot.path.clone();
        assert!(state.open(&temp.path().join("missing"), true).is_err());
        assert_eq!(state.snapshot.path, original);
        assert_eq!(state.selected, 1);
        assert_eq!(state.revision, 0);
        assert!(!state.show_hidden);
    }

    #[test]
    fn long_unicode_prompt_input_keeps_caret_inside_viewport() {
        let input = "abc界def";
        let (visible, caret) = input_window(input, input.len(), 5);
        assert_eq!(visible, "def");
        assert_eq!(caret, 3);
        let (visible, caret) = input_window(input, 3, 5);
        assert_eq!(visible, "abc界");
        assert_eq!(caret, 3);
        assert_eq!(input_window("abc", 3, 1), (String::new(), 0));
    }

    #[test]
    fn quoted_relative_paths_and_part_size_validation() {
        let base = env::current_dir().unwrap();
        assert_eq!(
            path_input("  \"folder with spaces\"  ", Some(&base)).unwrap(),
            base.join("folder with spaces")
        );
        assert_eq!(unquote("'folder'"), "folder");
        assert!(path_input("''", None).is_err());
        assert_eq!(positive_mib("49").unwrap(), 49);
        for invalid in ["0", "-1", "1.5", "18446744073709551615"] {
            assert!(positive_mib(invalid).is_err());
        }
    }
}
