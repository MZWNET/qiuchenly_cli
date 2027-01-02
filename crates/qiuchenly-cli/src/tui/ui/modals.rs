//! Modal overlays for app details/options, account/channel management, and confirmation popups.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, HighlightSpacing, List, ListItem, Padding, Paragraph, Tabs,
    Wrap,
};

use super::super::app::App;
use super::super::state::{
    AccountField, AccountModal, AccountTab, AppDetailModal, ChannelFormField, Modal, VersionChoice,
};

/// Dispatches rendering for the active modal overlay.
pub(super) fn render(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let bg_mode = app.bg_mode;
    let logged_in_user = app.username.clone();
    match &mut app.modal {
        Modal::None => {}
        Modal::Detail(modal) => render_detail_modal(frame, area, modal, bg_mode),
        Modal::Account(modal) => {
            render_account_modal(frame, area, modal, logged_in_user.as_deref(), bg_mode);
        }
        Modal::Info { title, message } => {
            render_info_popup(frame, area, title, message, bg_mode);
        }
        Modal::QuitConfirm => render_quit_confirm(frame, area, app.pending_ops.len(), bg_mode),
    }
}

fn render_detail_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    modal: &mut AppDetailModal,
    bg_mode: super::super::state::BgRenderMode,
) {
    let popup = super::centered_rect(78, 82, area);
    frame.render_widget(Clear, popup);

    let title = format!(" {} ", super::sanitize_single_line(&modal.display_name));
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(bg_mode.fg(Color::Cyan)))
        .padding(Padding::horizontal(1))
        .title(title);
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(7),
            Constraint::Min(4),
            Constraint::Length(3),
            Constraint::Length(1),
        ])
        .split(inner);

    render_detail_metadata(frame, sections[0], modal, bg_mode);
    render_detail_versions(frame, sections[1], modal, bg_mode);
    render_detail_options(frame, sections[2], modal, bg_mode);
    render_detail_actions(frame, sections[3], modal, bg_mode);
}

fn render_detail_metadata(
    frame: &mut Frame<'_>,
    area: Rect,
    modal: &AppDetailModal,
    bg_mode: super::super::state::BgRenderMode,
) {
    let mut meta_lines = vec![Line::from(vec![
        Span::styled("Bundle ID: ", Style::new().add_modifier(Modifier::BOLD)),
        Span::raw(super::sanitize_single_line(&modal.target)),
    ])];
    if modal.loading {
        meta_lines.push(Line::from(Span::styled(
            "正在加载应用详情与版本列表...",
            Style::new().fg(bg_mode.fg(Color::Yellow)),
        )));
    } else if let Some(err) = &modal.error {
        meta_lines.push(Line::from(Span::styled(
            format!("加载详情失败：{}", super::sanitize_single_line(err)),
            Style::new().fg(bg_mode.fg(Color::Red)),
        )));
    } else if let Some(detail) = &modal.detail {
        if let Some(series_id) = &detail.series_id {
            meta_lines.push(Line::from(format!(
                "Series ID: {}",
                super::sanitize_single_line(series_id)
            )));
        }
        if !detail.item.developer.is_empty() {
            meta_lines.push(Line::from(format!(
                "开发者：{}",
                super::sanitize_single_line(&detail.item.developer.join(", "))
            )));
        }
        if !detail.item.architectures.is_empty() {
            meta_lines.push(Line::from(format!(
                "架构：{}",
                super::sanitize_single_line(&detail.item.architectures.join(", "))
            )));
        }
        if let Some(adobe) = &detail.adobe {
            meta_lines.push(Line::from(Span::styled(
                format!(
                    "Adobe SAP: {} · {} v{}（{} 个依赖）",
                    super::sanitize_single_line(&adobe.sap_code),
                    super::sanitize_single_line(&adobe.name),
                    super::sanitize_single_line(&adobe.version),
                    adobe.dependency_count
                ),
                Style::new().fg(bg_mode.fg(Color::Magenta)),
            )));
        }
        if !detail.item.introduction.trim().is_empty() {
            meta_lines.push(Line::from(super::sanitize_multiline(
                detail.item.introduction.trim(),
            )));
        }
    }
    frame.render_widget(Paragraph::new(meta_lines).wrap(Wrap { trim: false }), area);
}

