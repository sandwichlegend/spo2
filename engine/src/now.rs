//! `spo2 now`: the computer over the next second, or one process and its children.

use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

use crate::command::{Args, Failure, round, say, say_json, tops_text, unknown};
use crate::machine::{self, KNOWS_PROCESS_ENERGY, Sampler};
use crate::processes::{Process, Tree, busiest};
use crate::servers;
use crate::settings::home_dir;
use crate::words::{COMPUTER, degrees, duration, memory, percent, storage, watts};

#[derive(Serialize)]
struct Holder {
    name: String,
    pid: i32,
    bytes: u64,
}

impl Holder {
    fn of(p: &Process) -> Self { Self { name: p.name.clone(), pid: p.pid, bytes: p.memory } }
}

#[derive(Serialize)]
struct TopCpu {
    name: String,
    processes: usize,
    cores: Option<f64>,
}

#[derive(Serialize)]
struct Whole {
    schema: u32,
    seconds: Option<f64>,
    cores: usize,
    busy_cores: Option<f64>,
    free_cores: Option<f64>,
    memory_total_bytes: u64,
    memory_used_bytes: u64,
    memory_free_bytes: u64,
    memory_pressure: &'static str,
    swap_used_bytes: u64,
    gpu_percent: Option<f64>,
    cpu_celsius: Option<f64>,
    mac_watts: Option<f64>,
    disk_free_bytes: u64,
    top_cpu: Vec<TopCpu>,
    top_memory: Vec<Holder>,
}

#[derive(Serialize)]
struct One {
    schema: u32,
    seconds: Option<f64>,
    pid: i32,
    name: String,
    exited: bool,
    processes: usize,
    cores: Option<f64>,
    cpu_watts: Option<f64>,
    memory_start_bytes: u64,
    memory_end_bytes: u64,
    memory_peak_bytes: u64,
    largest: Vec<Holder>,
}

#[derive(Serialize)]
struct AllEntry<'a> {
    server: &'a str,
    local: bool,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reading: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct All<'a> {
    schema: u32,
    servers: Vec<AllEntry<'a>>,
}

pub fn main(all_args: &[String]) -> Result<u8, Failure> {
    let (mut span, mut pid, mut json) = (Duration::from_secs(1), None, false);
    let (mut on, mut all) = (None, false);
    let mut args = Args::new(all_args);
    while let Some(flag) = args.next() {
        match flag {
            "--for" => span = args.time(flag)?.max(Duration::from_millis(200)),
            "--pid" => pid = Some(args.number(flag)?),
            "--on" => on = Some(args.value(flag)?),
            "--all" => all = true,
            "--json" => json = true,
            _ => return Err(unknown(flag)),
        }
    }
    if all && on.is_some() {
        return Err(Failure::misuse("use either --on NAME or --all, not both"));
    }
    if all && pid.is_some() {
        return Err(Failure::misuse("--pid can't be used with --all"));
    }
    if let Some(name) = on {
        return servers::tell(name, "now", all_args, json);
    }
    if all {
        return Ok(everywhere(span, all_args, json));
    }
    match pid {
        Some(pid) => one(pid, span, json)?,
        None => {
            if let Some(reading) = whole(span, json) {
                say_json(&reading);
            }
        }
    }
    Ok(0)
}

/// This computer and every added server, all over the same time. Returns 1 when a server didn't answer.
fn everywhere(span: Duration, args: &[String], json: bool) -> u8 {
    let home = home_dir();
    let (servers, here) = (servers::load_list(&home), format!("this {COMPUTER}"));
    let mut failed = false;
    thread::scope(|scope| {
        let ask = |name| servers::ask(&home, name, "now", args, json);
        let asked: Vec<_> = servers.iter().map(|s| (&s.name, scope.spawn(move || ask(&s.name)))).collect();
        if !json {
            say(&here);
        }
        let reading = whole(span, json).map(|own| serde_json::to_value(own).expect("readings have string keys"));
        let mut entries = vec![AllEntry { server: &here, local: true, ok: true, reading, error: None }];
        for (name, answer) in asked {
            let (reading, error) = match answer.join().expect("asking doesn't panic") {
                Ok(reading) => (Some(reading), None),
                Err(why) => (None, Some(why.words)),
            };
            failed |= error.is_some();
            if !json {
                say(format!("\n{name}"));
                print!("{}", reading.as_ref().and_then(Value::as_str).unwrap_or_default());
                if let Some(why) = &error {
                    say(format!("error   {}", why.strip_prefix(&format!("{name}: ")).unwrap_or(why)));
                }
            }
            entries.push(AllEntry { server: name, local: false, ok: error.is_none(), reading, error });
        }
        if json {
            say_json(&All { schema: 1, servers: entries });
        }
    });
    u8::from(failed)
}

fn pressure_name(level: u32) -> &'static str {
    match level {
        4 => "critical",
        2 => "high",
        1 => "normal",
        _ => "unknown",
    }
}

