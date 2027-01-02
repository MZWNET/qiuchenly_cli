//! Interactive `oma`-style Ratatui terminal UI for browsing, searching, and queueing operations.

mod app;
mod key_binding;
mod state;
mod ui;
mod worker;

#[cfg(test)]
mod tests;

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use anyhow::Result;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::crossterm::{cursor, execute, terminal};
use tokio::sync::mpsc::{self, UnboundedReceiver};
use tokio::time::{self, Duration, MissedTickBehavior};

use self::app::App;
use self::state::{AppAction, BgRenderMode};
use crate::console::style;
use crate::service::transaction::{ExecutionContext, PendingOp};

/// RAII guard that enables raw mode and the alternate screen, restoring terminal state on drop.
struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> Result<Self> {
        terminal::enable_raw_mode()?;
        let mut stdout = io::stdout();
        if let Err(error) = execute!(stdout, terminal::EnterAlternateScreen) {
            drop(terminal::disable_raw_mode());
            return Err(error.into());
        }
        Ok(Self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let mut stdout = io::stdout();
        drop(terminal::disable_raw_mode());
        drop(execute!(
            stdout,
            terminal::LeaveAlternateScreen,
            cursor::Show
        ));
    }
}

/// Spawns a lightweight input thread so `crossterm::event::poll` never blocks Tokio workers.
fn spawn_event_reader(stop: Arc<AtomicBool>) -> (UnboundedReceiver<Event>, JoinHandle<()>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let handle = thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match event::poll(Duration::from_millis(50)) {
                Ok(true) => match event::read() {
                    Ok(ev) => {
                        if tx.send(ev).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                },
                Ok(false) => {}
                Err(_) => break,
            }
        }
    });
    (rx, handle)
}

/// Runs the interactive TUI and returns queued transaction operations when the user applies them.
///
/// Returns `Ok(None)` if the user exits without applying or aborts with `Ctrl+C`.
///
/// # Errors
///
/// Returns an error if terminal initialization or drawing fails.
pub(crate) async fn run(ctx: ExecutionContext) -> Result<Option<Vec<PendingOp>>> {
    let _guard = TerminalGuard::enter()?;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;

    let bg_mode = BgRenderMode::from_colors_enabled(style::colors_enabled());
    let mut app = App::new(ctx.channel, ctx.aria2c, bg_mode);

    let (worker_tx, mut worker_rx) = mpsc::unbounded_channel();
    worker::spawn_startup(&worker_tx);

    let stop_events = Arc::new(AtomicBool::new(false));
    let (mut event_rx, event_thread) = spawn_event_reader(Arc::clone(&stop_events));

    let mut spinner_tick = time::interval(Duration::from_millis(120));
    spinner_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let mut needs_redraw = true;
    let outcome = loop {
        for command in app.take_commands() {
            worker::spawn_command(&worker_tx, command);
        }

        if needs_redraw {
            terminal.draw(|frame| ui::render(frame, &mut app))?;
            needs_redraw = false;
        }

        let debounce_deadline = app.search_deadline();
        tokio::select! {
            maybe_event = event_rx.recv() => {
                match maybe_event {
                    Some(Event::Key(key))
                        if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) =>
                    {
                        match app.handle_key_event(key) {
                            AppAction::Continue => needs_redraw = true,
                            AppAction::Apply(ops) => break Ok(Some(ops)),
                            AppAction::Abort => break Ok(None),
                        }
                    }
                    Some(Event::Resize(_, _)) => {
                        needs_redraw = true;
                    }
                    Some(_) => {}
                    None => break Ok(None),
                }
            }
            maybe_msg = worker_rx.recv() => {
                if let Some(msg) = maybe_msg {
                    app.apply_worker_message(msg);
                    needs_redraw = true;
                }
            }
            () = async {
                if let Some(deadline) = debounce_deadline {
                    time::sleep_until(deadline).await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {
                app.flush_search_debounce();
                needs_redraw = true;
            }
            _ = spinner_tick.tick() => {
                if app.tick_spinner() {
                    needs_redraw = true;
                }
            }
        }
    };

    // Wait for the input thread to stop before returning so stdin is untouched for prompts.
    stop_events.store(true, Ordering::Relaxed);
    drop(event_thread.join());

    outcome
}
