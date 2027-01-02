//! Search input, view tabs, welcome screen, and multi-line package list rendering.

use qiuchenly_inject::{InjectMethod, InjectableApp};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Margin, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, HighlightSpacing, List, ListItem, Padding, Paragraph, Scrollbar,
    ScrollbarOrientation, ScrollbarState, Tabs, Wrap,
};
use unicode_width::UnicodeWidthStr as _;

use super::super::app::App;
use super::super::state::{CatalogView, FocusPane, ListEntryRef};
use crate::service::catalog::{CatalogItem, PackageStatusBadge};

/// Minimum width reserved for the search input placeholder before switching tabs to short labels.
const SEARCH_COMFORT_WIDTH: u16 = 40;

/// Minimum width kept for the search box on very narrow terminals.
const SEARCH_MIN_WIDTH: u16 = 18;

fn view_tab_titles(use_short: bool) -> (Vec<Line<'static>>, u16) {
    let mut titles = Vec::with_capacity(CatalogView::ALL.len());
    let mut content_width = 0_usize;
    for (idx, view) in CatalogView::ALL.iter().enumerate() {
        let label = if use_short {
            view.short_label()
        } else {
            view.label()
        };
        let text = format!("[{}]{label}", idx + 1);
        content_width += text.width();
        titles.push(Line::from(text));
    }
    let dividers_width = titles.len().saturating_sub(1);
    // Reserve 2 columns for left/right borders and 2 columns for Padding::horizontal(1).
    let box_width = u16::try_from(content_width + dividers_width + 4).unwrap_or(u16::MAX);
    (titles, box_width)
}

/// Renders the combined search input box and catalog view selector tabs.
pub(super) fn render_search_and_tabs(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let (full_titles, full_width) = view_tab_titles(false);
    let (titles, desired_width) = if area.width >= full_width.saturating_add(SEARCH_COMFORT_WIDTH) {
        (full_titles, full_width)
    } else {
        view_tab_titles(true)
    };
    let tabs_width = desired_width.min(area.width.saturating_sub(SEARCH_MIN_WIDTH));
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(0), Constraint::Length(tabs_width)])
        .split(area);

    render_search_box(frame, chunks[0], app);
    render_view_tabs(frame, chunks[1], app, titles);
}

fn render_search_box(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let focused = app.focus == FocusPane::Search;
    let border_color = if focused {
        app.bg_mode.fg(Color::Cyan)
    } else {
        app.bg_mode.fg(Color::DarkGray)
    };
    let title = match app.active_view {
        CatalogView::Categories => " 分类内筛选 ",
        _ => " 搜索应用 ",
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(border_color))
        .title(title);
    let inner = block.inner(area);
    let inner_width = usize::from(inner.width).max(1);
    let scroll = app
        .search_input
        .visual_scroll(inner_width.saturating_sub(1));
    let display_text = if app.search_input.value().is_empty() && !focused {
        Span::styled(
            "按 Tab 聚焦搜索，输入关键词或 bundleId",
            Style::new().fg(app.bg_mode.fg(Color::DarkGray)),
        )
    } else {
        Span::raw(app.search_input.value())
    };
    let scroll_u16 = u16::try_from(scroll).unwrap_or(u16::MAX);
    let paragraph = Paragraph::new(Line::from(display_text))
        .block(block)
        .scroll((0, scroll_u16));
    frame.render_widget(paragraph, area);

    if focused && inner.width > 0 && inner.height > 0 {
        let cursor_col = app.search_input.visual_cursor().saturating_sub(scroll);
        let cursor_x = inner
            .x
            .saturating_add(u16::try_from(cursor_col).unwrap_or(0))
            .min(inner.right().saturating_sub(1));
        frame.set_cursor_position(Position::new(cursor_x, inner.y));
    }
}