/// Says it in words, or returns it for JSON.
fn whole(span: Duration, json: bool) -> Option<Whole> {
    let mut sampler = Sampler::new();
    sampler.sample(false);
    let began = Instant::now();
    let before = machine::processes();
    sleep(span);
    let after = machine::processes();
    let secs = began.elapsed().as_secs_f64();
    let s = sampler.sample(true);

    let count = s.cores.len();
    let busy = f64::from(s.cpu_usage) / 100.0 * count as f64;
    let idle = count as f64 - busy;
    let top = busiest(&before, &after, secs, |_| false);
    let free = s.memory_total.saturating_sub(s.memory_used);
    let pressure = pressure_name(s.memory_pressure);
    if json {
        return Some(Whole {
            schema: 1,
            seconds: round(secs, 2),
            cores: count,
            busy_cores: round(busy, 2),
            free_cores: round(idle, 2),
            memory_total_bytes: s.memory_total,
            memory_used_bytes: s.memory_used,
            memory_free_bytes: free,
            memory_pressure: pressure,
            swap_used_bytes: s.swap_used,
            gpu_percent: round(s.gpu_usage, 1),
            cpu_celsius: round(s.cpu_temp, 1),
            mac_watts: round(s.system_watts, 1),
            disk_free_bytes: s.disk_free,
            top_cpu: top
                .iter()
                .take(5)
                .map(|b| TopCpu { name: b.name.clone(), processes: b.count, cores: round(b.cores, 2) })
                .collect(),
            top_memory: s
                .top_memory
                .iter()
                .take(3)
                .map(|t| Holder { name: t.name.clone(), pid: t.pid, bytes: t.memory })
                .collect(),
        });
    }
    let mut state = vec![format!("{busy:.1} of {count} cores")];
    state.extend(s.gpu_usage.is_finite().then(|| format!("GPU {}", percent(s.gpu_usage))));
    state.extend(s.cpu_temp.is_finite().then(|| degrees(s.cpu_temp)));
    state.extend(s.system_watts.is_finite().then(|| watts(s.system_watts)));
    say(format!("busy    {}", state.join(" · ")));
    say(format!("free    {idle:.1} cores · {} memory · {} disk", memory(free), storage(s.disk_free)));
    let (used, total, swap) = (memory(s.memory_used), memory(s.memory_total), memory(s.swap_used));
    say(format!("memory  pressure {pressure} · {used} of {total} used · {swap} swap"));
    if top.first().is_some_and(|b| b.cores >= 0.05) {
        say(format!("top     {} cores", tops_text(&top, 4)));
    }
    let large: Vec<_> = s.top_memory.iter().take(3).map(|t| format!("{} {}", t.name, memory(t.memory))).collect();
    say(format!("large   {}", large.join(" · ")));
    None
}

fn one(pid: i32, span: Duration, json: bool) -> Result<(), Failure> {
    if machine::process(pid).is_none() {
        return Err(Failure::nothing(format!("no process {pid} that this user may inspect")));
    }
    let mut tree = Tree::new(pid);
    tree.update(&machine::processes());
    let began = Instant::now();
    let (cpu, joules, first) = (tree.cpu_secs(), tree.joules(), tree.memory());
    let mut ended = false;
    while !ended && began.elapsed() < span {
        sleep(span.saturating_sub(began.elapsed()).min(Duration::from_millis(250)));
        tree.update(&machine::processes());
        ended = !tree.contains(pid);
    }
    let secs = began.elapsed().as_secs_f64();
    // What a new child had used before it was first seen is its own work too, all of it in this span.
    let cores = (tree.cpu_secs() - cpu) / secs;
    let draw = (tree.joules() - joules) / secs;
    let mut parts: Vec<&Process> = tree.alive().collect();
    parts.sort_by_key(|p| std::cmp::Reverse(p.memory));
    let name = parts.iter().find(|p| p.pid == pid).map_or_else(|| format!("pid {pid}"), |p| p.name.clone());
    if json {
        say_json(&One {
            schema: 1,
            seconds: round(secs, 2),
            pid,
            name,
            exited: ended,
            processes: parts.len(),
            cores: round(cores, 2),
            cpu_watts: round(draw, 2).filter(|_| KNOWS_PROCESS_ENERGY),
            memory_start_bytes: first,
            memory_end_bytes: tree.memory(),
            memory_peak_bytes: tree.peak,
            largest: parts.iter().take(5).map(|p| Holder::of(p)).collect(),
        });
        return Ok(());
    }
    let took = duration(secs);
    say(if ended {
        format!("{name} ({pid}) exited after {took}")
    } else {
        format!("{name} ({pid}) and {} more, over {took}", parts.len().saturating_sub(1))
    });
    let power = if KNOWS_PROCESS_ENERGY { format!(" · {} of CPU power", watts(draw as f32)) } else { String::new() };
    say(format!("cpu     {cores:.2} cores{power}"));
    let (last, most) = (memory(tree.memory()), memory(tree.peak));
    say(format!("memory  {} at first · {last} at the end · {most} at most", memory(first)));
    if parts.len() > 1 {
        let large: Vec<_> = parts.iter().take(4).map(|p| format!("{} ({}) {}", p.name, p.pid, memory(p.memory))).collect();
        say(format!("large   {}", large.join(" · ")));
    }
    Ok(())
}
