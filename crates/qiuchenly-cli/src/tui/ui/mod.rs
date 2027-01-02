//! Top-level Ratatui layout dispatcher and text-sanitization helpers.

mod header;
mod modals;
mod packages;
mod pending;
mod tips;

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};

use super::app::App;
use super::state::Modal;
use crate::console::style;

/// Renders the complete `oma`-style TUI frame and any active modal overlay.
pub(super) fn render(frame: &mut Frame<'_>, app: &mut App) {
    let area = frame.area();
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .split(area);

    header::render(frame, rows[0], app);
    packages::render_search_and_tabs(frame, rows[1], app);

    if app.show_pending {
        let pending_width = (rows[2].width / 4).clamp(22, 32).min(rows[2].width / 2);
        let body = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(0), Constraint::Length(pending_width)])
            .split(rows[2]);
        packages::render_list(frame, body[0], app);
        pending::render(frame, body[1], app);
    } else {
        packages::render_list(frame, rows[2], app);
    }

    tips::render(frame, rows[3], app);

    if !matches!(app.modal, Modal::None) {
        modals::render(frame, area, app);
    }
}

/// Computes a centered rectangle inside `area`, clamped so small terminals never underflow.
pub(super) fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage(100_u16.saturating_sub(percent_y) / 2),
            Constraint::Percentage(percent_y.min(100)),
            Constraint::Percentage(100_u16.saturating_sub(percent_y) / 2),
        ])
        .split(area);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(100_u16.saturating_sub(percent_x) / 2),
            Constraint::Percentage(percent_x.min(100)),
            Constraint::Percentage(100_u16.saturating_sub(percent_x) / 2),
        ])
        .split(vertical[1])[1]
}

/// Computes a fixed-height centered popup rectangle clamped to `area`.
pub(super) fn centered_fixed(width: u16, height: u16, area: Rect) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect::new(x, y, w, h)
}

/// Sanitizes untrusted store API text for multi-line Ratatui widgets.
pub(super) fn sanitize_multiline(text: &str) -> String {
    style::sanitize_terminal_text(text)
}

/// Sanitizes untrusted text and flattens newlines and tabs into spaces for one-line rows.
pub(super) fn sanitize_single_line(text: &str) -> String {
    style::sanitize_single_line(text).trim().to_owned()
}

/// Truncates `text` to fit within `max_width` display columns, appending `…` when cut.
pub(super) fn truncate_display_width(text: &str, max_width: usize) -> String {
    style::truncate_display_width(text, max_width)
}
