//! Side queue pane displaying staged transaction operations.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, BorderType, Borders, HighlightSpacing, List, ListItem};

use super::super::app::App;
use super::super::state::FocusPane;

/// Renders the `待办事项 (N)` pane alongside the packages list.
pub(super) fn render(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let focused = app.focus == FocusPane::Pending;
    let border_color = if focused {
        app.bg_mode.fg(Color::Cyan)
    } else {
        app.bg_mode.fg(Color::DarkGray)
    };
    let max_width = usize::from(area.width).saturating_sub(4);
    let items: Vec<ListItem<'_>> = app
        .pending_ops
        .iter()
        .map(|op| {
            let clean = super::sanitize_single_line(&op.summary_line());
            ListItem::new(super::truncate_display_width(&clean, max_width))
        })
        .collect();

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::new().fg(border_color))
                .title(format!(" 待办事项 ({}) ", app.pending_ops.len())),
        )
        .highlight_style(app.bg_mode.highlight_style())
        .highlight_symbol("▌")
        .highlight_spacing(HighlightSpacing::WhenSelected);

    frame.render_stateful_widget(list, area, &mut app.pending_state);
}
