//! Keyboard event helpers and `tui_input` request translation.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tui_input::InputRequest;

/// Returns whether `key` represents `Ctrl+<ch>` (case-insensitive for ASCII letters).
pub(super) const fn is_ctrl(key: KeyEvent, ch: char) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char(c) if c.eq_ignore_ascii_case(&ch))
}

/// Extracts a 0-based view index from digit keys `1` through `5`.
pub(super) const fn view_digit(key: KeyEvent, require_alt: bool) -> Option<usize> {
    let has_alt = key.modifiers.contains(KeyModifiers::ALT);
    let has_ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if has_ctrl || (require_alt && !has_alt) || (!require_alt && has_alt) {
        return None;
    }
    match key.code {
        KeyCode::Char('1') => Some(0),
        KeyCode::Char('2') => Some(1),
        KeyCode::Char('3') => Some(2),
        KeyCode::Char('4') => Some(3),
        KeyCode::Char('5') => Some(4),
        _ => None,
    }
}

/// Translates a `crossterm` key event into a [`tui_input::InputRequest`], skipping keys reserved
/// for TUI global navigation (`Ctrl+A`, `Ctrl+U`, `Ctrl+D`, `Ctrl+C`, `Ctrl+G`, `Ctrl+N`/`P`).
pub(super) const fn key_to_input_request(key: KeyEvent) -> Option<InputRequest> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);

    match key.code {
        KeyCode::Backspace if alt || ctrl => Some(InputRequest::DeletePrevWord),
        KeyCode::Backspace => Some(InputRequest::DeletePrevChar),
        KeyCode::Delete if alt || ctrl => Some(InputRequest::DeleteNextWord),
        KeyCode::Delete => Some(InputRequest::DeleteNextChar),
        KeyCode::Left if alt || ctrl => Some(InputRequest::GoToPrevWord),
        KeyCode::Left => Some(InputRequest::GoToPrevChar),
        KeyCode::Right if alt || ctrl => Some(InputRequest::GoToNextWord),
        KeyCode::Right => Some(InputRequest::GoToNextChar),
        KeyCode::Home => Some(InputRequest::GoToStart),
        KeyCode::End => Some(InputRequest::GoToEnd),
        KeyCode::Char('w') if ctrl => Some(InputRequest::DeletePrevWord),
        KeyCode::Char('k') if ctrl => Some(InputRequest::DeleteTillEnd),
        KeyCode::Char('e') if ctrl => Some(InputRequest::GoToEnd),
        KeyCode::Char('b') if ctrl => Some(InputRequest::GoToPrevChar),
        KeyCode::Char('f') if ctrl => Some(InputRequest::GoToNextChar),
        KeyCode::Char('h') if ctrl => Some(InputRequest::DeletePrevChar),
        KeyCode::Char(ch) if !ctrl && !alt && !ch.is_control() => {
            Some(InputRequest::InsertChar(ch))
        }
        _ => None,
    }
}
