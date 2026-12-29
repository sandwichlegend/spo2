//! The thread that looks after the connections: the part of the Mac app's `monitor` that is about servers.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use rune::AppHandle;

use crate::config::Config;
use crate::fleet::Fleet;
use crate::frame::Frame;
use crate::live;
use crate::mac;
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
    let mut begins = BTreeSet::new();
    // What each shows, as news of one server comes with the last of all others.
    let mut shown: BTreeMap<String, Arc<Frame>> = BTreeMap::new();
    let mut leaves: Option<Instant> = None;
    let show_followed = |followed: &BTreeSet<String>, refused: Option<&'static str>| {
        let followed = followed.clone();
        screen.update(move |ui, _| (ui.followed, ui.follow_refused) = (followed, refused));
    };
    show_followed(&followed, None);
    // iOS can't be asked before the app runs.
    screen.update(|ui, _| ui.icon = mac::app_icon());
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
            for name in followed.clone() {
                let Some(frame) = news.servers.get(&name).and_then(|server| server.frame.as_ref()) else { continue };
                let new = begins.remove(&name);
                if !new && shown.get(&name).is_some_and(|last| Arc::ptr_eq(last, frame)) {
                    continue;
                }
                shown.insert(name.clone(), frame.clone());
                if let Err(refused) = live::follow(&name, new, &config, frame) {
                    followed.remove(&name);
                    show_followed(&followed, refused);
                }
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
                Command::Follow { server, on } => {
                    if on {
                        begins.insert(server.clone());
                        followed.insert(server);
                        fleet.repeat();
                    } else {
                        begins.remove(&server);
                        followed.remove(&server);
                        live::unfollow(&server);
                    }
                    show_followed(&followed, None);
                }
                Command::Icon(theme) => {
                    let after = screen.clone();
                    // On the main thread, which is where iOS wants it.
                    screen.update(move |_, _| mac::set_app_icon(theme, move || after.update(|ui, _| ui.icon = mac::app_icon())));
                }
                Command::SystemSleep => leaves = Some(Instant::now() + if followed.is_empty() { Duration::ZERO } else { LINGER }),
                Command::SystemWake => {
                    // The user may have allowed notifications.
                    live::share(&config);
                    if leaves.take().is_some() {
                        live::rest();
                    } else {
                        fleet.on_wake();
                    }
                    // The user may have ended some meanwhile.
                    followed = live::followed(&config);
                    followed.extend(begins.iter().cloned());
                    show_followed(&followed, None);
                }
                _ => {}
            },
            Ok(_) => {}
        }
        if let Some(new) = changed {
            config = new;
            fleet.reconcile(&config);
            // It can only be told to stop while it is still shared.
            let gone: Vec<_> = followed.extract_if(.., |name| config.server(name).is_none()).collect();
            if !gone.is_empty() {
                gone.iter().for_each(|name| live::unfollow(name));
                begins.retain(|name| followed.contains(name));
                show_followed(&followed, None);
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
