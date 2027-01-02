//! Unit and headless `TestBackend` rendering tests for the interactive TUI.

use std::path::PathBuf;

use qiuchenly_adobe::AdobeProductSummary;
use qiuchenly_inject::InjectMethod;
use qiuchenly_store::catalog::AppVersion;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Modifier;
use unicode_width::UnicodeWidthStr as _;

use super::app::App;
use super::state::{AppAction, BgRenderMode, CatalogView, FocusPane, Modal, WorkerMessage};
use super::ui;
use crate::service::catalog::{AppDetail, CatalogItem, PagedItems};
use crate::service::transaction::PendingOp;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn alt(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::ALT)
}

fn test_app(bg_mode: BgRenderMode) -> App {
    App::new("default".to_owned(), PathBuf::from("aria2c"), bg_mode)
}

fn sample_item(
    bundle_id: &str,
    name: &str,
    installed_version: Option<&str>,
    upgrade_version: Option<&str>,
    inject_method: Option<InjectMethod>,
) -> CatalogItem {
    CatalogItem {
        bundle_id: bundle_id.to_owned(),
        name: name.to_owned(),
        developer: vec!["Acme".to_owned()],
        categories: vec!["效率".to_owned()],
        architectures: vec!["arm64".to_owned()],
        introduction: "Fast test app".to_owned(),
        rating: Some(4.8),
        rating_count: Some(12),
        download_count: Some(345),
        available_version: Some("2.0.0".to_owned()),
        installed_version: installed_version.map(str::to_owned),
        installed_path: installed_version.map(|_| PathBuf::from("/Applications/Test.app")),
        upgrade_version: upgrade_version.map(str::to_owned),
        inject_method,
    }
}

fn render_to_buffer(app: &mut App, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|frame| ui::render(frame, app)).unwrap();
    terminal.backend().buffer().clone()
}

fn buffer_text(buffer: &Buffer) -> String {
    let mut text = String::new();
    for y in 0..buffer.area.height {
        let mut x = 0;
        while x < buffer.area.width {
            let symbol = buffer[(x, y)].symbol();
            text.push_str(symbol);
            // Skip Ratatui continuation cells that follow width-2 glyphs.
            x = x.saturating_add(u16::try_from(symbol.width().max(1)).unwrap_or(1));
        }
        text.push('\n');
    }
    text
}

fn load_search_results(app: &mut App, query: &str, items: Vec<CatalogItem>) {
    app.search_input = query.into();
    let total = u64::try_from(items.len()).unwrap();
    app.apply_worker_message(WorkerMessage::SearchLoaded {
        request_id: 0,
        append: false,
        result: Ok(PagedItems {
            items,
            total,
            page: 1,
        }),
    });
}

#[test]
fn renders_welcome_screen_header_counts_and_reverse_mode() {
    let mut app = test_app(BgRenderMode::Reverse);
    app.checks.outdated = true;
    app.checks.orphans = true;
    app.status_counts.installed = 42;
    app.status_counts.upgradable = 3;
    app.status_counts.orphans = 7;
    app.orphan_bytes = 2048;

    let buffer = render_to_buffer(&mut app, 120, 32);
    let text = buffer_text(&buffer);

    assert!(text.contains("秋城落叶应用商店 (qiuchenly)"));
    assert!(text.contains("可更新: 3"));
    assert!(text.contains("可清理: 7"));
    assert!(text.contains("已安装: 42"));
    assert!(text.contains("欢迎使用 秋城落叶应用商店"));
    assert!(buffer[(0, 0)].modifier.contains(Modifier::REVERSED));
}

#[test]
fn sanitizes_control_characters_in_rendered_buffers() {
    let mut app = test_app(BgRenderMode::from_colors_enabled(true));
    let mut dirty = sample_item(
        "com.example.dirty",
        "\x1b[31mEvil\x07\x00App",
        None,
        None,
        None,
    );
    dirty.introduction = "line1\x1b[2J\x07\nline2\tcol".to_owned();
    load_search_results(&mut app, "evil", vec![dirty]);

    let buffer = render_to_buffer(&mut app, 120, 32);
    let text = buffer_text(&buffer);
    assert!(!text.contains('\x1b'));
    assert!(!text.contains("[31m"));
    assert!(!text.contains("[2J"));
    assert!(!text.contains('\x07'));
    assert!(!text.contains('\x00'));
    assert!(!text.contains('\t'));
    assert!(text.contains("Evil"));
    assert!(text.contains("App"));
}