fn render_view_tabs(frame: &mut Frame<'_>, area: Rect, app: &App, titles: Vec<Line<'static>>) {
    let highlight = Style::new()
        .fg(app.bg_mode.fg(Color::Cyan))
        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
    let tabs = Tabs::new(titles)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::new().fg(app.bg_mode.fg(Color::DarkGray)))
                .padding(Padding::horizontal(1))
                .title(" 视图 "),
        )
        .select(app.active_view.index())
        .highlight_style(highlight)
        .padding("", "")
        .divider(" ");
    frame.render_widget(tabs, area);
}

/// Renders the primary packages pane, welcome screen, or category strip with scrollbar.
pub(super) fn render_list(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let block = list_block(app);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let list_area = if app.active_view == CatalogView::Categories {
        let sections = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(0)])
            .split(inner);
        render_category_strip(frame, sections[0], app);
        sections[1]
    } else {
        inner
    };

    if app.active_view == CatalogView::Search
        && app.search_input.value().trim().is_empty()
        && app.search_items.is_empty()
        && app.search_error.is_none()
    {
        render_welcome(frame, list_area, app);
        return;
    }

    render_entries_list(frame, list_area, area, app);
}

fn list_block(app: &App) -> Block<'static> {
    let focused = app.focus == FocusPane::Packages;
    let border_color = if focused {
        app.bg_mode.fg(Color::Cyan)
    } else {
        app.bg_mode.fg(Color::DarkGray)
    };
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(border_color))
        .title(pane_title(app));

    if let Some(note) = &app.status_note {
        let note_clean = super::sanitize_single_line(note);
        block = block.title_bottom(Line::from(Span::styled(
            format!(" {note_clean} "),
            Style::new().fg(app.bg_mode.fg(Color::Yellow)),
        )));
    } else if matches!(
        app.active_view,
        CatalogView::Search | CatalogView::Categories
    ) && app.has_more_pages()
    {
        let (page, total) = match app.active_view {
            CatalogView::Search => (app.search_page, app.search_total),
            CatalogView::Categories => (app.category_page, app.category_total),
            _ => (0, 0),
        };
        block = block.title_bottom(Line::from(Span::styled(
            format!(" 第 {page} 页 / 共 {total} 条（Ctrl+N 下一页 / Ctrl+P 上一页） "),
            Style::new().fg(app.bg_mode.fg(Color::DarkGray)),
        )));
    }
    block
}

fn render_entries_list(frame: &mut Frame<'_>, list_area: Rect, outer_area: Rect, app: &mut App) {
    let entries = app.current_entries();
    if entries.is_empty() {
        let message = empty_message(app);
        frame.render_widget(
            Paragraph::new(message)
                .alignment(Alignment::Center)
                .style(Style::new().fg(app.bg_mode.fg(Color::Gray)))
                .wrap(Wrap { trim: false }),
            center_vertical(list_area, 3),
        );
        return;
    }

    let content_width = usize::from(list_area.width).saturating_sub(2);
    let items: Vec<ListItem<'_>> = entries
        .iter()
        .copied()
        .map(|entry| {
            let queued = app.is_queued(entry.bundle_id());
            let badge = entry.status_badge(&app.outdated_map);
            match entry {
                ListEntryRef::Package(item) => {
                    package_list_item(item, badge, queued, content_width, app)
                }
                ListEntryRef::Injectable(inj) => {
                    injectable_list_item(inj, badge, queued, content_width, app)
                }
            }
        })
        .collect();
    let total_entries = items.len();
    let list = List::new(items)
        .highlight_style(app.bg_mode.highlight_style())
        .highlight_symbol("▌")
        .highlight_spacing(HighlightSpacing::Always);

    frame.render_stateful_widget(list, list_area, &mut app.packages_state);

    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(Some("↑"))
        .end_symbol(Some("↓"));
    let position = app.packages_state.selected().unwrap_or(0);
    let mut scrollbar_state = ScrollbarState::new(total_entries).position(position);
    frame.render_stateful_widget(
        scrollbar,
        outer_area.inner(Margin {
            vertical: 1,
            horizontal: 0,
        }),
        &mut scrollbar_state,
    );
}

