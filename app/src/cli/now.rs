//! `spo2 now`: the Mac over the next second, or one process and its children.

use std::time::{Duration, Instant};

use serde_json::json;

use super::{Args, Failure, pressure, print, round, tops, tops_json, unknown};
use crate::engine::{Engine, known};
use crate::frame::{degrees, duration, memory, percent, watts};
use crate::processes::{Process, Tree, busiest};

pub fn main(args: &[String]) -> Result<i32, Failure> {
    let (mut span, mut pid, mut json) = (Duration::from_secs(1), None, false);
    let mut args = Args::new(args);
    while let Some(flag) = args.next() {
        match flag {
            "--for" => span = args.time(flag)?.max(Duration::from_millis(200)),
            "--pid" => pid = Some(args.number(flag)?),
            "--json" => json = true,
            _ => return Err(unknown(flag)),
        }
    }
    match pid {
        Some(pid) => one(pid, span, json),
        None => whole(span, json),
    }
}

fn whole(span: Duration, as_json: bool) -> Result<i32, Failure> {
    let mut engine = Engine::new();
    engine.sample(false);
    let (began, before) = (Instant::now(), Process::all());
    std::thread::sleep(span);
    let after = Process::all();
    let secs = began.elapsed().as_secs_f64();
    let s = engine.sample(true);
    let count = s.cores().len();
    let busy = f64::from(s.cpu_usage) / 100.0 * count as f64;
    let top = busiest(&before, &after, secs, |_| false);
    let free = s.memory_total.saturating_sub(s.memory_used);
    let mut large: Vec<_> = s.top_memory().iter().map(|t| (t.name(), t.pid, t.memory)).collect();
    large.truncate(3);
    if as_json {
        print(&json!({
            "schema": 1, "seconds": round(secs, 2),
            "cores": count, "busy_cores": round(busy, 2), "free_cores": round(count as f64 - busy, 2),
            "memory_total_bytes": s.memory_total, "memory_used_bytes": s.memory_used, "memory_free_bytes": free,
            "memory_pressure": pressure(s.memory_pressure), "swap_used_bytes": s.swap_used,
            "gpu_percent": round(s.gpu_usage, 1), "cpu_celsius": round(s.cpu_temp, 1), "mac_watts": round(s.system_watts, 1),
            "disk_free_bytes": s.disk_free,
            "top_cpu": tops_json(&top, 5),
            "top_memory": large.iter().map(|(name, pid, bytes)| json!({"name": name, "pid": pid, "bytes": bytes})).collect::<Vec<_>>(),
        }));
        return Ok(0);
    }
    let mut state = vec![format!("{busy:.1} of {count} cores"), format!("GPU {}", percent(s.gpu_usage))];
    state.extend(known(s.cpu_temp).map(degrees));
    state.extend(known(s.system_watts).map(watts));
    println!("busy    {}", state.join(" · "));
    println!("free    {:.1} cores · {} memory · {} disk", count as f64 - busy, memory(free), crate::frame::storage(s.disk_free));
    println!("memory  pressure {} · {} of {} used · {} swap", pressure(s.memory_pressure), memory(s.memory_used), memory(s.memory_total), memory(s.swap_used));
    if top.first().is_some_and(|t| t.2 >= 0.05) {
        println!("top     {} cores", tops(&top, 4));
    }
    println!("large   {}", large.iter().map(|(name, _, bytes)| format!("{name} {}", memory(*bytes))).collect::<Vec<_>>().join(" · "));
    Ok(0)
}

fn one(pid: i32, span: Duration, as_json: bool) -> Result<i32, Failure> {
    if Process::find(pid).is_none() {
        return Err(Failure::nothing(format!("no process {pid} that this user may inspect")));
    }
    let mut tree = Tree::new(pid);
    tree.update(&Process::all());
    let (began, cpu, joules, first) = (Instant::now(), tree.cpu_secs(), tree.joules(), tree.memory());
    let mut ended = false;
    while began.elapsed() < span && !ended {
        std::thread::sleep(Duration::from_millis(250).min(span.saturating_sub(began.elapsed())));
        tree.update(&Process::all());
        ended = !tree.contains(pid);
    }
    let secs = began.elapsed().as_secs_f64();
    // What a new child had used before it was first seen is its own work too, all of it in this span.
    let (cores, draw) = ((tree.cpu_secs() - cpu) / secs, (tree.joules() - joules) / secs);
    let mut parts: Vec<&Process> = tree.alive().collect();
    parts.sort_by_key(|p| std::cmp::Reverse(p.memory));
    let name = parts.iter().find(|p| p.pid == pid).map_or_else(|| format!("pid {pid}"), |p| p.name());
    if as_json {
        print(&json!({
            "schema": 1, "seconds": round(secs, 2), "pid": pid, "name": name, "exited": ended,
            "processes": parts.len(), "cores": round(cores, 2), "cpu_watts": round(draw, 2),
            "memory_start_bytes": first, "memory_end_bytes": tree.memory(), "memory_peak_bytes": tree.peak,
            "largest": parts.iter().take(5).map(|p| json!({"name": p.name(), "pid": p.pid, "bytes": p.memory})).collect::<Vec<_>>(),
        }));
        return Ok(0);
    }
    if ended {
        println!("{name} ({pid}) exited after {}", duration(secs as f32));
    } else {
        println!("{name} ({pid}) and {} more, over {}", parts.len() - 1, duration(secs as f32));
    }
    println!("cpu     {cores:.2} cores · {} of CPU power", watts(draw as f32));
    println!("memory  {} at first · {} at the end · {} at most", memory(first), memory(tree.memory()), memory(tree.peak));
    if parts.len() > 1 {
        let words: Vec<_> = parts.iter().take(4).map(|p| format!("{} ({}) {}", p.name(), p.pid, memory(p.memory))).collect();
        println!("large   {}", words.join(" · "));
    }
    Ok(0)
}