fn render_detail_versions(
    frame: &mut Frame<'_>,
    area: Rect,
    modal: &mut AppDetailModal,
    bg_mode: super::super::state::BgRenderMode,
) {
    let version_items: Vec<ListItem<'_>> = modal
        .version_items
        .iter()
        .map(|choice| match choice {
            VersionChoice::LatestStable => ListItem::new(if modal.options.beta {
                "自动选择最新版本（含 Beta）"
            } else {
                "最新稳定版"
            }),
            VersionChoice::Official(ver) => {
                let tag = if ver.beta { " [beta]" } else { "" };
                let full = if ver.full_version.is_empty() || ver.full_version == ver.version {
                    String::new()
                } else {
                    format!(" ({})", super::sanitize_single_line(&ver.full_version))
                };
                ListItem::new(format!(
                    "{}{full}{tag}",
                    super::sanitize_single_line(&ver.version)
                ))
            }
        })
        .collect();
    let versions = List::new(version_items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::new().fg(bg_mode.fg(Color::DarkGray)))
                .title(" 版本选择（↑/↓） "),
        )
        .highlight_style(bg_mode.highlight_style())
        .highlight_symbol("▌")
        .highlight_spacing(HighlightSpacing::Always);
    frame.render_stateful_widget(versions, area, &mut modal.version_state);
}

fn render_detail_options(
    frame: &mut Frame<'_>,
    area: Rect,
    modal: &AppDetailModal,
    bg_mode: super::super::state::BgRenderMode,
) {
    let pkg_type = if modal.options.precracked {
        "预破解包"
    } else {
        "官方包"
    };
    let beta_flag = if modal.options.beta {
        "开启"
    } else {
        "关闭"
    };
    let lang_label = if modal.is_adobe() {
        format!("  [l]语言: {}", modal.selected_language())
    } else {
        String::new()
    };
    let inject_label = if modal.can_inject {
        format!(
            "  [j]安装后注入: {}",
            if modal.options.inject_after {
                "是"
            } else {
                "否"
            }
        )
    } else {
        String::new()
    };
    let options_text =
        format!("[p]包类型: {pkg_type}  [b]包含 Beta: {beta_flag}{lang_label}{inject_label}");
    frame.render_widget(
        Paragraph::new(options_text)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::new().fg(bg_mode.fg(Color::DarkGray)))
                    .title(" 安装选项 "),
            )
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn render_detail_actions(
    frame: &mut Frame<'_>,
    area: Rect,
    modal: &AppDetailModal,
    bg_mode: super::super::state::BgRenderMode,
) {
    let mut actions = String::from("[Enter/Space]加入待办");
    if modal.is_installed {
        actions.push_str("  [x]卸载");
        if modal.can_inject {
            actions.push_str("  [i]注入  [R]还原");
        }
    }
    actions.push_str("  [Esc]关闭");
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            super::truncate_display_width(&actions, usize::from(area.width)),
            Style::new().fg(bg_mode.fg(Color::Cyan)),
        ))),
        area,
    );
}

