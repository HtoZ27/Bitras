use criterion::{criterion_group, criterion_main, Criterion};
use std::sync::{Mutex, OnceLock};

static PROBE: OnceLock<(usize, usize)> = OnceLock::new();

fn rss_kb() -> usize {
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1)?.parse::<usize>().ok())
        .map(|pages| pages * 4)
        .unwrap_or(0)
}

fn probe() -> (usize, usize) {
    *PROBE.get_or_init(|| {
        let mut samples = [0usize; 5];
        for s in samples.iter_mut() {
            let before = rss_kb();
            let mut fs = cosmic_text::FontSystem::new();
            fs.db_mut().load_system_fonts();
            *s = rss_kb().saturating_sub(before);
            std::hint::black_box(fs.db().len());
        }
        let faces = {
            let mut fs = cosmic_text::FontSystem::new();
            fs.db_mut().load_system_fonts();
            let n = fs.db().len();
            std::hint::black_box(&fs);
            n
        };
        samples.sort_unstable();
        eprintln!(
            "font_init probe: {faces} faces, RSS delta samples KiB = {samples:?} (n=5, same process)"
        );
        marginal_probe();
        p95_probe();
        mt_contention_probe();
        held_memory_probe();
        box_cold_probe();
        box_held_probe();
        box_mt_probe();
        (faces, samples[2])
    })
}

fn marginal_probe() {
    let mut times_ms = [0u128; 5];
    let mut deltas_kb = [0usize; 5];
    for i in 0..5 {
        let t0 = std::time::Instant::now();
        let before = rss_kb();
        let mut fs = cosmic_text::FontSystem::new();
        fs.db_mut().load_system_fonts();
        std::hint::black_box(fs.db().len());
        times_ms[i] = t0.elapsed().as_millis();
        deltas_kb[i] = rss_kb().saturating_sub(before);
    }
    times_ms.sort_unstable();
    deltas_kb.sort_unstable();
    eprintln!(
        "font_init marginal (2nd..6th system): time ms = {times_ms:?}, RSS KiB = {deltas_kb:?}"
    );
}

// The probe intentionally leaks its temporary Mutex so teardown does not
// distort the measured per-iteration cost.
#[allow(clippy::mem_forget)]
fn p95_probe() {
    use cosmic_text::{Attrs, Buffer, Metrics};
    let mut fs = cosmic_text::FontSystem::new();
    fs.db_mut().load_system_fonts();
    let lock = std::sync::Mutex::new(fs);
    let mut samples = Vec::with_capacity(500);
    for _ in 0..500 {
        let t0 = std::time::Instant::now();
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let metrics = Metrics::new(14.0, 18.0);
        let mut buffer = Buffer::new(&mut guard, metrics);
        buffer.set_size(Some(200.0), Some(50.0));
        buffer.set_text(
            "مرحبا بالعالم",
            &Attrs::new(),
            cosmic_text::Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(&mut guard, false);
        std::hint::black_box(buffer.layout_runs().count());
        drop(guard);
        samples.push(t0.elapsed().as_nanos());
    }
    samples.sort_unstable();
    let p50 = samples[250] as f64 / 1000.0;
    let p95 = samples[475] as f64 / 1000.0;
    let max = samples[499] as f64 / 1000.0;
    eprintln!("font_init p95 probe (lock+shape Arabic, n=500): p50={p50:.2}µs p95={p95:.2}µs max={max:.2}µs");
    std::mem::forget(lock);
}

fn mt_contention_probe() {
    use cosmic_text::{Attrs, Buffer, Metrics};
    use std::sync::{Arc, Barrier};
    static MT_SHARED: OnceLock<Mutex<cosmic_text::FontSystem>> = OnceLock::new();
    let fs: &'static Mutex<cosmic_text::FontSystem> = MT_SHARED.get_or_init(|| {
        let mut fs = cosmic_text::FontSystem::new();
        fs.db_mut().load_system_fonts();
        Mutex::new(fs)
    });
    let ufs: Arc<&'static Mutex<cosmic_text::FontSystem>> = Arc::new(fs);
    let n_threads = 4usize;
    let iters = 100usize;
    let barrier = Arc::new(Barrier::new(n_threads));
    let mut handles = Vec::with_capacity(n_threads);
    for _ in 0..n_threads {
        let (fs, barrier) = (Arc::clone(&ufs), Arc::clone(&barrier));
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            let mut local = Vec::with_capacity(iters);
            for _ in 0..iters {
                let t0 = std::time::Instant::now();
                let mut guard = fs.lock().unwrap_or_else(|e| e.into_inner());
                let metrics = Metrics::new(14.0, 18.0);
                let mut buffer = Buffer::new(&mut guard, metrics);
                buffer.set_size(Some(200.0), Some(50.0));
                buffer.set_text(
                    "مرحبا بالعالم",
                    &Attrs::new(),
                    cosmic_text::Shaping::Advanced,
                    None,
                );
                buffer.shape_until_scroll(&mut guard, false);
                std::hint::black_box(buffer.layout_runs().count());
                drop(guard);
                local.push(t0.elapsed().as_nanos());
            }
            local
        }));
    }
    let mut all: Vec<u128> = handles
        .into_iter()
        .flat_map(|h| h.join().expect("worker"))
        .collect();
    all.sort_unstable();
    let n = all.len();
    let p = |q: f64| all[((n as f64 * q) as usize).min(n - 1)] as f64 / 1000.0;
    eprintln!(
        "font_init MT contention ({} threads x {} iters, shared lock): p50={:.2}µs p95={:.2}µs max={:.2}µs",
        n_threads,
        iters,
        p(0.50),
        p(0.95),
        p(1.0)
    );
}

