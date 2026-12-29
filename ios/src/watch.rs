//! The thread that looks after the connections: the part of the Mac app's `monitor` that is about servers.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use rune::AppHandle;

use crate::config::Config;
use crate::fleet::Fleet;
use crate::live;
use crate::monitor::{Command, Event};
use crate::ui::{Ui, phone};

const TICK: Duration = Duration::from_secs(1);
/// How long a Live Activity still gets readings once the app is off the screen. iOS allows about 30 seconds.
const LINGER: Duration = Duration::from_secs(25);

pub fn run(mut config: Config, path: &Path, commands: Receiver<Command>, screen: &AppHandle<Ui>) {
    let (events, inbox) = channel();
    let forward = events.clone();
    thread::spawn(move || commands.into_iter().try_for_each(|command| forward.send(Event::Command(command))));

    let every = |config: &Config| config.servers.iter().map(|s| s.name.clone()).collect();
    let mut fleet = Fleet::new(PathBuf::new(), None, events, &config);
    fleet.set_viewed(&config, every(&config));
    let mut next_tick = Instant::now() + TICK;
    live::share(&config);
    let mut followed = live::followed(&config);
    // Until a new one has its first reading.
    let mut begins = false;
    let mut leaves: Option<Instant> = None;
    let show_followed = |followed: &Option<String>, refused: bool| {
        let followed = followed.clone();
        screen.update(move |ui, _| (ui.followed, ui.follow_refused) = (followed, refused));
    };
    show_followed(&followed, false);
    let mut troubles = BTreeMap::new();
    // Since when each has been in trouble.
    let mut since: BTreeMap<String, Instant> = BTreeMap::new();
    loop {
        if leaves.is_some_and(|at| Instant::now() >= at) {
            leaves = None;
            fleet.on_sleep();
            live::rest();
        }
        if let Some(news) = fleet.news() {
            if let Some(name) = &followed
                && news.online_frame(name).is_some()
            {
                if !live::follow(name, begins, &config, &news) {
                    followed = None;
                    show_followed(&followed, begins);
                }
                begins = false;
            }
            screen.update(move |ui, tx| {
                ui.receive_fleet(news);
                tx.instant();
            });
        }
        let event = inbox.recv_timeout(next_tick.saturating_duration_since(Instant::now()));
        let (mut changed, mut paired) = (None, false);
        match event {
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                next_tick = Instant::now() + TICK;
                fleet.tick(Instant::now());
                let now = Instant::now();
                let told = |name: &String| Some((name.clone(), live::alert_trouble(name, since.get(name).map_or(Duration::ZERO, |at| now - *at))?));
                let new: BTreeMap<_, _> = config.alerts.keys().filter_map(told).collect();
                since.retain(|name, _| new.contains_key(name));
                new.keys().for_each(|name| _ = since.entry(name.clone()).or_insert(now));
                if new != troubles {
                    troubles.clone_from(&new);
                    screen.update(move |ui, _| ui.alert_troubles = new);
                }
            }
            Ok(Event::Fleet(event)) => fleet.handle(event),
            Ok(Event::Paired(failure)) => {
                if failure.is_none() {
                    paired = true;
                    changed = Config::read(path).ok().flatten();
                }
                fleet.paired(failure);
            }
            Ok(Event::Command(command)) => match command {
                Command::Configure { before, after } => {
                    changed = Some(after.commit(&before, path).unwrap_or_else(|e| {
                        eprintln!("spo2: can't save {}: {e}", path.display());
                        after
                    }));
                }
                Command::TestServer(name) => fleet.connect(&name),
                Command::PairServer(code) => fleet.pair(&code),
                Command::Follow(name) => {
                    followed = name;
                    begins = followed.is_some();
                    show_followed(&followed, false);
                    if followed.is_some() { fleet.repeat() } else { live::unfollow() }
                }
                Command::SystemSleep => leaves = Some(Instant::now() + if followed.is_some() { LINGER } else { Duration::ZERO }),
                Command::SystemWake => {
                    // The user may have allowed notifications.
                    live::share(&config);
                    if leaves.take().is_some() {
                        live::rest();
                    } else {
                        fleet.on_wake();
                    }
                    // The user may have ended it meanwhile.
                    if !begins {
                        followed = live::followed(&config);
                    }
                    show_followed(&followed, false);
                }
                _ => {}
            },
            Ok(_) => {}
        }
        if let Some(new) = changed {
            config = new;
            fleet.reconcile(&config);
            // It can only be told to stop while it is still shared.
            if followed.take_if(|name| config.server(name).is_none()).is_some() {
                live::unfollow();
                show_followed(&followed, false);
            }
            live::share(&config);
            fleet.set_viewed(&config, every(&config));
            screen.set_color_scheme(config.theme.scheme());
            let config = config.clone();
            screen.update(move |ui, _| {
                ui.configure(config);
                if paired {
                    phone::paired(ui);
                }
            });
        }
    }
}