#[test]
fn handles_focus_navigation_and_space_toggles() {
    let mut app = test_app(BgRenderMode::from_colors_enabled(true));
    load_search_results(
        &mut app,
        "app",
        vec![
            sample_item("com.example.avail", "AvailApp", None, None, None),
            sample_item(
                "com.example.upgrade",
                "UpgradeApp",
                Some("1.0"),
                Some("2.0"),
                None,
            ),
            sample_item("com.example.installed", "InstApp", Some("1.0"), None, None),
        ],
    );

    assert_eq!(app.focus, FocusPane::Search);
    app.handle_key_event(key(KeyCode::Down));
    assert_eq!(app.focus, FocusPane::Packages);

    app.handle_key_event(key(KeyCode::Char(' ')));
    assert!(app.show_pending);
    assert!(matches!(
        app.pending_ops.as_slice(),
        [PendingOp::Install { target, .. }] if target == "com.example.avail"
    ));

    app.handle_key_event(key(KeyCode::Down));
    app.handle_key_event(key(KeyCode::Char(' ')));
    assert!(matches!(
        app.pending_ops.last(),
        Some(PendingOp::Upgrade { bundle_id, from_version, to_version, .. })
            if bundle_id == "com.example.upgrade" && from_version == "1.0" && to_version == "2.0"
    ));

    app.handle_key_event(key(KeyCode::Down));
    app.handle_key_event(key(KeyCode::Char(' ')));
    assert!(matches!(
        app.pending_ops.last(),
        Some(PendingOp::Uninstall { bundle_id, .. }) if bundle_id == "com.example.installed"
    ));

    // Pressing Space again removes the matching entry.
    app.handle_key_event(key(KeyCode::Char(' ')));
    assert_eq!(app.pending_ops.len(), 2);

    // Move to Pending and delete remaining items.
    app.handle_key_event(key(KeyCode::Right));
    assert_eq!(app.focus, FocusPane::Pending);
    app.handle_key_event(key(KeyCode::Delete));
    app.handle_key_event(key(KeyCode::Backspace));
    assert_eq!(app.pending_ops, []);
    assert!(!app.show_pending);
    assert_eq!(app.focus, FocusPane::Packages);

    app.handle_key_event(key(KeyCode::Up));
    assert_eq!(app.focus, FocusPane::Packages);
    app.handle_key_event(key(KeyCode::Up));
    app.handle_key_event(key(KeyCode::Up));
    assert_eq!(app.focus, FocusPane::Search);
}

#[test]
fn switches_views_with_alt_and_brackets_without_hijacking_search_digits() {
    let mut app = test_app(BgRenderMode::from_colors_enabled(true));
    assert_eq!(app.active_view, CatalogView::Search);

    // Typing '2' inside Search stays in the search box instead of switching tabs.
    app.handle_key_event(key(KeyCode::Char('2')));
    assert_eq!(app.active_view, CatalogView::Search);
    assert_eq!(app.search_input.value(), "2");

    app.handle_key_event(alt('2'));
    assert_eq!(app.active_view, CatalogView::Popular);
    app.handle_key_event(key(KeyCode::Char(']')));
    assert_eq!(app.active_view, CatalogView::Categories);
    app.handle_key_event(key(KeyCode::Char('[')));
    assert_eq!(app.active_view, CatalogView::Popular);
    app.handle_key_event(key(KeyCode::Char('5')));
    assert_eq!(app.active_view, CatalogView::Injectable);
}

#[test]
fn handles_upgrade_all_and_clean_orphans_popups_and_toggles() {
    let mut app = test_app(BgRenderMode::from_colors_enabled(true));
    app.checks.outdated = true;
    app.checks.orphans = true;

    app.handle_key_event(ctrl('u'));
    assert!(matches!(
        &app.modal,
        Modal::Info { message, .. } if message == "目前没有可用更新。"
    ));
    app.handle_key_event(key(KeyCode::Char('c')));
    assert!(matches!(app.modal, Modal::None));

    app.handle_key_event(ctrl('a'));
    assert!(matches!(
        &app.modal,
        Modal::Info { message, .. } if message == "目前无需清理孤儿残留。"
    ));
    app.handle_key_event(key(KeyCode::Esc));
    assert!(matches!(app.modal, Modal::None));

    app.status_counts.upgradable = 2;
    app.status_counts.orphans = 4;
    app.handle_key_event(ctrl('u'));
    app.handle_key_event(ctrl('a'));
    assert_eq!(app.pending_ops.len(), 2);
    assert!(matches!(
        app.pending_ops.as_slice(),
        [
            PendingOp::UpgradeAll { beta: false },
            PendingOp::CleanOrphans
        ]
    ));
    app.handle_key_event(ctrl('u'));
    assert_eq!(app.pending_ops.len(), 1);
}

