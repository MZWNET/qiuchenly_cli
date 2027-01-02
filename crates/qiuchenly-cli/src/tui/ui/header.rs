//! Inverted top status header bar matching `oma`'s header layout.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr as _;

use super::super::app::App;

/// Renders the inverted single-line header with app name, channel, account, counts, and spinner.
pub(super) fn render(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let base_style = app.bg_mode.bar_style();
    let left = format!(
        " 秋城落叶应用商店 (qiuchenly) v{}",
        env!("CARGO_PKG_VERSION")
    );

    let account_label = app
        .username
        .as_deref()
        .map_or_else(|| "未登录".to_owned(), super::sanitize_single_line);
    let channel_label = super::sanitize_single_line(&app.channel);
    let spinner = app
        .spinner_glyph()
        .map_or(String::new(), |glyph| format!(" {glyph}"));
    let counts = format!(
        "可更新: {} | 可清理: {} | 已安装: {}",
        if app.checks.outdated {
            app.status_counts.upgradable.to_string()
        } else {
            "…".to_owned()
        },
        if app.checks.orphans {
            app.status_counts.orphans.to_string()
        } else {
            "…".to_owned()
        },
        app.status_counts.installed
    );
    let right_full =
        format!("[渠道: {channel_label}] [账号: {account_label}] [{counts}]{spinner} ");
    let right_compact = format!("[{counts}]{spinner} ");

    let total_width = usize::from(area.width);
    let left_width = left.width();
    let right = if left_width + right_full.width() < total_width {
        right_full
    } else if left_width + right_compact.width() < total_width {
        right_compact
    } else {
        spinner
    };

    let right_width = right.width();
    let gap = total_width.saturating_sub(left_width + right_width);
    let line = Line::from(vec![
        Span::styled(
            super::truncate_display_width(&left, total_width.saturating_sub(right_width)),
            base_style.add_modifier(Modifier::BOLD),
        ),
        Span::styled(" ".repeat(gap), base_style),
        Span::styled(right, base_style),
    ]);
    frame.render_widget(Paragraph::new(line).style(base_style), area);
}
