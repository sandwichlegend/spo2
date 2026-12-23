//! The background thread that samples the machine and is the only writer of config and history.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::engine::Engine;
use crate::frame::{Frame, History};
use crate::strip::{self, Strip};

pub enum Command {
    Configure(Config),
    /// A window or the popover appeared and needs the latest frame.
    Shown,
}

/// Where frames go.
pub trait Surfaces: Send + 'static {
    /// Whether anything besides the menu bar is on screen.
    fn watched(&self) -> bool;
    fn show(&self, frame: &Arc<Frame>);
    fn configure(&self, config: &Config);
    fn set_strip(&self, strip: &Strip);
}

/// With nothing on screen, processes are ranked once in this many samples. That keeps the lists
/// recent enough to show at once when the popover opens.
const IDLE_TASK_SAMPLES: u32 = 5;

pub fn run(mut config: Config, path: PathBuf, commands: Receiver<Command>, surfaces: impl Surfaces) {
    let mut engine = Engine::new();
    let mut history = History::default();
    let (mut top_cpu, mut top_memory) = (Vec::new(), Vec::new());
    let mut frame: Option<Arc<Frame>> = None;
    let mut strip: Option<Strip> = None;
    let mut count = 0;
    // Rates need two samples, so the first one only starts the clocks.
    engine.sample(true);
    let mut due = Instant::now() + Duration::from_millis(500);

    loop {
        match commands.recv_timeout(due.saturating_duration_since(Instant::now())) {
            Ok(Command::Configure(new)) => {
                // A graph can't mix samples taken at two paces.
                if new.interval_secs != config.interval_secs {
                    history = History::default();
                    due = Instant::now();
                }
                config = new;
                if let Err(e) = config.save(&path) {
                    eprintln!("spo2: can't save {}: {e}", path.display());
                }
                surfaces.configure(&config);
            }
            Ok(Command::Shown) => {
                if let Some(frame) = &frame {
                    surfaces.show(frame);
                }
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {
                let watched = surfaces.watched();
                let with_tasks = watched || count % IDLE_TASK_SAMPLES == 0;
                count += 1;
                let now = engine.sample(with_tasks);
                if with_tasks {
                    top_cpu = now.top_cpu().to_vec();
                    top_memory = now.top_memory().to_vec();
                }
                history.push(&now);
                let new = Arc::new(Frame {
                    now,
                    history: history.clone(),
                    top_cpu: top_cpu.clone(),
                    top_memory: top_memory.clone(),
                });
                if watched {
                    surfaces.show(&new);
                }
                frame = Some(new);
                // Time asleep or stalled is skipped, not caught up on.
                let interval = Duration::from_secs(config.interval_secs.into());
                due = (due + interval).max(Instant::now() + interval / 2);
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if let Some(frame) = &frame {
            let new = strip::render(&config, frame);
            if strip.as_ref() != Some(&new) {
                surfaces.set_strip(&new);
                strip = Some(new);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Sender, channel};

    use super::*;

    struct Strips(Sender<usize>);

    impl Surfaces for Strips {
        fn watched(&self) -> bool { false }
        fn show(&self, _: &Arc<Frame>) {}
        fn configure(&self, _: &Config) {}
        fn set_strip(&self, strip: &Strip) { self.0.send(strip.width).ok(); }
    }

    #[test]
    fn a_change_is_saved_and_redraws_the_menu_bar_at_once() {
        let path = std::env::temp_dir().join(format!("spo2-test-{}", std::process::id())).join("config.json");
        let (commands, inbox) = channel();
        let (strips, drawn) = channel();
        // A slow pace, so the redraw can only come from the change.
        let config = Config { interval_secs: 60, ..Config::default() };
        let (first, file) = (config.clone(), path.clone());
        std::thread::spawn(move || run(first, file, inbox, Strips(strips)));
        let wait = Duration::from_secs(10);
        let before = drawn.recv_timeout(wait).expect("a first strip");

        let mut changed = config;
        changed.items.truncate(1);
        commands.send(Command::Configure(changed.clone())).unwrap();
        assert!(drawn.recv_timeout(wait).expect("a redraw") < before);
        assert_eq!(Config::load(&path), changed);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }
}