#[test]
fn handles_esc_ctrl_c_and_quit_confirm_semantics() {
    let mut app = test_app(BgRenderMode::from_colors_enabled(true));
    assert_eq!(app.handle_key_event(key(KeyCode::Esc)), AppAction::Abort);

    app.pending_ops.push(PendingOp::CleanOrphans);
    app.show_pending = true;
    assert_eq!(app.handle_key_event(ctrl('c')), AppAction::Abort);

    assert_eq!(
        app.handle_key_event(key(KeyCode::Esc)),
        AppAction::Apply(vec![PendingOp::CleanOrphans])
    );

    app.pending_ops.push(PendingOp::CleanOrphans);
    app.focus = FocusPane::Packages;
    assert_eq!(
        app.handle_key_event(key(KeyCode::Char('q'))),
        AppAction::Continue
    );
    assert!(matches!(app.modal, Modal::QuitConfirm));
    let popup_text = buffer_text(&render_to_buffer(&mut app, 100, 24));
    assert!(popup_text.contains("待办队列非空"));

    app.handle_key_event(key(KeyCode::Esc));
    assert!(matches!(app.modal, Modal::None));

    app.handle_key_event(key(KeyCode::Char('q')));
    assert_eq!(
        app.handle_key_event(key(KeyCode::Char('y'))),
        AppAction::Apply(vec![PendingOp::CleanOrphans])
    );

    app.pending_ops.push(PendingOp::CleanOrphans);
    app.handle_key_event(key(KeyCode::Char('q')));
    assert_eq!(
        app.handle_key_event(key(KeyCode::Char('d'))),
        AppAction::Abort
    );
}

fn sample_adobe_detail(item: CatalogItem) -> AppDetail {
    AppDetail {
        item,
        series_id: Some("series-1".to_owned()),
        official_versions: vec![AppVersion {
            version: "26.1.0".to_owned(),
            full_version: "26.1.0.100".to_owned(),
            url: "https://example.invalid/phsp.dmg".to_owned(),
            beta: true,
        }],
        adobe: Some(AdobeProductSummary {
            sap_code: "PHSP".to_owned(),
            name: "Adobe Photoshop".to_owned(),
            version: "26.1".to_owned(),
            dependency_count: 3,
        }),
    }
}

#[test]
fn detail_modal_options_build_expected_pending_ops_and_prompt_login() {
    let mut app = test_app(BgRenderMode::from_colors_enabled(true));
    let item = sample_item(
        "PHSP",
        "Photoshop",
        Some("25.0"),
        Some("26.0"),
        Some(InjectMethod::Dylib),
    );
    load_search_results(&mut app, "PHSP", vec![item.clone()]);
    app.focus = FocusPane::Packages;
    app.handle_key_event(key(KeyCode::Down));
    app.handle_key_event(key(KeyCode::Enter));

    let request_id = match &app.modal {
        Modal::Detail(modal) => modal.request_id,
        _ => panic!("expected detail modal to open"),
    };
    app.apply_worker_message(WorkerMessage::DetailLoaded {
        request_id,
        target: "PHSP".to_owned(),
        result: Ok(Box::new(sample_adobe_detail(item.clone()))),
    });

    // Logged-out users toggling precracked are switched to the account login modal.
    app.handle_key_event(key(KeyCode::Char('p')));
    assert!(matches!(app.modal, Modal::Account(_)));

    // Sign in and reopen the detail modal to exercise all install options.
    app.username = Some("tester".to_owned());
    app.handle_key_event(key(KeyCode::Esc));
    app.handle_key_event(key(KeyCode::Enter));
    let request_id = match &app.modal {
        Modal::Detail(modal) => modal.request_id,
        _ => panic!("expected detail modal to reopen"),
    };
    app.apply_worker_message(WorkerMessage::DetailLoaded {
        request_id,
        target: "PHSP".to_owned(),
        result: Ok(Box::new(sample_adobe_detail(item))),
    });

    app.handle_key_event(key(KeyCode::Down)); // Select 26.1.0
    app.handle_key_event(key(KeyCode::Char('b'))); // beta = true
    app.handle_key_event(key(KeyCode::Char('p'))); // precracked = true
    app.handle_key_event(key(KeyCode::Char('l'))); // zh_CN -> en_US
    app.handle_key_event(key(KeyCode::Char('j'))); // inject_after = true
    let rendered = buffer_text(&render_to_buffer(&mut app, 120, 32));
    assert!(rendered.contains("Adobe Photoshop"));
    assert!(rendered.contains("en_US"));

    app.handle_key_event(key(KeyCode::Enter));
    assert_eq!(
        app.pending_ops,
        vec![PendingOp::Install {
            target: "PHSP".to_owned(),
            display_name: "Photoshop".to_owned(),
            version: Some("26.1.0".to_owned()),
            beta: true,
            precracked: true,
            language: Some("en_US".to_owned()),
            inject_after: true,
        }]
    );
}