fn pane_title(app: &App) -> String {
    match app.active_view {
        CatalogView::Search => {
            if app.search_total > 0 {
                format!(
                    " 搜索结果 ({}/{}) ",
                    app.search_items.len(),
                    app.search_total
                )
            } else {
                " 搜索 ".to_owned()
            }
        }
        CatalogView::Popular => format!(" 热门排行 ({}) ", app.popular_items.len()),
        CatalogView::Categories => {
            if app.category_total > 0 {
                format!(
                    " 分类应用 ({}/{}) ",
                    app.category_items.len(),
                    app.category_total
                )
            } else {
                " 分类浏览 ".to_owned()
            }
        }
        CatalogView::Installed => format!(
            " 已装/更新 [{}]（o 切换过滤） ",
            app.installed_filter.label()
        ),
        CatalogView::Injectable => " 可注入应用（r 更新列表 / s 同步规则） ".to_owned(),
    }
}

fn render_category_strip(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let text = app.categories_error.as_ref().map_or_else(
        || {
            if app.categories.is_empty() {
                "正在加载分类...".to_owned()
            } else {
                app.active_category().map_or_else(
                    || "无可用分类".to_owned(),
                    |cat| {
                        let name = super::sanitize_single_line(&cat.name);
                        format!(
                            "◀ {name} ({}/{}) ▶   [h/l 或 </> 切换分类]",
                            app.selected_category + 1,
                            app.categories.len()
                        )
                    },
                )
            }
        },
        |err| format!("分类加载失败：{}", super::sanitize_single_line(err)),
    );
    let line = Line::from(Span::styled(
        super::truncate_display_width(&text, usize::from(area.width)),
        Style::new()
            .fg(app.bg_mode.fg(Color::Cyan))
            .add_modifier(Modifier::BOLD),
    ));
    frame.render_widget(Paragraph::new(line), area);
}

