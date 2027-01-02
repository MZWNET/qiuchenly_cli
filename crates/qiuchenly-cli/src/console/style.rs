//! Terminal color policy, ANSI sanitization, badges, and version-delta styling.

use std::io::{self, IsTerminal};
use std::sync::OnceLock;
use std::{env, fmt};

use console::Style;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::service::catalog::PackageStatusBadge;

/// Requested ANSI color behavior for terminal output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColorMode {
    /// Enable color only when stdout is a TTY and `NO_COLOR` is unset or empty.
    Auto,
    /// Always emit ANSI color codes.
    Always,
    /// Never emit ANSI color codes.
    Never,
}

static COLOR_MODE: OnceLock<ColorMode> = OnceLock::new();

/// Initializes the process-wide terminal color policy.
///
/// Subsequent calls keep the first configured mode.
pub(crate) fn init_color(mode: ColorMode) {
    COLOR_MODE.get_or_init(|| mode);
}

/// Returns whether ANSI colors are enabled for terminal output.
#[must_use]
pub(crate) fn colors_enabled() -> bool {
    match COLOR_MODE.get().copied().unwrap_or(ColorMode::Auto) {
        ColorMode::Always => true,
        ColorMode::Never => false,
        ColorMode::Auto => {
            env::var_os("NO_COLOR").is_none_or(|value| value.is_empty())
                && io::stdout().is_terminal()
        }
    }
}

fn base_style() -> Style {
    Style::new().force_styling(colors_enabled())
}

/// Styles `text` as green bold text when colors are enabled.
#[must_use]
pub(crate) fn green_bold(text: &str) -> String {
    base_style().green().bold().apply_to(text).to_string()
}

/// Styles `text` as yellow bold text when colors are enabled.
#[must_use]
pub(crate) fn yellow_bold(text: &str) -> String {
    base_style().yellow().bold().apply_to(text).to_string()
}

/// Styles `text` as red bold text when colors are enabled.
#[must_use]
pub(crate) fn red_bold(text: &str) -> String {
    base_style().red().bold().apply_to(text).to_string()
}

/// Styles `text` as cyan text when colors are enabled.
#[must_use]
pub(crate) fn cyan(text: &str) -> String {
    base_style().cyan().apply_to(text).to_string()
}

/// Styles `text` as dimmed text when colors are enabled.
#[must_use]
pub(crate) fn dim(text: &str) -> String {
    base_style().dim().apply_to(text).to_string()
}

/// Styles `text` as bold text when colors are enabled.
#[must_use]
pub(crate) fn bold(text: &str) -> String {
    base_style().bold().apply_to(text).to_string()
}

/// Renders a styled `oma`-style status badge for `badge`.
#[must_use]
pub(crate) fn status_badge(badge: PackageStatusBadge) -> String {
    match badge {
        PackageStatusBadge::Installed => green_bold("INSTALLED"),
        PackageStatusBadge::Upgrade => yellow_bold("UPGRADE"),
        PackageStatusBadge::Available => dim("AVAIL"),
    }
}

fn strip_escape_sequences_and_controls(text: &str, keep_whitespace_controls: bool) -> String {
    let mut cleaned = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                // CSI sequence: ESC [ <parameter/intermediate bytes> <final byte 0x40..=0x7e>.
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                // OSC/DCS/SOS/PM/APC string sequences end at ST (ESC \ or C1 0x9c); OSC also accepts BEL.
                Some(introducer @ (']' | 'P' | 'X' | '^' | '_')) => {
                    chars.next();
                    let allow_bel = introducer == ']';
                    while let Some(next) = chars.next() {
                        if (allow_bel && next == '\x07') || next == '\u{009c}' {
                            break;
                        }
                        if next == '\x1b' && chars.peek().copied() == Some('\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                // Skip two-character escape sequence.
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
            continue;
        }
        if matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            continue;
        }
        if ch.is_control() {
            if keep_whitespace_controls && matches!(ch, '\n' | '\t') {
                cleaned.push(ch);
            } else if !keep_whitespace_controls && matches!(ch, '\n' | '\r' | '\t') {
                cleaned.push(' ');
            }
            continue;
        }
        cleaned.push(ch);
    }

    cleaned
}

/// Strips ANSI escape sequences and control characters from untrusted text, keeping `\n` and `\t`.
#[must_use]
pub(crate) fn sanitize_terminal_text(text: &str) -> String {
    strip_escape_sequences_and_controls(text, true)
}