#[test]
fn detail_modal_supports_uninstall_inject_and_restore_shortcuts() {
    let mut app = test_app(BgRenderMode::from_colors_enabled(true));
    let item = sample_item(
        "com.example.tool",
        "Tool",
        Some("1.0"),
        None,
        Some(InjectMethod::Dylib),
    );
    load_search_results(&mut app, "tool", vec![item]);
    app.focus = FocusPane::Packages;
    app.handle_key_event(key(KeyCode::Down));

    app.handle_key_event(key(KeyCode::Enter));
    app.handle_key_event(key(KeyCode::Char('x')));
    assert_eq!(
        app.pending_ops,
        vec![PendingOp::Uninstall {
            bundle_id: "com.example.tool".to_owned(),
            display_name: "Tool".to_owned(),
        }]
    );

    app.handle_key_event(key(KeyCode::Enter));
    app.handle_key_event(key(KeyCode::Char('i')));
    assert_eq!(
        app.pending_ops,
        vec![PendingOp::Inject {
            bundle_id: "com.example.tool".to_owned(),
            display_name: "Tool".to_owned(),
            restore: false,
        }]
    );

    app.handle_key_event(key(KeyCode::Enter));
    app.handle_key_event(key(KeyCode::Char('R')));
    assert_eq!(
        app.pending_ops,
        vec![PendingOp::Inject {
            bundle_id: "com.example.tool".to_owned(),
            display_name: "Tool".to_owned(),
            restore: true,
        }]
    );
}

#[test]
fn renders_all_view_tabs_without_clipping_at_120_and_80_cols() {
    let mut app = test_app(BgRenderMode::from_colors_enabled(true));

    let wide = buffer_text(&render_to_buffer(&mut app, 120, 36));
    for label in [
        "[1]搜索",
        "[2]热门排行",
        "[3]分类浏览",
        "[4]已装/更新",
        "[5]可注入",
    ] {
        assert!(wide.contains(label), "missing full tab {label} in:\n{wide}");
    }
    assert!(wide.contains("[F1]队列"));

    let narrow = buffer_text(&render_to_buffer(&mut app, 80, 24));
    for label in ["[1]搜索", "[2]热门", "[3]分类", "[4]已装", "[5]注入"] {
        assert!(
            narrow.contains(label),
            "missing short tab {label} in:\n{narrow}"
        );
    }
}

#[test]
fn f1_toggles_pending_pane_when_empty_and_non_empty() {
    let mut app = test_app(BgRenderMode::from_colors_enabled(true));
    assert!(!app.show_pending);

    app.handle_key_event(key(KeyCode::F(1)));
    assert!(app.show_pending);
    let empty_text = buffer_text(&render_to_buffer(&mut app, 120, 36));
    assert!(empty_text.contains("待办事项 (0)"));

    app.focus = FocusPane::Packages;
    app.handle_key_event(key(KeyCode::Right));
    assert_eq!(app.focus, FocusPane::Pending);
    assert_eq!(app.pending_state.selected(), None);

    app.handle_key_event(key(KeyCode::F(1)));
    assert!(!app.show_pending);
    assert_eq!(app.focus, FocusPane::Packages);

    app.pending_ops.push(PendingOp::CleanOrphans);
    app.handle_key_event(key(KeyCode::F(1)));
    assert!(app.show_pending);
    assert_eq!(app.pending_state.selected(), Some(0));
    let non_empty_text = buffer_text(&render_to_buffer(&mut app, 120, 36));
    assert!(non_empty_text.contains("待办事项 (1)"));
}