fn render_welcome(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let cyan = Style::new()
        .fg(app.bg_mode.fg(Color::Cyan))
        .add_modifier(Modifier::BOLD);
    let muted = Style::new().fg(app.bg_mode.fg(Color::Gray));
    let reclaim = if app.checks.orphans && app.orphan_bytes > 0 {
        format!("（约 {}）", qiuchenly_uninstall::fmt_size(app.orphan_bytes))
    } else {
        String::new()
    };
    let counts_line = format!(
        "可更新: {}   |   可清理: {}{}   |   已安装: {}",
        if app.checks.outdated {
            app.status_counts.upgradable.to_string()
        } else {
            "检查中".to_owned()
        },
        if app.checks.orphans {
            app.status_counts.orphans.to_string()
        } else {
            "扫描中".to_owned()
        },
        reclaim,
        app.status_counts.installed
    );

    let lines = vec![
        Line::from(Span::styled(
            "欢迎使用 秋城落叶应用商店 (qiuchenly)",
            Style::new()
                .fg(app.bg_mode.fg(Color::White))
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(counts_line, muted)),
        Line::from(""),
        shortcut_line("输入关键词", "即时搜索应用（Enter 进入列表）", cyan, muted),
        shortcut_line(
            "Alt+1..5 / [ ]",
            "切换 搜索 / 热门 / 分类 / 已装 / 可注入",
            cyan,
            muted,
        ),
        shortcut_line(
            "Space / Enter",
            "加入或移除待办 / 打开详情与选项弹窗",
            cyan,
            muted,
        ),
        shortcut_line("Ctrl+U / Ctrl+A", "全部更新 / 清理孤儿残留", cyan, muted),
        shortcut_line("F1 / F2", "显示或隐藏待办栏 / 账号与渠道管理", cyan, muted),
        shortcut_line(
            "Esc / Ctrl+G",
            "应用待办队列并退出（队列为空时直接退出）",
            cyan,
            muted,
        ),
    ];
    let height = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    frame.render_widget(
        Paragraph::new(lines).alignment(Alignment::Center),
        center_vertical(area, height),
    );
}

fn shortcut_line<'a>(key: &'a str, desc: &'a str, key_style: Style, desc_style: Style) -> Line<'a> {
    Line::from(vec![
        Span::styled(format!("{key:<16}"), key_style),
        Span::styled(desc, desc_style),
    ])
}

fn center_vertical(area: Rect, height: u16) -> Rect {
    let h = height.min(area.height);
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect::new(area.x, y, area.width, h)
}

fn empty_message(app: &App) -> String {
    match app.active_view {
        CatalogView::Search => app.search_error.as_ref().map_or_else(
            || {
                if app.has_active_work() {
                    "正在搜索商店应用...".to_owned()
                } else {
                    "未找到匹配的应用。".to_owned()
                }
            },
            |err| format!("搜索失败：{}", super::sanitize_single_line(err)),
        ),
        CatalogView::Popular => app.popular_error.as_ref().map_or_else(
            || {
                if app.loaded.popular {
                    "暂无热门应用。".to_owned()
                } else {
                    "正在加载热门排行...".to_owned()
                }
            },
            |err| format!("加载热门排行失败：{}", super::sanitize_single_line(err)),
        ),
        CatalogView::Categories => app.categories_error.as_ref().map_or_else(
            || {
                if app.has_active_work() {
                    "正在加载分类应用...".to_owned()
                } else {
                    "当前分类下没有匹配的应用。".to_owned()
                }
            },
            |err| format!("加载分类失败：{}", super::sanitize_single_line(err)),
        ),
        CatalogView::Installed => {
            if app.has_active_work() {
                "正在加载已安装应用...".to_owned()
            } else {
                "当前过滤条件下没有应用。".to_owned()
            }
        }
        CatalogView::Injectable => app.injectable_error.as_ref().map_or_else(
            || {
                if app.loaded.injectable {
                    "缓存中没有可注入应用，可按 [r] 更新列表。".to_owned()
                } else {
                    "正在加载可注入列表...".to_owned()
                }
            },
            |err| format!("读取可注入列表失败：{}", super::sanitize_single_line(err)),
        ),
    }
}

fn status_span(badge: PackageStatusBadge, queued: bool, app: &App) -> Span<'static> {
    let (label, color) = match badge {
        PackageStatusBadge::Installed => ("INSTALLED", Color::Green),
        PackageStatusBadge::Upgrade => ("UPGRADE  ", Color::Yellow),
        PackageStatusBadge::Available => ("AVAIL    ", Color::Gray),
    };
    let marker = if queued { "*" } else { " " };
    Span::styled(
        format!("[{label}]{marker}"),
        Style::new()
            .fg(app.bg_mode.fg(color))
            .add_modifier(Modifier::BOLD),
    )
}