fn render_account_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    modal: &mut AccountModal,
    logged_in_user: Option<&str>,
    bg_mode: super::super::state::BgRenderMode,
) {
    let popup = super::centered_fixed(72, 18, area);
    frame.render_widget(Clear, popup);

    let outer = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(bg_mode.fg(Color::Cyan)))
        .padding(Padding::horizontal(1))
        .title(" 账号与渠道管理（Tab 切换 / Esc 关闭） ");
    let inner = outer.inner(popup);
    frame.render_widget(outer, popup);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(5),
            Constraint::Length(2),
            Constraint::Length(1),
        ])
        .split(inner);

    let selected_tab = usize::from(modal.tab == AccountTab::Channels);
    let tabs = Tabs::new(vec![" 账号登录 ", " 商店渠道 "])
        .select(selected_tab)
        .highlight_style(
            Style::new()
                .fg(bg_mode.fg(Color::Cyan))
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
        )
        .divider("│");
    frame.render_widget(tabs, rows[0]);

    match modal.tab {
        AccountTab::Login => render_login_tab(frame, rows[1], modal, logged_in_user, bg_mode),
        AccountTab::Channels => render_channels_tab(frame, rows[1], modal, bg_mode),
    }

    if let Some((message, is_error)) = &modal.status_message {
        let color = if *is_error { Color::Red } else { Color::Green };
        frame.render_widget(
            Paragraph::new(super::sanitize_multiline(message))
                .style(Style::new().fg(bg_mode.fg(color)))
                .wrap(Wrap { trim: false }),
            rows[2],
        );
    }

    let hint = match modal.tab {
        AccountTab::Login => "[↑/↓]切换字段  [Enter]下一步/登录  [Ctrl+D]退出登录  [Esc]关闭",
        AccountTab::Channels if modal.adding_channel => {
            "[↑/↓/Tab]切换字段  [Enter]下一步/保存  [Esc]取消"
        }
        AccountTab::Channels => "[Enter/Space]切换渠道  [a]添加  [d]删除  [Esc]关闭",
    };
    frame.render_widget(
        Paragraph::new(super::truncate_display_width(
            hint,
            usize::from(rows[3].width),
        ))
        .style(Style::new().fg(bg_mode.fg(Color::Cyan))),
        rows[3],
    );
}

fn render_login_tab(
    frame: &mut Frame<'_>,
    area: Rect,
    modal: &AccountModal,
    logged_in_user: Option<&str>,
    bg_mode: super::super::state::BgRenderMode,
) {
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Min(0),
        ])
        .split(area);

    let status = logged_in_user.map_or_else(
        || "当前状态：未登录".to_owned(),
        |user| format!("当前状态：已登录为 {}", super::sanitize_single_line(user)),
    );
    frame.render_widget(Paragraph::new(status), sections[0]);

    render_input_box(
        frame,
        sections[1],
        " 用户名 ",
        modal.username_input.value(),
        modal.username_input.visual_cursor(),
        modal
            .username_input
            .visual_scroll(usize::from(sections[1].width).saturating_sub(3)),
        modal.active_field == AccountField::Username,
        bg_mode,
    );

    let masked = "•".repeat(modal.password_input.value().chars().count());
    let mask_cursor = modal.password_input.cursor();
    let mask_width = usize::from(sections[2].width).saturating_sub(3).max(1);
    let mask_scroll = mask_cursor.saturating_sub(mask_width);
    render_input_box(
        frame,
        sections[2],
        " 密码 ",
        &masked,
        mask_cursor,
        mask_scroll,
        modal.active_field == AccountField::Password,
        bg_mode,
    );
}

