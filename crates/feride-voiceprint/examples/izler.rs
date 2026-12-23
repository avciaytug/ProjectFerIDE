//! Ölçüm aracı: listedeki WAV dosyalarının izlerini JSON satırları olarak yazar (eşikler bunlarla ayarlandı).
//!   cargo run --release -p feride-voiceprint --example izler -- <liste.txt> <çıktı.jsonl> [en çok parça] [iş parçacığı]
//! Liste satır satır dosya yoludur; `tanit:` ile başlayan satırda tanıtma kaydının izi çıkarılır.

use std::io::Write;
use std::sync::{atomic::{AtomicUsize, Ordering}, Mutex};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let list = std::fs::read_to_string(&args[0])?;
    let lines: Vec<&str> = list.lines().filter(|l| !l.is_empty()).collect();
    let num = |i: usize, or: usize| args.get(i).and_then(|a| a.parse().ok()).unwrap_or(or);
    let (most, threads) = (num(2, 4), num(3, 1));
    let model = feride_voiceprint::Model::open()?;
    let out = Mutex::new(std::io::BufWriter::new(std::fs::File::create(&args[1])?));
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some(line) = lines.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let (enroll, path) = line.strip_prefix("tanit:").map_or((false, *line), |p| (true, p));
                    let started = std::time::Instant::now();
                    let result = std::fs::read(path).map_err(Into::into).and_then(|wav| {
                        if enroll { model.enroll(&wav).map(|v| (0.0, v)) } else { model.vectors(&wav, 0.0, most) }
                    });
                    let ms = started.elapsed().as_secs_f64() * 1000.0;
                    let row = match result {
                        Ok((secs, v)) => serde_json::json!({"yol": path, "sn": secs, "izler": v, "ms": ms}),
                        Err(e) => serde_json::json!({"yol": path, "hata": e.to_string(), "ms": ms}),
                    };
                    writeln!(out.lock().unwrap(), "{row}").unwrap();
                }
            });
        }
    });
    Ok(())
}