fn package_list_item(
    item: &CatalogItem,
    badge: PackageStatusBadge,
    queued: bool,
    width: usize,
    app: &App,
) -> ListItem<'static> {
    let name = super::sanitize_single_line(&item.name);
    let bundle_id = super::sanitize_single_line(&item.bundle_id);
    let outdated = app.outdated_map.get(&item.bundle_id);
    let version = outdated.map_or_else(
        || {
            if let (Some(inst), Some(next)) = (&item.installed_version, &item.upgrade_version) {
                format!(
                    "{} -> {}",
                    super::sanitize_single_line(inst),
                    super::sanitize_single_line(next)
                )
            } else if let Some(inst) = &item.installed_version {
                super::sanitize_single_line(inst)
            } else if let Some(avail) = &item.available_version {
                super::sanitize_single_line(avail)
            } else {
                "-".to_owned()
            }
        },
        |upgrade| {
            format!(
                "{} -> {}",
                super::sanitize_single_line(&upgrade.installed_version),
                super::sanitize_single_line(&upgrade.latest_version)
            )
        },
    );

    let mut tags = Vec::new();
    if let Some(category) = item.categories.first() {
        tags.push(format!("[{}]", super::sanitize_single_line(category)));
    }
    if let Some(method) = item.inject_method.or_else(|| {
        app.local
            .as_ref()
            .and_then(|idx| idx.inject_method(&item.bundle_id))
    }) {
        tags.push(format!("[可注入: {}]", method.as_str()));
    }
    if let Some(rating) = item.rating {
        let count = item.rating_count.unwrap_or(0);
        tags.push(format!("★{rating:.1}({count})"));
    }
    if let Some(downloads) = item.download_count {
        tags.push(format!("↓{downloads}"));
    }

    let tags_str = if tags.is_empty() {
        String::new()
    } else {
        format!("  {}", tags.join(" "))
    };
    let line1 = Line::from(vec![
        status_span(badge, queued, app),
        Span::raw(" "),
        Span::styled(name, Style::new().add_modifier(Modifier::BOLD)),
        Span::styled(
            format!("  {bundle_id}"),
            Style::new().fg(app.bg_mode.fg(Color::DarkGray)),
        ),
        Span::styled(
            format!("  {version}"),
            Style::new().fg(app.bg_mode.fg(Color::Cyan)),
        ),
        Span::styled(tags_str, Style::new().fg(app.bg_mode.fg(Color::Magenta))),
    ]);

    let desc_raw = if !item.introduction.trim().is_empty() {
        super::sanitize_single_line(&item.introduction)
    } else if let Some(path) = &item.installed_path {
        format!(
            "安装路径：{}",
            super::sanitize_single_line(&path.display().to_string())
        )
    } else if !item.developer.is_empty() {
        format!(
            "开发者：{}",
            super::sanitize_single_line(&item.developer.join(", "))
        )
    } else {
        "按 Enter 查看详情、版本与安装选项".to_owned()
    };
    let prefix = "             ";
    let desc_max = width.saturating_sub(prefix.width());
    let line2 = Line::from(Span::styled(
        format!(
            "{prefix}{}",
            super::truncate_display_width(&desc_raw, desc_max)
        ),
        Style::new().fg(app.bg_mode.fg(Color::Gray)),
    ));

    ListItem::new(vec![line1, line2])
}

fn injectable_list_item(
    inj: &InjectableApp,
    badge: PackageStatusBadge,
    queued: bool,
    width: usize,
    app: &App,
) -> ListItem<'static> {
    let bundle_id = super::sanitize_single_line(&inj.bundle_id);
    let method_tag = match inj.method {
        InjectMethod::Dylib => "dylib",
        InjectMethod::Keygen => "keygen（暂不支持自动注入）",
        InjectMethod::LinkAbility => "linkAbility",
    };
    let line1 = Line::from(vec![
        status_span(badge, queued, app),
        Span::raw(" "),
        Span::styled(bundle_id, Style::new().add_modifier(Modifier::BOLD)),
        Span::styled(
            format!("  [可注入: {}]", inj.method.as_str()),
            Style::new().fg(app.bg_mode.fg(Color::Magenta)),
        ),
    ]);
    let detail = if inj.installed {
        format!("已安装本地副本 · 注入方式：{method_tag} · Space 切换注入任务")
    } else {
        format!("未安装本地副本 · 注入方式：{method_tag}")
    };
    let prefix = "             ";
    let line2 = Line::from(Span::styled(
        format!(
            "{prefix}{}",
            super::truncate_display_width(&detail, width.saturating_sub(prefix.width()))
        ),
        Style::new().fg(app.bg_mode.fg(Color::Gray)),
    ));
    ListItem::new(vec![line1, line2])
}
