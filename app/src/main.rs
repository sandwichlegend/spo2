mod engine;
fn main() {
    let mut e = engine::Engine::new();
    let t = std::time::Instant::now();
    e.sample(true);
    println!("first {:?}", t.elapsed());
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let t = std::time::Instant::now();
        let s = e.sample(false);
        let lite = t.elapsed();
        std::thread::sleep(std::time::Duration::from_secs(1));
        let t = std::time::Instant::now();
        let s = e.sample(true);
        println!("lite {lite:?} full {:?} cpu {} gpu {} {:?} {} t {} {} w {} {} up {} tasks {}", t.elapsed(), s.cpu_usage, s.gpu_usage, s.gpu_mhz, s.gpu_watts, s.cpu_temp, s.gpu_temp, s.system_watts, s.cpu_watts, s.uptime_secs, s.task_total);
        println!("  {}", s.cores().iter().map(|c| format!("{}{:.0}%@{:.0}", c.kind(), c.usage, c.mhz)).collect::<Vec<_>>().join(" "));
        println!("  {}", s.top_cpu().iter().take(5).map(|t| format!("{}={:.1}", t.name(), t.cpu)).collect::<Vec<_>>().join(", "));
        println!("  {}", s.top_memory().iter().take(5).map(|t| format!("{}={}M", t.name(), t.memory >> 20)).collect::<Vec<_>>().join(", "));
    }
}
