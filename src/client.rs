//! Connection from platoon to a session host, plus the emulator screen it draws from.

use crate::host::{F_INPUT, F_OUTPUT, F_RESIZE, SCROLLBACK, read_frame, size_payload, vt_size, write_frame};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::{
    io,
    net::Shutdown,
    os::unix::net::UnixStream,
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

/// How soon after connecting again a window gives up when its connection closes once more: a host that keeps closing
/// it is not chased in a loop, and the window ends as if the session had.
pub const RECONNECT_GAP: Duration = Duration::from_secs(1);

/// The window's emulator of the session's screen, which also catches what the session asks to put on the clipboard.
pub type Emulator = vt100::Parser<SessionCopy>;

/// What the session last asked to put on the clipboard (OSC 52: Claude Code's full screen mode copies its own
/// selection that way), decoded, until the app takes it (`Client::take_copy`). Only the newest is kept: each copy
/// replaces the one before on a clipboard anyway.
#[derive(Default)]
pub struct SessionCopy(Option<String>);

impl vt100::Callbacks for SessionCopy {
    /// Whichever selection the program names (the clipboard, the primary selection, ...), it goes where platoon copies
    /// to. A text that can't be read, or is too big, is ignored (`clipboard::from_osc52`).
    fn copy_to_clipboard(&mut self, _: &mut vt100::Screen, _which: &[u8], data: &[u8]) {
        if let Some(text) = crate::clipboard::from_osc52(data) {
            self.0 = Some(text);
        }
    }
    // A request to read the clipboard (`paste_from_clipboard`) keeps the default, which does nothing: the user's
    // clipboard is never handed to the program.
}

fn session_emulator(rows: u16, cols: u16) -> Emulator {
    let (r, c) = vt_size(rows, cols);
    vt100::Parser::new_with_callbacks(r, c, SCROLLBACK, SessionCopy::default())
}

/// What the mouse did, as a session that has asked to hear it is told.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mouse {
    /// The left button went down.
    Press,
    /// The pointer moved to another cell with the left button held.
    Drag,
    /// The left button was let go.
    Release,
    Wheel {
        up: bool,
    },
    /// The pointer moved to another cell with no button held (what Claude Code's links and buttons react to).
    Hover,
}

impl Mouse {
    /// The session's mouse mode asks to hear this: every mode the presses and the wheel, all but the press-only one
    /// (X10) the releases, only the two that follow the pointer the drags, and only the one that follows every motion
    /// (1003) the pointer moving with no button held.
    fn heard_in(self, mode: vt100::MouseProtocolMode) -> bool {
        use vt100::MouseProtocolMode::{AnyMotion, ButtonMotion, None, Press};
        match self {
            _ if mode == None => false,
            Mouse::Drag => matches!(mode, ButtonMotion | AnyMotion),
            Mouse::Hover => mode == AnyMotion,
            Mouse::Release => mode != Press,
            Mouse::Press | Mouse::Wheel { .. } => true,
        }
    }
}

