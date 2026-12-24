//! `spo2 now`: the computer over the next second, or one process and its children.

use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};

use crate::command::{Args, Failure, round, say, say_json, tops_text, unknown};
use crate::machine::{self, KNOWS_PROCESS_ENERGY, Sampler};
use crate::processes::{Process, Tree, busiest};
use crate::servers;
use crate::settings::home_dir;
use crate::ssh;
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
struct AllEntry {
    server: String,
    local: bool,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reading: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct AllJson {
    schema: u32,
    servers: Vec<AllEntry>,
}

pub fn main(args: &[String]) -> Result<u8, Failure> {
    let (mut span, mut span_raw, mut pid, mut json) = (Duration::from_secs(1), None::<String>, None, false);
    let (mut on, mut all) = (None::<String>, false);
    let mut args = Args::new(args);
    while let Some(flag) = args.next() {
        match flag {
            "--for" => {
                let (parsed, raw) = args.time_raw(flag)?;
                span = parsed.max(Duration::from_millis(200));
                span_raw = Some(raw.to_owned());
            }
            "--pid" => pid = Some(args.number(flag)?),
            "--json" => json = true,
            "--on" => on = Some(args.value(flag)?.to_owned()),
            "--all" => all = true,
            _ => return Err(unknown(flag)),
        }
    }
    if all && on.is_some() {
        return Err(Failure::misuse("use either --on NAME or --all, not both"));
    }
    if all && pid.is_some() {
        return Err(Failure::misuse("--pid can't be used with --all"));
    }
    if let Some(target) = on {
        return remote_now(&target, span_raw.as_deref(), pid, json);
    }
    if all {
        return all_now(span, span_raw.as_deref(), json);
    }
    match pid {
        Some(pid) => one(pid, span, json)?,
        None => {
            let (reading, lines) = sample_whole(span);
            if json {
                say_json(&reading);
            } else {
                for line in lines {
                    say(line);
                }
            }
        }
    }
    Ok(0)
}

fn remote_now_args(span_raw: Option<&str>, pid: Option<i32>, json: bool) -> Vec<String> {
    let mut remote = vec!["now".to_owned()];
    if let Some(raw) = span_raw {
        remote.push("--for".to_owned());
        remote.push(raw.to_owned());
    }
    if let Some(p) = pid {
        remote.push("--pid".to_owned());
        remote.push(p.to_string());
    }
    if json {
        remote.push("--json".to_owned());
    }
    remote
}

fn remote_error(target: &str, code: u8, stderr: &str) -> Failure {
    let msg = stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.strip_prefix("spo2: ").unwrap_or(l))
        .unwrap_or("remote command failed");
    Failure { code: if code == 0 { 1 } else { code }, words: format!("{target}: {msg}") }
}

fn parse_remote_json(target: &str, stdout: &str) -> Result<Value, Failure> {
    let mut value: Value = serde_json::from_str(stdout).map_err(|_| {
        Failure::nothing(format!("{target} sent unexpected output. Update spo2 on {target}."))
    })?;
    if let Some(schema) = value.get("schema").and_then(Value::as_u64) {
        ssh::check_schema(schema as u32, target)?;
    }
    if let Some(obj) = value.as_object_mut() {
        obj.insert("server".to_owned(), json!(target));
    }
    Ok(value)
}

fn remote_now(target: &str, span_raw: Option<&str>, pid: Option<i32>, json: bool) -> Result<u8, Failure> {
    let home = home_dir();
    servers::find_server(&home, target)?;
    let out = ssh::run_remote_spo2(&home, target, &remote_now_args(span_raw, pid, json))?;
    if out.code != 0 {
        return Err(remote_error(target, out.code, &out.stderr));
    }
    if json {
        let value = parse_remote_json(target, &out.stdout)?;
        say_json(&value);
    } else {
        print!("{}", out.stdout);
    }
    Ok(0)
}

fn all_now(span: Duration, span_raw: Option<&str>, json: bool) -> Result<u8, Failure> {
    let home = home_dir();
    let list = servers::load_list(&home);
    let remote_args = remote_now_args(span_raw, None, json);
    let handles: Vec<_> = list
        .into_iter()
        .map(|entry| {
            let home = home.clone();
            let args = remote_args.clone();
            let name = entry.name.clone();
            thread::spawn(move || {
                let res = ssh::run_remote_spo2(&home, &name, &args).and_then(|out| {
                    if out.code != 0 {
                        Err(remote_error(&name, out.code, &out.stderr))
                    } else if json {
                        parse_remote_json(&name, &out.stdout).map(|v| (Some(v), String::new()))
                    } else {
                        Ok((None, out.stdout))
                    }
                });
                (name, res)
            })
        })
        .collect();

    let (local_reading, local_lines) = sample_whole(span);
    let local_name = format!("this {COMPUTER}");
    let mut any_failed = false;

    if json {
        let mut entries = vec![AllEntry {
            server: local_name,
            local: true,
            ok: true,
            reading: Some(serde_json::to_value(&local_reading).expect("reading is JSON")),
            error: None,
        }];
        for handle in handles {
            let (name, res) = handle.join().unwrap_or_else(|_| ("unknown".into(), Err(Failure::nothing("worker panicked"))));
            match res {
                Ok((reading, _)) => entries.push(AllEntry { server: name, local: false, ok: true, reading, error: None }),
                Err(why) => {
                    any_failed = true;
                    entries.push(AllEntry { server: name, local: false, ok: false, reading: None, error: Some(why.words) });
                }
            }
        }
        say_json(&AllJson { schema: 1, servers: entries });
    } else {
        say(&local_name);
        for line in local_lines {
            say(line);
        }
        for handle in handles {
            let (name, res) = handle.join().unwrap_or_else(|_| ("unknown".into(), Err(Failure::nothing("worker panicked"))));
            say("");
            say(&name);
            match res {
                Ok((_, text)) => print!("{text}"),
                Err(why) => {
                    any_failed = true;
                    let msg = why.words.strip_prefix(&format!("{name}: ")).unwrap_or(&why.words);
                    say(format!("error   {msg}"));
                }
            }
        }
    }
    Ok(u8::from(any_failed))
}

fn pressure_name(level: u32) -> &'static str {
    match level {
        4 => "critical",
        2 => "high",
        1 => "normal",
        _ => "unknown",
    }
}

fn sample_whole(span: Duration) -> (Whole, Vec<String>) {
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
    let reading = Whole {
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
    };
    let mut lines = Vec::new();
    let mut state = vec![format!("{busy:.1} of {count} cores")];
    state.extend(s.gpu_usage.is_finite().then(|| format!("GPU {}", percent(s.gpu_usage))));
    state.extend(s.cpu_temp.is_finite().then(|| degrees(s.cpu_temp)));
    state.extend(s.system_watts.is_finite().then(|| watts(s.system_watts)));
    lines.push(format!("busy    {}", state.join(" · ")));
    lines.push(format!("free    {idle:.1} cores · {} memory · {} disk", memory(free), storage(s.disk_free)));
    let (used, total, swap) = (memory(s.memory_used), memory(s.memory_total), memory(s.swap_used));
    lines.push(format!("memory  pressure {pressure} · {used} of {total} used · {swap} swap"));
    if top.first().is_some_and(|b| b.cores >= 0.05) {
        lines.push(format!("top     {} cores", tops_text(&top, 4)));
    }
    let large: Vec<_> = s.top_memory.iter().take(3).map(|t| format!("{} {}", t.name, memory(t.memory))).collect();
    lines.push(format!("large   {}", large.join(" · ")));
    (reading, lines)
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