fn held_memory_probe() {
    let before = rss_kb();
    let mut held = Vec::new();
    let mut deltas = Vec::with_capacity(4);
    for _ in 0..4 {
        let mut fs = cosmic_text::FontSystem::new();
        fs.db_mut().load_system_fonts();
        std::hint::black_box(fs.db().len());
        held.push(fs);
        deltas.push(rss_kb().saturating_sub(before));
    }
    eprintln!("font_init held (1..4 live systems): RSS KiB over baseline = {deltas:?}");
    std::hint::black_box(held);
}

/// M1: single process-wide box -- how much RSS the ONE shared font system
/// holds (pre-M0: ~2.13MiB/system x 4 systems; post-M1: one box only).
fn box_held_probe() {
    let before = rss_kb();
    {
        let fs = bitras_fonts::font_system();
        let guard = fs.lock().unwrap_or_else(|e| e.into_inner());
        std::hint::black_box(guard.db().len());
    }
    // Late font insert goes through the box too (live path, no second system).
    let _ = bitras_fonts::load_font_data(b"x".to_vec());
    std::hint::black_box(());
    let delta = rss_kb().saturating_sub(before);
    eprintln!("font_init box held (M1 single box + live insert): RSS delta = {delta} KiB");
}

/// M1: time to first lock on the box (cold init of the shared system) + its
/// RSS footprint -- one measurement per process (OnceLock); fresh process in
/// measure.sh. This is the REAL cold boot: new_cached + load_system_fonts +
/// deferred drain, exactly as the OSK hits it.
fn box_cold_probe() {
    let before = rss_kb();
    let t0 = std::time::Instant::now();
    let fs = bitras_fonts::font_system();
    let guard = fs.lock().unwrap_or_else(|e| e.into_inner());
    let faces = guard.db().len();
    let delta_kb = rss_kb().saturating_sub(before);
    std::hint::black_box(faces);
    eprintln!(
        "font_init box cold probe: {faces} faces, {:.1} ms, RSS delta {delta_kb} KiB (M1 first lock)",
        t0.elapsed().as_secs_f64() * 1000.0
    );
}