pub struct Client {
    pub parser: Arc<Mutex<Emulator>>,
    stream: UnixStream,
    closed: Arc<AtomicBool>,
    size: (u16, u16),
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Client {
    pub fn connect(sock: &Path, rows: u16, cols: u16) -> io::Result<Self> {
        let stream = UnixStream::connect(sock)?;
        let mut writer = stream.try_clone()?;
        write_frame(&mut writer, F_RESIZE, &size_payload(rows, cols))?;
        let parser = Arc::new(Mutex::new(session_emulator(rows, cols)));
        let closed = Arc::new(AtomicBool::new(false));
        let p = parser.clone();
        read_output(stream.try_clone()?, closed.clone(), move |payload| lock(&p).process(payload));
        Ok(Self { parser, stream, closed, size: (rows, cols) })
    }

    /// A client with nothing behind it, for tests: the emulator is fed by hand, and what the client writes
    /// can be read from the other end of the pair (the "host").
    #[cfg(test)]
    pub fn for_test(rows: u16, cols: u16) -> (Self, UnixStream) {
        let (stream, host) = UnixStream::pair().unwrap();
        let parser = Arc::new(Mutex::new(session_emulator(rows, cols)));
        (Self { parser, stream, closed: Arc::new(AtomicBool::new(false)), size: (rows, cols) }, host)
    }

    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    pub fn write(&mut self, bytes: &[u8]) {
        if write_frame(&mut self.stream, F_INPUT, bytes).is_err() {
            self.closed.store(true, Ordering::Relaxed);
        }
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        if self.size == (rows, cols) {
            return;
        }
        self.size = (rows, cols);
        let _ = write_frame(&mut self.stream, F_RESIZE, &size_payload(rows, cols));
        let (r, c) = vt_size(rows, cols);
        lock(&self.parser).screen_mut().set_size(r, c);
    }

    pub fn scroll(&self, delta: i32) {
        let mut p = lock(&self.parser);
        let cur = p.screen().scrollback() as i32;
        p.screen_mut().set_scrollback((cur + delta).max(0) as usize);
    }

    pub fn reset_scroll(&self) {
        lock(&self.parser).screen_mut().set_scrollback(0);
    }

    /// Read the session's whole text (`select::History`): what is kept above its screen as well as the screen.
    pub fn history<R>(&self, read: impl FnOnce(&crate::select::History) -> R) -> R {
        let mut p = lock(&self.parser);
        read(&crate::select::History::new(p.screen_mut()))
    }

    /// The session has asked to hear the mouse (Claude's full screen mode does): the wheel goes to it, and so does a
    /// press on its text with its drag and release (it selects by itself), and platoon has no scrollback of its own to
    /// move.
    pub fn wants_mouse(&self) -> bool {
        lock(&self.parser).screen().mouse_protocol_mode() != vt100::MouseProtocolMode::None
    }

    pub fn app_cursor(&self) -> bool {
        lock(&self.parser).screen().application_cursor()
    }

    /// What to send the session for this mouse event at this cell (1-based, within the session's screen), with the
    /// modifier keys `held`, or None when the session has not asked to hear it: then the wheel is ours, to scroll what
    /// we have. Empty when it has asked but the cell cannot be told to it (a very wide screen): the event is dropped.
    pub fn mouse_report(&self, what: Mouse, col: u16, row: u16, held: KeyModifiers) -> Option<Vec<u8>> {
        let p = lock(&self.parser);
        let screen = p.screen();
        if !what.heard_in(screen.mouse_protocol_mode()) {
            return None;
        }
        Some(mouse_report(what, col, row, held, screen.mouse_protocol_encoding()).unwrap_or_default())
    }

    /// What the session has asked to put on the clipboard since this was last asked, taken.
    pub fn take_copy(&self) -> Option<String> {
        lock(&self.parser).callbacks_mut().0.take()
    }
}

/// The report a terminal sends for a mouse event at a 1-based cell, in the way the session asked for. The button is
/// numbered as terminals do: the left one 0, plus 32 while it moves held, the wheel 64 up and 65 down, a move with no
/// button 35 (no button is 3); the modifier keys held add their bits, shift 4, alt 8 and ctrl 16, in every report and
/// every encoding (Claude Code's full screen mode selects to a Shift-click). A release is SGR's lowercase `m` with
/// the button that was let go; the older encodings can't say which, and send button 3. None when the cell does not
/// fit the encoding (the plain one stops at 223).
pub fn mouse_report(what: Mouse, col: u16, row: u16, held: KeyModifiers, encoding: vt100::MouseProtocolEncoding) -> Option<Vec<u8>> {
    let button = match what {
        Mouse::Press | Mouse::Release => 0u16,
        Mouse::Drag => 32,
        Mouse::Wheel { up } => 64 + u16::from(!up),
        Mouse::Hover => 35,
    };
    let release = what == Mouse::Release;
    let mods = [(KeyModifiers::SHIFT, 4), (KeyModifiers::ALT, 8), (KeyModifiers::CONTROL, 16)]
        .into_iter()
        .filter(|(m, _)| held.contains(*m))
        .map(|(_, bit)| bit)
        .sum::<u16>();
    let plain_button = if release { 3 } else { button } + mods;
    let button = button + mods;
    match encoding {
        vt100::MouseProtocolEncoding::Sgr => Some(format!("\x1b[<{button};{col};{row}{}", if release { 'm' } else { 'M' }).into_bytes()),
        vt100::MouseProtocolEncoding::Default => {
            let byte = |v: u16| u8::try_from(v.saturating_add(32)).ok();
            Some(vec![0x1b, b'[', b'M', byte(plain_button)?, byte(col)?, byte(row)?])
        }
        vt100::MouseProtocolEncoding::Utf8 => {
            // Each value is a character, so it can go as far as two bytes (2015).
            let mut out = b"\x1b[M".to_vec();
            for v in [plain_button, col, row] {
                let c = char::from_u32(u32::from(v) + 32).filter(|c| *c <= '\u{7ff}')?;
                out.extend_from_slice(c.to_string().as_bytes());
            }
            Some(out)
        }
    }
}

/// Read the host's output on a thread of its own, handing each piece to `feed` (the emulator), until the connection
/// ends. However the thread ends, `closed` says so, a panic inside `feed` included: a window is never left showing a
/// screen nothing updates any more while it looks connected.
fn read_output(mut reader: UnixStream, closed: Arc<AtomicBool>, mut feed: impl FnMut(&[u8]) + Send + 'static) {
    thread::spawn(move || {
        let _ended = SaysClosed(closed);
        while let Ok((kind, payload)) = read_frame(&mut reader) {
            if kind == F_OUTPUT {
                feed(&payload);
            }
        }
    });
}

/// Marks the connection closed when dropped, which also happens when its thread panics.
struct SaysClosed(Arc<AtomicBool>);

impl Drop for SaysClosed {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Drop for Client {
    /// Detaching only closes our connection; the host and claude keep running.
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

/// Bytes a terminal would send for this key press.
pub fn key_bytes(k: KeyEvent, app_cursor: bool) -> Vec<u8> {
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    let alt = k.modifiers.contains(KeyModifiers::ALT);
    let shift = k.modifiers.contains(KeyModifiers::SHIFT);
    // xterm modifier parameter: 1 + shift(1) + alt(2) + ctrl(4)
    let m = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;
    let esc = |s: &str| s.as_bytes().to_vec();
    let with_esc = |mut v: Vec<u8>| {
        if alt {
            v.insert(0, 0x1b);
        }
        v
    };
    let cursor = |c: char| {
        if m > 1 {
            format!("\x1b[1;{m}{c}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{c}").into_bytes()
        } else {
            format!("\x1b[{c}").into_bytes()
        }
    };
    let tilde = |n: u8| {
        if m > 1 { format!("\x1b[{n};{m}~").into_bytes() } else { format!("\x1b[{n}~").into_bytes() }
    };
    match k.code {
        KeyCode::Char(c) => {
            if ctrl {
                // A terminal sends Ctrl+\ ] ^ _ as 0x1c to 0x1f, which crossterm reads back as Ctrl+4 to Ctrl+7 (the
                // keys that send the same bytes on a VT220): Ctrl+] (Claude Code opens the link under its cursor with
                // it) arrives here as Ctrl+5.
                let b = match c {
                    'a'..='z' | 'A'..='Z' => Some(c.to_ascii_lowercase() as u8 - b'a' + 1),
                    ' ' | '@' | '2' => Some(0),
                    '[' => Some(27),
                    '\\' | '4' => Some(28),
                    ']' | '5' => Some(29),
                    '^' | '6' => Some(30),
                    '_' | '/' | '7' => Some(31),
                    _ => None,
                };
                if let Some(b) = b {
                    return with_esc(vec![b]);
                }
            }
            with_esc(c.to_string().into_bytes())
        }
        KeyCode::Enter => with_esc(vec![b'\r']),
        KeyCode::Backspace => with_esc(vec![0x7f]),
        KeyCode::Tab => with_esc(vec![b'\t']),
        KeyCode::BackTab => esc("\x1b[Z"),
        KeyCode::Esc => with_esc(vec![0x1b]),
        KeyCode::Up => cursor('A'),
        KeyCode::Down => cursor('B'),
        KeyCode::Right => cursor('C'),
        KeyCode::Left => cursor('D'),
        KeyCode::Home => cursor('H'),
        KeyCode::End => cursor('F'),
        KeyCode::Insert => tilde(2),
        KeyCode::Delete => tilde(3),
        KeyCode::PageUp => tilde(5),
        KeyCode::PageDown => tilde(6),
        KeyCode::F(n @ 1..=4) => format!("\x1bO{}", ['P', 'Q', 'R', 'S'][n as usize - 1]).into_bytes(),
        KeyCode::F(n @ 5..=12) => tilde([15, 17, 18, 19, 20, 21, 23, 24][n as usize - 5]),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Client, F_OUTPUT, Mouse, key_bytes, mouse_report, read_output, write_frame};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::{
        os::unix::net::UnixStream,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::{Duration, Instant},
    };
    use vt100::MouseProtocolEncoding::{Default, Sgr, Utf8};

    const NONE: KeyModifiers = KeyModifiers::NONE;
    const SHIFT: KeyModifiers = KeyModifiers::SHIFT;
    const ALT: KeyModifiers = KeyModifiers::ALT;
    const CTRL: KeyModifiers = KeyModifiers::CONTROL;

    fn wheel_report(up: bool, col: u16, row: u16, encoding: vt100::MouseProtocolEncoding) -> Option<Vec<u8>> {
        mouse_report(Mouse::Wheel { up }, col, row, NONE, encoding)
    }

    fn closed_within(closed: &AtomicBool, wait: Duration) -> bool {
        let start = Instant::now();
        while !closed.load(Ordering::Relaxed) && start.elapsed() < wait {
            std::thread::sleep(Duration::from_millis(10));
        }
        closed.load(Ordering::Relaxed)
    }

    #[test]
    fn a_reader_that_dies_on_what_it_was_sent_says_the_connection_is_closed() {
        let (mut host, window) = UnixStream::pair().unwrap();
        let closed = Arc::new(AtomicBool::new(false));
        // Stands in for the emulator failing on some output (the host's connection stays open throughout).
        read_output(window, closed.clone(), |payload| {
            if payload == b"poison" {
                panic!("a stand-in for the emulator failing on its input (expected by this test)");
            }
        });
        write_frame(&mut host, F_OUTPUT, b"fine").unwrap();
        assert!(!closed_within(&closed, Duration::from_millis(200)), "output it can take keeps it open");
        write_frame(&mut host, F_OUTPUT, b"poison").unwrap();
        assert!(closed_within(&closed, Duration::from_secs(5)), "the window must learn that nothing will update its screen");
    }

    #[test]
    fn a_reader_whose_host_closes_the_connection_says_so() {
        let (host, window) = UnixStream::pair().unwrap();
        let closed = Arc::new(AtomicBool::new(false));
        read_output(window, closed.clone(), |_| {});
        host.shutdown(std::net::Shutdown::Both).unwrap();
        assert!(closed_within(&closed, Duration::from_secs(5)));
    }

    #[test]
    fn sgr_reports_carry_the_button_and_the_cell_as_numbers() {
        assert_eq!(wheel_report(true, 10, 5, Sgr).unwrap(), b"\x1b[<64;10;5M");
        assert_eq!(wheel_report(false, 78, 21, Sgr).unwrap(), b"\x1b[<65;78;21M");
        assert_eq!(wheel_report(true, 300, 400, Sgr).unwrap(), b"\x1b[<64;300;400M", "no limit on the size of the screen");
    }

    #[test]
    fn plain_reports_add_32_to_each_value_and_stop_at_223() {
        assert_eq!(wheel_report(true, 10, 5, Default).unwrap(), [0x1b, b'[', b'M', 96, 42, 37]);
        assert_eq!(wheel_report(false, 1, 1, Default).unwrap(), [0x1b, b'[', b'M', 97, 33, 33]);
        assert_eq!(wheel_report(true, 223, 223, Default).unwrap(), [0x1b, b'[', b'M', 96, 255, 255]);
        assert_eq!(wheel_report(true, 224, 5, Default), None);
        assert_eq!(wheel_report(true, 5, 224, Default), None);
    }

    #[test]
    fn utf8_reports_are_the_plain_ones_with_each_value_a_character() {
        // Small cells are one byte each, the same as the plain report.
        assert_eq!(wheel_report(true, 10, 5, Utf8), wheel_report(true, 10, 5, Default));
        // Past 95 the characters need two bytes: 32 + 200 = 232 = U+00E8.
        assert_eq!(wheel_report(false, 200, 5, Utf8).unwrap(), "\x1b[M\u{61}\u{e8}\u{25}".as_bytes());
        assert_eq!(wheel_report(true, 2015, 2015, Utf8).unwrap().len(), 3 + 1 + 2 + 2);
        assert_eq!(wheel_report(true, 2016, 5, Utf8), None, "past what two bytes hold");
    }

    #[test]
    fn the_left_button_is_0_held_while_moving_32_and_a_release_is_lowercase_in_sgr_and_button_3_otherwise() {
        assert_eq!(mouse_report(Mouse::Press, 10, 5, NONE, Sgr).unwrap(), b"\x1b[<0;10;5M");
        assert_eq!(mouse_report(Mouse::Drag, 11, 4, NONE, Sgr).unwrap(), b"\x1b[<32;11;4M");
        assert_eq!(mouse_report(Mouse::Release, 12, 4, NONE, Sgr).unwrap(), b"\x1b[<0;12;4m");
        assert_eq!(mouse_report(Mouse::Press, 10, 5, NONE, Default).unwrap(), [0x1b, b'[', b'M', 32, 42, 37]);
        assert_eq!(mouse_report(Mouse::Drag, 10, 5, NONE, Default).unwrap(), [0x1b, b'[', b'M', 64, 42, 37]);
        assert_eq!(mouse_report(Mouse::Release, 10, 5, NONE, Default).unwrap(), [0x1b, b'[', b'M', 35, 42, 37]);
        assert_eq!(mouse_report(Mouse::Release, 200, 5, NONE, Utf8).unwrap(), "\x1b[M\u{23}\u{e8}\u{25}".as_bytes());
        assert_eq!(mouse_report(Mouse::Press, 224, 5, NONE, Default), None, "past what the plain encoding can say");
        assert_eq!(mouse_report(Mouse::Press, u16::MAX, 5, NONE, Default), None, "and no overflow on the way");
    }

    #[test]
    fn the_keys_held_add_shift_4_alt_8_and_ctrl_16_to_every_report_in_every_encoding() {
        // A Shift-click: the press, the drag and the release all carry it, as xterm and the terminals after it send.
        assert_eq!(mouse_report(Mouse::Press, 10, 5, SHIFT, Sgr).unwrap(), b"\x1b[<4;10;5M");
        assert_eq!(mouse_report(Mouse::Drag, 11, 5, SHIFT, Sgr).unwrap(), b"\x1b[<36;11;5M");
        assert_eq!(mouse_report(Mouse::Release, 11, 5, SHIFT, Sgr).unwrap(), b"\x1b[<4;11;5m");
        assert_eq!(mouse_report(Mouse::Press, 10, 5, ALT, Sgr).unwrap(), b"\x1b[<8;10;5M");
        assert_eq!(mouse_report(Mouse::Press, 10, 5, CTRL, Sgr).unwrap(), b"\x1b[<16;10;5M");
        assert_eq!(mouse_report(Mouse::Press, 10, 5, SHIFT | ALT | CTRL, Sgr).unwrap(), b"\x1b[<28;10;5M");
        assert_eq!(mouse_report(Mouse::Wheel { up: true }, 10, 5, CTRL, Sgr).unwrap(), b"\x1b[<80;10;5M");
        // The plain encoding: each value plus 32; a release is button 3, still with the keys held.
        assert_eq!(mouse_report(Mouse::Press, 10, 5, SHIFT, Default).unwrap(), [0x1b, b'[', b'M', 32 + 4, 42, 37]);
        assert_eq!(mouse_report(Mouse::Drag, 10, 5, SHIFT, Default).unwrap(), [0x1b, b'[', b'M', 32 + 36, 42, 37]);
        assert_eq!(mouse_report(Mouse::Release, 10, 5, SHIFT, Default).unwrap(), [0x1b, b'[', b'M', 32 + 3 + 4, 42, 37]);
        assert_eq!(mouse_report(Mouse::Press, 10, 5, SHIFT | ALT | CTRL, Default).unwrap(), [0x1b, b'[', b'M', 32 + 28, 42, 37]);
        // UTF-8: the same values, each a character.
        assert_eq!(mouse_report(Mouse::Press, 10, 5, SHIFT, Utf8), mouse_report(Mouse::Press, 10, 5, SHIFT, Default));
        assert_eq!(mouse_report(Mouse::Release, 200, 5, SHIFT, Utf8).unwrap(), "\x1b[M\u{27}\u{e8}\u{25}".as_bytes());
        // A key platoon doesn't pass on (the terminal's super key, say) changes nothing.
        assert_eq!(mouse_report(Mouse::Press, 10, 5, KeyModifiers::SUPER, Sgr).unwrap(), b"\x1b[<0;10;5M");
    }

    #[test]
    fn a_move_with_no_button_is_button_35_and_only_the_every_motion_mode_hears_it() {
        assert_eq!(mouse_report(Mouse::Hover, 10, 5, NONE, Sgr).unwrap(), b"\x1b[<35;10;5M");
        assert_eq!(mouse_report(Mouse::Hover, 10, 5, SHIFT, Sgr).unwrap(), b"\x1b[<39;10;5M");
        assert_eq!(mouse_report(Mouse::Hover, 10, 5, NONE, Default).unwrap(), [0x1b, b'[', b'M', 32 + 35, 42, 37]);
        let hears = |setup: &str| client_after(setup).mouse_report(Mouse::Hover, 1, 1, NONE).is_some();
        assert!(hears("\x1b[?1003h\x1b[?1006h"));
        for setup in ["", "\x1b[?9h", "\x1b[?1000h", "\x1b[?1002h\x1b[?1006h", "\x1b[?1003h\x1b[?1003l"] {
            assert!(!hears(setup), "{setup:?}");
        }
    }

    #[test]
    fn shift_left_and_ctrl_bracket_are_sent_as_a_terminal_sends_them() {
        let key = |code, m| key_bytes(KeyEvent::new(code, m), false);
        // Shift+Left at Claude Code's empty prompt starts its keyboard selection: xterm's form with modifier 2.
        assert_eq!(key(KeyCode::Left, SHIFT), b"\x1b[1;2D");
        assert_eq!(key_bytes(KeyEvent::new(KeyCode::Left, SHIFT), true), b"\x1b[1;2D", "with the cursor keys in application mode too");
        assert_eq!(key(KeyCode::Right, SHIFT), b"\x1b[1;2C");
        // Ctrl+] opens the link under Claude Code's cursor: 0x1d. crossterm reads that byte back as Ctrl+5.
        assert_eq!(key(KeyCode::Char(']'), CTRL), [0x1d]);
        assert_eq!(key(KeyCode::Char('5'), CTRL), [0x1d]);
        // Its neighbors, read back the same way: Ctrl+\ (Ctrl+4), Ctrl+^ (Ctrl+6), Ctrl+_ (Ctrl+7).
        assert_eq!(key(KeyCode::Char('4'), CTRL), [0x1c]);
        assert_eq!(key(KeyCode::Char('6'), CTRL), [0x1e]);
        assert_eq!(key(KeyCode::Char('7'), CTRL), [0x1f]);
        assert_eq!(key(KeyCode::Char('5'), NONE), b"5", "a plain 5 is still a 5");
    }

    #[test]
    fn pictures_pointer_shapes_and_terminal_questions_leave_nothing_on_the_screen_and_get_no_answer() {
        // What Claude Code 2.1.353 may send in full screen mode: kitty's graphics (a picture, and the question whether
        // the terminal draws them), the pointer shape over a link (OSC 22, BEL- or ST-ended), and its questions to the
        // terminal (its version, kitty's keyboard flags, whether it reports the mouse in pixels, 1016) and pixels
        // asked for. platoon draws none of it and answers none of it: the session hears nothing back and draws text.
        let (client, mut host) = Client::for_test(24, 80);
        host.set_nonblocking(true).unwrap();
        let picture = format!("\x1b_Ga=T,f=100,i=7,q=2;{}\x1b\\", "iVBORw0KGgo".repeat(400));
        let parts = [
            "\x1b[?1049h\x1b[?1003h\x1b[?1006h\x1b[Hbefore ",
            "\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\",
            &picture[..picture.len() / 2],
            &picture[picture.len() / 2..],
            "\x1b]22;pointer\x1b\\\x1b]22;default\x07",
            "\x1b[>q\x1b[?u\x1b[?1016$p\x1b[?2026$p\x1b[16t\x1b[?1016h",
            "after",
        ];
        for part in parts {
            client.parser.lock().unwrap().process(part.as_bytes());
        }
        let p = client.parser.lock().unwrap();
        let screen = p.screen();
        assert_eq!(screen.contents().lines().next(), Some("before after"));
        assert_eq!(screen.cursor_position(), (0, 12), "nothing took a cell");
        assert_eq!(screen.mouse_protocol_mode(), vt100::MouseProtocolMode::AnyMotion);
        assert_eq!(screen.mouse_protocol_encoding(), Sgr, "pixels asked for: still cells, as a terminal without them");
        drop(p);
        let mut answer = [0u8; 64];
        assert!(std::io::Read::read(&mut host, &mut answer).is_err(), "no answer goes back to the session");
        assert_eq!(client.take_copy(), None);
        // The host's own emulator, whose screen a window connecting later is sent, the same.
        let mut emulator = crate::host::emulator(24, 80, crate::host::SCROLLBACK);
        for part in parts {
            emulator.process(part.as_bytes());
        }
        let snapshot = emulator.screen().state_formatted();
        assert!(!snapshot.contains("\x1b_G") && !snapshot.contains("\x1b]22"), "{snapshot:?}");
        assert_eq!(client_after(&snapshot).parser.lock().unwrap().screen().contents().lines().next(), Some("before after"));
    }

    /// A client whose session has sent `setup`.
    fn client_after(setup: &str) -> Client {
        let (client, _host) = Client::for_test(24, 80);
        client.parser.lock().unwrap().process(setup.as_bytes());
        client
    }

    #[test]
    fn each_mouse_mode_hears_what_it_asked_for() {
        let heard = |setup: &str| {
            let c = client_after(setup);
            [Mouse::Press, Mouse::Drag, Mouse::Release, Mouse::Wheel { up: true }].map(|m| c.mouse_report(m, 1, 1, NONE).is_some())
        };
        assert_eq!(heard(""), [false; 4], "not asked: nothing");
        assert_eq!(heard("\x1b[?9h"), [true, false, false, true], "X10: presses only");
        assert_eq!(heard("\x1b[?1000h"), [true, false, true, true], "presses and releases");
        assert_eq!(heard("\x1b[?1002h"), [true; 4], "and the drags in between");
        assert_eq!(heard("\x1b[?1003h"), [true; 4], "every motion");
        assert_eq!(heard("\x1b[?1002h\x1b[?1002l"), [false; 4], "asked, then not any more");
    }

    #[test]
    fn a_copy_the_session_asks_for_is_kept_decoded_until_taken_and_the_newest_wins() {
        let c = client_after("before \x1b]52;c;Zmlyc3Q=\x07 \x1b]52;c;c2Vjb25k\x1b\\ after");
        assert_eq!(c.take_copy().as_deref(), Some("second"), "BEL and ST both end it");
        assert_eq!(c.take_copy(), None, "taken once");
        assert!(c.parser.lock().unwrap().screen().contents().starts_with("before   after"), "and nothing of it is drawn");
        for which in ["", "p", "s", "c"] {
            let c = client_after(&format!("\x1b]52;{which};aGk=\x07"));
            assert_eq!(c.take_copy().as_deref(), Some("hi"), "selection {which:?}");
        }
    }

    #[test]
    fn a_read_request_bad_base64_an_empty_copy_or_one_too_big_is_ignored() {
        for setup in [
            "\x1b]52;c;?\x07",
            "\x1b]52;c;not*base64\x07",
            "\x1b]52;c;Zm9v=Zm9v\x07",
            "\x1b]52;c;Z\x07",
            "\x1b]52;c;\x07",
            "\x1b]52;c;//79\x07",
        ] {
            assert_eq!(client_after(setup).take_copy(), None, "{setup:?}");
        }
        let fits = "x".repeat(crate::clipboard::MAX_COPY_BYTES);
        let c = client_after(&format!("\x1b]52;c;{}\x07", crate::clipboard::base64(fits.as_bytes())));
        assert_eq!(c.take_copy().map(|t| t.len()), Some(fits.len()), "as big as platoon's own copy may be");
        let over = "x".repeat(crate::clipboard::MAX_COPY_BYTES + 1);
        let c = client_after(&format!("\x1b]52;c;{}\x07", crate::clipboard::base64(over.as_bytes())));
        assert_eq!(c.take_copy(), None, "a byte more is not cut: it is not taken at all");
    }

    #[test]
    fn a_window_connecting_after_a_copy_gets_a_snapshot_without_it() {
        // The host's own emulator saw the copy go by; a window that connects later is sent its screen as it is now.
        let mut host = crate::host::emulator(24, 80, crate::host::SCROLLBACK);
        host.process(b"\x1b[?1049h\x1b[?1002h\x1b[?1006hfull screen\x1b]52;c;aGVsbG8=\x07 more");
        let snapshot = host.screen().state_formatted();
        assert!(!snapshot.contains("\x1b]52"), "{snapshot:?}");
        let c = client_after(&snapshot);
        assert!(c.parser.lock().unwrap().screen().contents().contains("full screen more"));
        assert!(c.wants_mouse(), "the mouse mode comes with it");
        assert_eq!(c.take_copy(), None, "the copy does not");
    }
}
