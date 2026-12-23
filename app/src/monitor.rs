//! The background thread that samples the machine and is the only writer of config and history.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime};

use crate::config::Config;
use crate::engine::{Engine, Snapshot};
use crate::frame::{Frame, HISTORY};
use crate::history::{History, Store};
use crate::recorder::Recorder;
use crate::strip::{self, Strip};

pub enum Command {
    Configure(Config),
    /// A window or the popover appeared and needs the latest frame.
    Shown,
    /// Starts or stops measuring a run.
    Measure(bool),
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
    let mut past: VecDeque<Arc<Snapshot>> = VecDeque::new();
    let mut store = Store::new(path.parent().unwrap_or(&path));
    let saving = |config: &Config| config.save_history == Some(true);
    let (mut history, mut recorder) =
        if saving(&config) { store.load(config.history_hours, SystemTime::now()) } else { (History::new(config.history_hours), Recorder::default()) };
    let mut sampled = Instant::now();
    let mut frame: Option<Arc<Frame>> = None;
    let mut strip: Option<Strip> = None;
    let mut count = 0;
    let mut measure = None;
    // Rates need two samples, so the first one only starts the clocks.
    engine.sample(true);
    let mut due = Instant::now() + Duration::from_millis(500);

    loop {
        match commands.recv_timeout(due.saturating_duration_since(Instant::now())) {
            Ok(Command::Configure(new)) => {
                // A graph can't mix samples taken at two paces.
                if new.interval_secs != config.interval_secs {
                    past.clear();
                    due = Instant::now();
                }
                let (before, after) = (saving(&config), saving(&new));
                if new.history_hours != config.history_hours {
                    history.keep(new.history_hours, SystemTime::now());
                    if before && after {
                        report("update the saved history", store.save_minutes(&history));
                    }
                }
                config = new;
                // Switched on, it saves what is still in memory. Switched off, it leaves nothing behind.
                if after != before {
                    let done = if after {
                        store.save_minutes(&history).and_then(|()| store.save_events(&recorder))
                    } else {
                        store.delete()
                    };
                    report("update the saved history", done);
                }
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
            Ok(Command::Measure(on)) => {
                // The next sample, taken now, ends the stretch before the change.
                measure = Some(on);
                due = Instant::now();
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {
                let watched = surfaces.watched();
                let with_tasks = watched || recorder.curious() || count % IDLE_TASK_SAMPLES == 0;
                count += 1;
                let mut now = engine.sample(with_tasks);
                if let Some(last) = past.back().filter(|_| !with_tasks) {
                    now.keep_tasks(last);
                }
                let interval = Duration::from_secs(config.interval_secs.into());
                // Time asleep isn't time spent.
                let secs = sampled.elapsed().min(interval * 2).as_secs_f32();
                let mut ended = recorder.add(&now, secs);
                let minute = history.add(&now, secs, SystemTime::now());
                sampled = Instant::now();
                match measure.take() {
                    Some(true) => recorder.start(),
                    Some(false) => {
                        recorder.stop();
                        ended = true;
                    }
                    None => {}
                }
                if saving(&config) && minute {
                    report("save history", store.add_minute(&history));
                }
                if saving(&config) && ended {
                    report("save runs and incidents", store.save_events(&recorder));
                }
                if past.len() == HISTORY {
                    past.pop_front();
                }
                past.push_back(Arc::from(now));
                let new = Arc::new(Frame::new(past.clone(), recorder.record(), history.minutes()));
                if watched {
                    surfaces.show(&new);
                }
                frame = Some(new);
                // Time asleep or stalled is skipped, not caught up on.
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

fn report(what: &str, done: std::io::Result<()>) {
    if let Err(e) = done {
        eprintln!("spo2: can't {what}: {e}");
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
        changed.save_history = Some(true);
        commands.send(Command::Configure(changed.clone())).unwrap();
        assert!(drawn.recv_timeout(wait).expect("a redraw") < before);
        assert_eq!(Config::load(&path), changed);
        let saved = ["history.jsonl", "events.json"].map(|name| path.with_file_name(name));
        assert!(saved.iter().all(|file| file.exists()));

        // Switched off, nothing stays behind.
        commands.send(Command::Configure(Config { save_history: Some(false), ..Config::default() })).unwrap();
        drawn.recv_timeout(wait).expect("another redraw");
        assert!(!saved.iter().any(|file| file.exists()));
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }
}
