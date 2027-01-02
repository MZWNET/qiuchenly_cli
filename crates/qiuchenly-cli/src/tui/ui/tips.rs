//! Width-adaptive cyan quick-navigation tips footer bar.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr as _;

use super::super::app::App;

/// Wide-terminal tips text (fits cleanly within 120 columns).
const TIPS_WIDE: &str = concat!(
    " [Tab]焦点  [1-5/Alt+1-5]视图  [Space]待办  [Enter]详情",
    "  [F1]队列  [^U]更新  [^A]清理  [F2]账号  [Esc]应用  [^C]中止 ",
);

/// Medium-terminal tips text.
const TIPS_MEDIUM: &str = concat!(
    " [Tab]焦点 [1-5]视图 [Space]待办 [Enter]详情",
    " [F1]队列 [^U]更新 [^A]清理 [F2]账号 [Esc]应用 [^C]中止 ",
);

/// Narrow-terminal tips text.
const TIPS_NARROW: &str = " [Space]待办 [Enter]详情 [^U]更新 [^A]清理 [F2]账号 [Esc]应用 ";

/// Renders the bottom quicknav line adapting cleanly to terminal width.
pub(super) fn render(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let width = usize::from(area.width);
    let candidate = if TIPS_WIDE.width() <= width {
        TIPS_WIDE
    } else if TIPS_MEDIUM.width() <= width {
        TIPS_MEDIUM
    } else {
        TIPS_NARROW
    };
    let text = super::truncate_display_width(candidate, width);
    let style = Style::new().fg(app.bg_mode.fg(Color::Cyan));
    frame.render_widget(Paragraph::new(Line::from(text)).style(style), area);
}