/// M1: MT contention on the SHARED box lock (4 threads x 100, Arabic shape)
/// -- the p95 gate after M1: same harness as the pre-M0 contention probe.
fn box_mt_probe() {
    use cosmic_text::{Attrs, Buffer, Metrics};
    use std::sync::{Arc, Barrier};
    let fs = bitras_fonts::font_system();
    let ufs: Arc<&'static Mutex<cosmic_text::FontSystem>> = Arc::new(fs);
    let n_threads = 4usize;
    let iters = 100usize;
    let barrier = Arc::new(Barrier::new(n_threads));
    let mut handles = Vec::with_capacity(n_threads);
    for _ in 0..n_threads {
        let (fs, barrier) = (Arc::clone(&ufs), Arc::clone(&barrier));
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            let mut local = Vec::with_capacity(iters);
            for _ in 0..iters {
                let t0 = std::time::Instant::now();
                let mut guard = fs.lock().unwrap_or_else(|e| e.into_inner());
                let metrics = Metrics::new(14.0, 18.0);
                let mut buffer = Buffer::new(&mut guard, metrics);
                buffer.set_size(Some(200.0), Some(50.0));
                buffer.set_text(
                    "مرحبا بالعالم",
                    &Attrs::new(),
                    cosmic_text::Shaping::Advanced,
                    None,
                );
                buffer.shape_until_scroll(&mut guard, false);
                std::hint::black_box(buffer.layout_runs().count());
                drop(guard);
                local.push(t0.elapsed().as_nanos());
            }
            local
        }));
    }
    let mut all: Vec<u128> = handles
        .into_iter()
        .flat_map(|h| h.join().expect("worker"))
        .collect();
    all.sort_unstable();
    let n = all.len();
    let p = |q: f64| all[((n as f64 * q) as usize).min(n - 1)] as f64 / 1000.0;
    eprintln!(
        "font_init box MT contention ({} threads x {} iters, SHARED box lock): p50={:.2}µs p95={:.2}µs max={:.2}µs",
        n_threads,
        iters,
        p(0.50),
        p(0.95),
        p(1.0)
    );
}

fn bench_font_system_cold_scan(c: &mut Criterion) {
    let (faces, delta_kb) = probe();
    eprintln!("font_init probe: {faces} faces, ~{delta_kb} KiB RSS delta (single scan)");
    c.bench_function("font_system_cold_scan", |b| {
        b.iter(|| {
            let mut fs = cosmic_text::FontSystem::new();
            fs.db_mut().load_system_fonts();
            std::hint::black_box(fs.db().len())
        })
    });
}

/// B0 cached init (D-016): persistent system-font index cache (#510, rev
/// d55af3e). Warm run reads `$XDG_CACHE_HOME/cosmic-text/fonts.cache`.
fn bench_font_system_cached_init(c: &mut Criterion) {
    let fs = cosmic_text::FontSystem::new_cached();
    eprintln!("font_init cached probe: faces = {}", fs.db().len());
    std::hint::black_box(&fs);
    drop(fs);
    c.bench_function("font_system_cached_init", |b| {
        b.iter(|| {
            let fs = cosmic_text::FontSystem::new_cached();
            std::hint::black_box(fs.db().len())
        })
    });
}

fn shared_probe() -> &'static Mutex<cosmic_text::FontSystem> {
    static SHARED: OnceLock<Mutex<cosmic_text::FontSystem>> = OnceLock::new();
    SHARED.get_or_init(|| {
        let mut fs = cosmic_text::FontSystem::new();
        fs.db_mut().load_system_fonts();
        Mutex::new(fs)
    })
}

fn bench_shared_lock_shape(c: &mut Criterion) {
    use cosmic_text::{Attrs, Buffer, Metrics};
    let fs = shared_probe();
    let shaped = {
        let mut guard = fs.lock().unwrap_or_else(|e| e.into_inner());
        let metrics = Metrics::new(14.0, 18.0);
        let mut buffer = Buffer::new(&mut guard, metrics);
        buffer.set_size(Some(200.0), Some(50.0));
        buffer.set_text(
            "مرحبا بالعالم",
            &Attrs::new(),
            cosmic_text::Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(&mut guard, false);
        buffer.layout_runs().count()
    };
    eprintln!("font_init probe: shaped runs in sample = {shaped}");
    c.bench_function("shared_lock_shape_arabic", |b| {
        b.iter(|| {
            let mut guard = fs.lock().unwrap_or_else(|e| e.into_inner());
            let metrics = Metrics::new(14.0, 18.0);
            let mut buffer = Buffer::new(&mut guard, metrics);
            buffer.set_size(Some(200.0), Some(50.0));
            buffer.set_text(
                "مرحبا بالعالم",
                &Attrs::new(),
                cosmic_text::Shaping::Advanced,
                None,
            );
            buffer.shape_until_scroll(&mut guard, false);
            std::hint::black_box(buffer.layout_runs().count())
        })
    });
}

criterion_group!(
    benches,
    bench_font_system_cold_scan,
    bench_font_system_cached_init,
    bench_shared_lock_shape
);
criterion_main!(benches);