/// Strips ANSI escape sequences and control characters, folding `\n`, `\r`, and `\t` into spaces.
#[must_use]
pub(crate) fn sanitize_single_line(text: &str) -> String {
    strip_escape_sequences_and_controls(text, false)
}

/// Truncates `text` to fit within `max_width` terminal display columns, appending `…` when cut.
#[must_use]
pub(crate) fn truncate_display_width(text: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    if text.width() <= max_width {
        return text.to_owned();
    }
    let budget = max_width.saturating_sub(1);
    let mut used = 0;
    let mut out = String::new();
    for ch in text.chars() {
        let ch_width = ch.width().unwrap_or(0);
        if used + ch_width > budget {
            break;
        }
        out.push(ch);
        used += ch_width;
    }
    out.push('…');
    out
}

fn common_version_prefix_bytes(old: &str, new: &str) -> usize {
    let mut matched = 0;
    let mut last_delim = 0;
    for (old_ch, new_ch) in old.chars().zip(new.chars()) {
        if old_ch != new_ch {
            break;
        }
        matched += old_ch.len_utf8();
        if matches!(old_ch, '.' | '-' | '+' | '_') {
            last_delim = matched;
        }
    }
    last_delim
}

/// Formats `old -> new`, highlighting the changed version suffix in red and green when enabled.
#[must_use]
pub(crate) fn format_version_delta(old: &str, new: &str) -> String {
    format_version_delta_with_color(old, new, colors_enabled())
}

fn format_version_delta_with_color(old: &str, new: &str, color: bool) -> String {
    let old = sanitize_single_line(old);
    let new = sanitize_single_line(new);
    if !color || old == new {
        return format!("{old} -> {new}");
    }
    let split = common_version_prefix_bytes(&old, &new);
    let red = Style::new().force_styling(true).red();
    let green = Style::new().force_styling(true).green();
    format!(
        "{}{} -> {}{}",
        &old[..split],
        red.apply_to(&old[split..]),
        &new[..split],
        green.apply_to(&new[split..]),
    )
}

/// Formats a section heading line styled consistently across CLI outputs.
pub(crate) fn heading(title: impl fmt::Display) -> String {
    bold(&title.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_ansi_sequences_and_controls_while_keeping_newlines_and_tabs() {
        let raw = "\x1b[31mRed\x1b[0m\tText\nLine2\r\x00\x07\x1b]52;c;YWJj\x07!";
        assert_eq!(sanitize_terminal_text(raw), "Red\tText\nLine2!");
        assert_eq!(sanitize_single_line(raw), "Red Text Line2 !");
    }

    #[test]
    fn version_delta_highlights_changed_segment_and_respects_no_color() {
        assert_eq!(
            format_version_delta_with_color("1.2.3", "1.2.4", false),
            "1.2.3 -> 1.2.4"
        );
        assert_eq!(
            format_version_delta_with_color("1.2.3", "1.2.4", true),
            "1.2.\x1b[31m3\x1b[0m -> 1.2.\x1b[32m4\x1b[0m"
        );
        assert_eq!(
            format_version_delta_with_color("1.10.0", "1.2.0", true),
            "1.\x1b[31m10.0\x1b[0m -> 1.\x1b[32m2.0\x1b[0m"
        );
        assert_eq!(
            format_version_delta_with_color("10", "12", true),
            "\x1b[31m10\x1b[0m -> \x1b[32m12\x1b[0m"
        );
        assert_eq!(
            format_version_delta_with_color("2.0", "2.0", true),
            "2.0 -> 2.0"
        );
    }

    #[test]
    fn sanitize_handles_osc_st_and_unterminated_esc() {
        assert_eq!(
            sanitize_terminal_text("ok\x1b]0;title\x1b\\done\x1b"),
            "okdone"
        );
        assert_eq!(sanitize_terminal_text("a\x1bMb"), "ab");
    }

    #[test]
    fn sanitize_strips_string_sequences_c1_st_and_bidi_overrides() {
        let raw = "x\x1bP1$q\x1b\\y\x1b_apc\u{009c}z\u{202e}spoof\u{2066}!";
        assert_eq!(sanitize_single_line(raw), "xyzspoof!");
    }

    #[test]
    fn truncate_display_width_respects_wide_glyphs() {
        assert_eq!(truncate_display_width("abcdef", 0), "");
        assert_eq!(truncate_display_width("abc", 3), "abc");
        assert_eq!(truncate_display_width("你好世界", 5), "你好…");
    }
}