fn render_channels_tab(
    frame: &mut Frame<'_>,
    area: Rect,
    modal: &mut AccountModal,
    bg_mode: super::super::state::BgRenderMode,
) {
    if modal.adding_channel {
        let sections = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Length(3),
                Constraint::Min(0),
            ])
            .split(area);
        render_input_box(
            frame,
            sections[0],
            " 渠道名称 ",
            modal.channel_name_input.value(),
            modal.channel_name_input.visual_cursor(),
            modal
                .channel_name_input
                .visual_scroll(usize::from(sections[0].width).saturating_sub(3)),
            modal.channel_field == ChannelFormField::Name,
            bg_mode,
        );
        render_input_box(
            frame,
            sections[1],
            " Base URL（如 https://api.example.com/api/v1） ",
            modal.channel_url_input.value(),
            modal.channel_url_input.visual_cursor(),
            modal
                .channel_url_input
                .visual_scroll(usize::from(sections[1].width).saturating_sub(3)),
            modal.channel_field == ChannelFormField::BaseUrl,
            bg_mode,
        );
        return;
    }

    let items: Vec<ListItem<'_>> = modal
        .channels
        .iter()
        .map(|entry| {
            let marker = if entry.active { "●" } else { " " };
            let builtin = if entry.builtin { " [builtin]" } else { "" };
            let name = super::sanitize_single_line(&entry.name);
            let url = super::sanitize_single_line(&entry.base_url);
            ListItem::new(format!("{marker} {name:<14} {url}{builtin}"))
        })
        .collect();
    let list = List::new(items)
        .highlight_style(bg_mode.highlight_style())
        .highlight_symbol("▌")
        .highlight_spacing(HighlightSpacing::Always);
    frame.render_stateful_widget(list, area, &mut modal.channel_state);
}

#[expect(
    clippy::too_many_arguments,
    reason = "single helper keeps modal text field borders and cursor math consistent"
)]
fn render_input_box(
    frame: &mut Frame<'_>,
    area: Rect,
    title: &str,
    value: &str,
    visual_cursor: usize,
    scroll: usize,
    focused: bool,
    bg_mode: super::super::state::BgRenderMode,
) {
    let color = if focused {
        bg_mode.fg(Color::Cyan)
    } else {
        bg_mode.fg(Color::DarkGray)
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::new().fg(color))
        .title(title);
    let inner = block.inner(area);
    let scroll_u16 = u16::try_from(scroll).unwrap_or(u16::MAX);
    frame.render_widget(
        Paragraph::new(value).block(block).scroll((0, scroll_u16)),
        area,
    );
    if focused && inner.width > 0 && inner.height > 0 {
        let cursor_x = inner
            .x
            .saturating_add(u16::try_from(visual_cursor.saturating_sub(scroll)).unwrap_or(0))
            .min(inner.right().saturating_sub(1));
        frame.set_cursor_position(Position::new(cursor_x, inner.y));
    }
}

fn render_info_popup(
    frame: &mut Frame<'_>,
    area: Rect,
    title: &str,
    message: &str,
    bg_mode: super::super::state::BgRenderMode,
) {
    let popup = super::centered_fixed(58, 9, area);
    frame.render_widget(Clear, popup);

    let text = vec![
        Line::from(super::sanitize_multiline(message)),
        Line::from(""),
        Line::from(Span::styled(
            "请按 [c] 或 [Esc] 继续",
            Style::new().fg(bg_mode.fg(Color::Cyan)),
        )),
    ];
    let paragraph = Paragraph::new(text)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::new().fg(bg_mode.fg(Color::Cyan)))
                .padding(Padding::uniform(1))
                .title(format!(" {} ", super::sanitize_single_line(title))),
        )
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: false });
    frame.render_widget(paragraph, popup);
}

fn render_quit_confirm(
    frame: &mut Frame<'_>,
    area: Rect,
    pending_count: usize,
    bg_mode: super::super::state::BgRenderMode,
) {
    let popup = super::centered_fixed(68, 8, area);
    frame.render_widget(Clear, popup);

    let text = vec![
        Line::from(format!("当前有 {pending_count} 项待办操作尚未执行。")),
        Line::from(""),
        Line::from(Span::styled(
            "待办队列非空：[Enter/y] 应用修改 / [d] 放弃并退出 / [Esc] 返回",
            Style::new().fg(bg_mode.fg(Color::Yellow)),
        )),
    ];
    let paragraph = Paragraph::new(text)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::new().fg(bg_mode.fg(Color::Yellow)))
                .padding(Padding::uniform(1))
                .title(" 确认退出 "),
        )
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: false });
    frame.render_widget(paragraph, popup);
}
