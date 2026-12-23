//! Donanım ölçümü: RAM, fiziksel çekirdek, GPU belleği.
//!
//! GPU belleği llama-server'ın kendi `--list-devices` çıktısından okunur; bu çıktı
//! Vulkan, CUDA, ROCm ve Metal için aynı biçimdedir ve sürücünün o an gerçekten
//! ayırabileceği belleği bildirir. RAM ve çekirdek `sysinfo` ile süreç içinde ölçülür
//! (v5.3.8'deki gibi her ölçümde PowerShell açılmaz).

use regex::Regex;
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

use crate::paths::Paths;

#[derive(Clone, Debug, Serialize)]
pub struct GpuDevice {
    /// Vulkan0, CUDA0, ROCm0, MTL0 …
    pub id: String,
    pub name: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

impl GpuDevice {
    pub fn is_vulkan(&self) -> bool {
        self.id.starts_with("Vulkan")
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct HardwareInfo {
    pub ram_total_bytes: u64,
    pub ram_available_bytes: u64,
    pub physical_cores: usize,
    pub gpus: Vec<GpuDevice>,
    /// GPU sistem RAM'ini paylaşıyor mu (AMD/Intel APU, Apple Silicon)?
    pub unified_memory: bool,
    /// Linux AMD APU: GPU'nun kullanabildiği üst sınır (GTT) ve önerilen değer.
    pub gpu_memory_limit_bytes: Option<u64>,
    pub suggested_gpu_memory_limit_bytes: Option<u64>,
    /// Paylaşımlı bellekli GPU'ya (APU) BIOS/sürücüyle ayrılmış, işletim sisteminin RAM olarak görmediği bellek
    /// (Windows: AMD Adrenalin "Değişken Grafik Belleği", Linux: amdgpu VRAM). GPU önce bu kısmı kullanır; model
    /// buraya sığdığı sürece RAM'den yer kaplamaz.
    pub dedicated_gpu_bytes: Option<u64>,
    /// Windows: kullanılabilir sanal bellek taahhüdü (RAM + sayfa dosyası − kullanılan). Windows GPU'ya yüklenen
    /// belleği de bu sınırdan düşer.
    pub commit_available_bytes: Option<u64>,
    /// Windows: sayfa dosyasının daha ne kadar büyüyebileceği (bkz. [`pagefile_growth`]). Taahhüt sınırı dolunca
    /// Windows sayfa dosyasını büyütür; bu pay kadar daha bellek kullanılabilir.
    pub commit_growable_bytes: Option<u64>,
    pub os: String,
    pub cpu_name: String,
}

impl HardwareInfo {
    pub fn primary_gpu(&self) -> Option<&GpuDevice> {
        self.gpus.first()
    }

    pub fn can_raise_gpu_memory_limit(&self) -> bool {
        matches!((self.gpu_memory_limit_bytes, self.suggested_gpu_memory_limit_bytes),
            (Some(l), Some(s)) if s > l + (4u64 << 30))
    }

    pub fn describe(&self) -> String {
        use crate::util::gib;
        let g = match self.primary_gpu() {
            None => "GPU bulunamadı".to_string(),
            Some(g) => format!(
                "{} — {} GiB{}, {} GiB boş",
                g.name,
                gib(g.total_bytes),
                match (self.unified_memory, self.dedicated_gpu_bytes.filter(|d| *d >= 2 << 30)) {
                    (false, _) => String::new(),
                    (true, Some(d)) => format!(" ({} GiB ayrılmış, kalanı paylaşımlı)", gib(d)),
                    (true, None) => " (paylaşımlı)".to_string(),
                },
                gib(g.free_bytes)
            ),
        };
        format!(
            "{g} • RAM {} GiB ({} GiB boş) • {} çekirdek",
            gib(self.ram_total_bytes),
            gib(self.ram_available_bytes),
            self.physical_cores
        )
    }
}

static DEV_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*([A-Za-z]+\d+):\s*(.+?)\s*\((\d+)\s*MiB,\s*(\d+)\s*MiB free\)").unwrap()
});

/// Sistem belleğini paylaşan (tümleşik) GPU mu? Apple, Intel'in tümleşik GPU'ları (UHD, Iris, Meteor/Lunar Lake
/// Arc), AMD APU'lar (Radeon 8060S/890M/780M, "Radeon(TM) Graphics") ve NVIDIA'nın birleşik bellekli yongaları
/// (GB10, Jetson). Ayrık kartlar (GeForce, Radeon RX / Pro W, Arc A/B serisi…) değildir. Karar yalnızca modelin
/// çalışacağı GPU için verilir: dizüstünde Intel UHD + NVIDIA varsa NVIDIA ayrık kart olarak kalır.
pub fn is_integrated_gpu(name: &str) -> bool {
    static AMD_DISCRETE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\brx\s*\d|\brx\s*vega|pro\s*w\d|ai\s*pro|instinct|radeon\s*vii|firepro|\br[579]\s*\d{3}\b|\bhd\s*\d{4}\b|vega\s*(56|64)\b|frontier")
            .unwrap()
    });
    static INTEL_DISCRETE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"arc(\(tm\))?\s*(pro\s*)?[ab]\d{2,3}\b|arc(\(tm\))?\s*pro|data\s*center\s*gpu").unwrap());
    let n = name.to_lowercase();
    if n.contains("apple") {
        return true;
    }
    if n.contains("nvidia") || n.contains("geforce") || n.contains("quadro") || n.contains("tesla") {
        return ["gb10", "tegra", "orin", "thor"].iter().any(|x| n.contains(x));
    }
    if n.contains("intel") {
        return !INTEL_DISCRETE.is_match(&n);
    }
    if n.contains("radeon") || n.contains("amd") {
        return !AMD_DISCRETE.is_match(&n);
    }
    false
}

/// Modelin çalışacağı GPU önce gelecek biçimde sıralar: ayrık kartlar tümleşik olanlardan önce, sonra belleği büyük
/// olan. (Vulkan dizüstünde Intel UHD'yi NVIDIA'dan önce listeleyebilir.)
pub fn sort_gpus(gpus: &mut [GpuDevice]) {
    gpus.sort_by_key(|g| (is_integrated_gpu(&g.name), std::cmp::Reverse(g.total_bytes)));
}

/// `llama-server --list-devices` çıktısını ayrıştırır.
pub fn parse_list_devices(out: &str) -> Vec<GpuDevice> {
    DEV_LINE
        .captures_iter(out)
        .map(|m| GpuDevice {
            id: m[1].to_string(),
            name: m[2].trim().to_string(),
            total_bytes: m[3].parse::<u64>().unwrap_or(0) << 20,
            free_bytes: m[4].parse::<u64>().unwrap_or(0) << 20,
        })
        .collect()
}

/// AMD GPU adından ROCm (gfx) ailesi: Lemonade'in ROCm derlemeleri GPU ailesine özel yayınlanır
/// (`llama-…-windows-rocm-gfx1151-x64.zip`). Bilinmeyen GPU için `None`.
pub fn rocm_family(gpu_name: &str) -> Option<&'static str> {
    let n = gpu_name.to_lowercase();
    if !n.contains("radeon") && !n.contains("amd") {
        return None;
    }
    let has = |xs: &[&str]| xs.iter().any(|x| n.contains(x));
    // Tümleşik (APU) GPU'lar: adlarında model numarası var.
    if has(&["8060s", "8050s", "8040s"]) {
        return Some("gfx1151"); // Strix Halo
    }
    if has(&["890m", "880m"]) {
        return Some("gfx1150"); // Strix Point
    }
    if has(&["860m", "840m", "820m"]) {
        return Some("gfx1152"); // Krackan Point
    }
    if has(&["780m", "760m", "740m"]) {
        return Some("gfx110X"); // Phoenix / Hawk Point (gfx1103)
    }
    if has(&["680m", "660m", "610m"]) {
        return Some("gfx103X"); // Rembrandt / Raphael (gfx1035/1036)
    }
    // Ayrık ekran kartları: RX 9000 → RDNA4, RX 7000 → RDNA3, RX 6000 → RDNA2.
    static RX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"rx\s*([5-9])\d{3}").unwrap());
    if let Some(c) = RX.captures(&n) {
        return match &c[1] {
            "9" => Some("gfx120X"),
            "7" => Some("gfx110X"),
            "6" => Some("gfx103X"),
            _ => None,
        };
    }
    if has(&["ai pro r9700", "ai pro r9600"]) {
        return Some("gfx120X");
    }
    if has(&["pro w7", "pro w7900", "pro w7800"]) {
        return Some("gfx110X");
    }
    None
}

/// RAM ve işlemci bilgisi (hızlı, süreç içinde).
pub fn ram_and_cpu() -> (u64, u64, usize, String) {
    let mut sys = sysinfo::System::new();
    sys.refresh_memory();
    sys.refresh_cpu_all();
    let total = sys.total_memory();
    let avail = sys.available_memory();
    let logical = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let cores = sys.physical_core_count().filter(|c| *c > 0).unwrap_or(if logical >= 8 { logical / 2 } else { logical });
    let cpu = sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default();
    (total, avail, cores, cpu)
}

/// Kurulu llama-server'ın desteklediği seçenekler (`--help`). "ngl-all" sözde bayrağı,
/// `-ngl all` değerinin kabul edildiğini belirtir.
pub async fn llama_flags(paths: &Paths, server: &Path) -> BTreeSet<String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|[^\w-])(--[a-z0-9][a-z0-9-]*)").unwrap());
    if crate::winsec::engine_blocked() {
        return BTreeSet::new();
    }
    let mut cmd = crate::proc::command(paths, &server.to_string_lossy(), &["--help".to_string()]);
    let Ok((code, out, err, _)) = crate::proc::run_capture(&mut cmd, std::time::Duration::from_secs(20)).await else {
        return BTreeSet::new();
    };
    if code != Some(0) && crate::winsec::note_engine_result(code, &format!("{out}{err}")) {
        return BTreeSet::new();
    }
    let help = format!("{out}\n{err}");
    let mut flags: BTreeSet<String> = RE.captures_iter(&help).map(|c| c[1].to_string()).collect();
    if help.contains("'all'") {
        flags.insert("ngl-all".into());
    }
    // `--spec-type draft-mtp`: modelin kendi MTP katmanıyla hızlandırma (b12478 ve sonrası).
    if help.contains("draft-mtp") {
        flags.insert("spec-mtp".into());
    }
    if flags.len() > 20 {
        flags
    } else {
        BTreeSet::new()
    }
}

/// GPU'ları `llama-server --list-devices` ile listeler. Sürücü o an meşgulse (az önce kapatılan bir modelin
/// belleği bırakılırken, Windows'ta virüs taraması sürerken…) liste bir kerelik boş ya da eksik gelebilir;
/// yanlışlıkla "GPU yok" deyip modeli işlemcide (10 kat yavaş) başlatmamak için birkaç kez denenir.
pub async fn list_gpus(paths: &Paths, server: &Path) -> Vec<GpuDevice> {
    const ATTEMPTS: u32 = 3;
    crate::winsec::restore_llama_backends(server);
    for attempt in 1..=ATTEMPTS {
        // `-v`: hangi işlemci arka ucunun yüklendiğini ("loaded CPU backend from …") yeni sürümler yalnızca ayrıntılı
        // günlükte yazıyor.
        let mut cmd = crate::proc::command(paths, &server.to_string_lossy(), &["-v".to_string(), "--list-devices".to_string()]);
        let (code, all, timed_out) = match crate::proc::run_capture(&mut cmd, std::time::Duration::from_secs(30)).await {
            Ok((code, out, err, timed_out)) => (code, format!("{out}\n{err}"), timed_out),
            Err(e) => (None, format!("başlatılamadı: {e}"), false),
        };
        if code.is_some_and(|c| c != 0) && crate::winsec::note_engine_result(code, &all) {
            return vec![];
        }
        // Windows Akıllı Uygulama Denetimi'nin her açılışta bildirim göstermemesi için kullanılmayan arka uçları kaldır.
        if code == Some(0) {
            crate::winsec::prune_llama_backends(server, &all);
        }
        let mut gpus = parse_list_devices(&all);
        gpus.retain(|g| !g.name.to_lowercase().contains("llvmpipe"));
        // Liste sorunsuz geldi ama boşsa ve bu bilgisayarda daha önce hiç GPU görülmediyse gerçekten GPU yoktur;
        // her ölçümde boşuna beklemeyelim. Daha önce görüldüyse boş liste geçici bir sürücü durumudur.
        let seen_marker = paths.cache().join("gpu-seen");
        let clean_empty = code == Some(0) && !timed_out && all.contains("Available devices") && !seen_marker.is_file();
        if !gpus.is_empty() {
            let _ = std::fs::create_dir_all(paths.cache());
            let _ = std::fs::write(&seen_marker, gpus[0].name.as_bytes());
        }
        if !gpus.is_empty() || clean_empty {
            if attempt > 1 {
                tracing::info!("GPU {attempt}. denemede bulundu: {} adet", gpus.len());
            }
            return gpus;
        }
        tracing::warn!(
            "GPU listesi alınamadı (deneme {attempt}/{ATTEMPTS}, çıkış {code:?}{}): {}",
            if timed_out { ", zaman aşımı" } else { "" },
            crate::util::truncate_end(all.trim(), 300)
        );
        if attempt < ATTEMPTS {
            tokio::time::sleep(std::time::Duration::from_millis(1500 * attempt as u64)).await;
        }
    }
    vec![]
}

pub async fn probe(paths: &Paths, server: Option<&Path>) -> HardwareInfo {
    let (total, avail, cores, cpu_name) = tokio::task::spawn_blocking(ram_and_cpu).await.unwrap_or((16 << 30, 8 << 30, 4, String::new()));
    let mut gpus = match server.filter(|_| !crate::winsec::engine_blocked()) {
        Some(server) => list_gpus(paths, server).await,
        None => vec![],
    };
    sort_gpus(&mut gpus);

    // Paylaşımlı bellek kararı yalnızca modelin çalışacağı GPU'ya göre verilir. (Eskiden listedeki herhangi bir
    // tümleşik GPU — ör. NVIDIA'lı dizüstündeki Intel UHD — 6 GB'lık ayrık karta da APU kuralını, %35 masaüstü
    // payını uyguluyordu.)
    let unified = cfg!(target_os = "macos") || gpus.first().is_some_and(|g| is_integrated_gpu(&g.name));
    let linux_apu = linux_amd_apu_limits(total).filter(|_| unified);
    let dedicated = match gpus.first().filter(|_| unified) {
        Some(g) => {
            let name = g.name.clone();
            tokio::task::spawn_blocking(move || dedicated_gpu_memory(&name)).await.ok().flatten()
        }
        None => None,
    };
    HardwareInfo {
        ram_total_bytes: total,
        ram_available_bytes: avail,
        physical_cores: cores.max(1),
        gpus,
        unified_memory: unified,
        gpu_memory_limit_bytes: linux_apu.map(|l| l.0),
        suggested_gpu_memory_limit_bytes: linux_apu.map(|l| l.1),
        dedicated_gpu_bytes: dedicated,
        commit_available_bytes: commit_available(),
        commit_growable_bytes: commit_growable(),
        os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        cpu_name,
    }
}

/// Tümleşik GPU'ya ayrılmış (işletim sisteminin RAM olarak görmediği) bellek.
/// Windows: ekran kartı sürücüsünün kayıt defterindeki `HardwareInformation.qwMemorySize` (Görev Yöneticisi'ndeki
/// "Ayrılmış GPU belleği"; AMD Adrenalin'deki "Değişken Grafik Belleği" ayarı bunu değiştirir).
/// Linux: tek AMD GPU'nun `mem_info_vram_total` değeri. macOS'ta bellek gerçekten ortaktır: `None`.
#[allow(unused_variables)]
fn dedicated_gpu_memory(gpu_name: &str) -> Option<u64> {
    #[cfg(windows)]
    {
        windows_dedicated_vram(gpu_name)
    }
    #[cfg(target_os = "linux")]
    {
        let n = gpu_name.to_lowercase();
        if !n.contains("amd") && !n.contains("radeon") {
            return None;
        }
        let mut found = vec![];
        for e in std::fs::read_dir("/sys/class/drm").ok()?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.starts_with("card") || !name[4..].chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let dev = e.path().join("device");
            if std::fs::read_to_string(dev.join("vendor")).map(|v| v.trim() != "0x1002").unwrap_or(true) {
                continue;
            }
            if let Some(b) = std::fs::read_to_string(dev.join("mem_info_vram_total")).ok().and_then(|v| v.trim().parse::<u64>().ok()) {
                found.push(b);
            }
        }
        // Birden çok AMD GPU varsa hangisinin tümleşik olduğu bilinemez.
        (found.len() == 1).then(|| found[0])
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

/// Çalışan bir sürecin bellek kullanımı: (RAM'deki çalışma kümesi, Windows'ta sanal bellek taahhüdü).
pub fn process_memory(pid: u32) -> Option<(u64, Option<u64>)> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        };
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        // SAFETY: tanıtıcı yalnızca okuma izniyle açılır ve kapatılır; yapı doğru boyutla verilir.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
            c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            let ok = K32GetProcessMemoryInfo(h, (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(), c.cb);
            CloseHandle(h);
            (ok != 0).then_some((c.WorkingSetSize as u64, Some(c.PrivateUsage as u64)))
        }
    }
    #[cfg(not(windows))]
    {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
        let pid = Pid::from_u32(pid);
        let mut sys = System::new();
        sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing().with_memory());
        sys.process(pid).map(|p| (p.memory(), None))
    }
}

impl HardwareInfo {
    /// Plan önizlemesi için: yeni model başlatılırken önce çalışan model kapatılır, bu yüzden onun kullandığı RAM
    /// ve sanal bellek taahhüdü boşalmış sayılır. (Yoksa model yüklüyken bakılan plan, aslında sığan bir model için
    /// "RAM yetmiyor" ya da "taahhüt sınırı aşılacak" der.)
    pub fn add_back_running(&mut self, rss: u64, commit: Option<u64>) {
        self.ram_available_bytes = (self.ram_available_bytes + rss).min(self.ram_total_bytes);
        if let (Some(avail), Some(c)) = (self.commit_available_bytes, commit) {
            self.commit_available_bytes = Some(avail + c);
        }
    }
}

/// Windows'ta kullanılabilir sanal bellek taahhüdü (`GlobalMemoryStatusEx.ullAvailPageFile`).
pub(crate) fn commit_available() -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        // SAFETY: yapı sıfırla doldurulup boyutu yazıldıktan sonra yalnızca okunmak üzere API'ye verilir.
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
            return Some(m.ullAvailPageFile);
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Boyutu Windows'un yönettiği sayfa dosyası belgelere göre RAM'in 3 katına (birimin 1/8'iyle sınırlı) kadar büyür.
/// Ama Windows'un 31,6 GB RAM gördüğü bir Strix Halo'da, sayfa dosyası RAM'in ~2 katındayken (taahhüt sınırı 94 GB)
/// bellek bitti ve model çöktü: Windows ya daha fazla büyütmedi ya da yetişemedi. Bu yüzden hesapta 2 kat sayılır.
const PAGEFILE_RAM_FACTOR: u64 = 2;
/// Sayfa dosyası büyüse de diskte en az bu kadar yer kalsın.
const PAGEFILE_DISK_RESERVE: u64 = 20 << 30;

/// Sayfa dosyası daha ne kadar büyüyebilir (bayt). `files`: sayfa dosyaları (sürücü, en büyük boyut; `None` = boyutu
/// Windows yönetiyor). `disk`: sürücünün (boş, toplam) baytı. Hiç ya da birden çok sayfa dosyası varsa temkinli
/// davranılır (0). Bugünkü sayfa dosyası, taahhüt sınırından RAM çıkarılarak bulunur.
pub fn pagefile_growth(
    total_phys: u64,
    commit_limit: u64,
    files: &[(String, Option<u64>)],
    disk: impl Fn(&str) -> Option<(u64, u64)>,
) -> u64 {
    let [(drive, max_size)] = files else { return 0 };
    let Some((free, total)) = disk(drive) else { return 0 };
    let max_size = max_size.unwrap_or_else(|| (PAGEFILE_RAM_FACTOR * total_phys).min(total / 8));
    let current = commit_limit.saturating_sub(total_phys);
    max_size.saturating_sub(current).min(free.saturating_sub(PAGEFILE_DISK_RESERVE))
}

/// Kayıt defterindeki `PagingFiles` satırları: `C:\pagefile.sys 0 0` (boyutu Windows yönetir), `?:\pagefile.sys`
/// (tüm sürücülerde Windows yönetir; sistem sürücüsü sayılır), `D:\pagefile.sys 4096 8192` (sabit, MB).
pub fn parse_paging_files(lines: &[String], system_drive: &str) -> Vec<(String, Option<u64>)> {
    lines
        .iter()
        .filter_map(|l| {
            let parts: Vec<&str> = l.split_whitespace().collect();
            let mut drive: String = parts.first()?.chars().take(2).collect();
            if drive.starts_with('?') {
                drive = system_drive.to_string();
            }
            let max_mb = parts.get(2).and_then(|x| x.parse::<u64>().ok()).filter(|m| *m > 0);
            Some((drive.to_uppercase(), max_mb.map(|m| m << 20)))
        })
        .collect()
}

#[cfg(windows)]
fn commit_growable() -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_MULTI_SZ};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let key = wide("SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management");
    let name = wide("PagingFiles");
    let mut buf = vec![0u16; 4096];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: arabellek ve boyutu birlikte verilir; yalnızca okuma yapılır.
    let rc = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), name.as_ptr(), RRF_RT_REG_MULTI_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size)
    };
    if rc != 0 {
        return None;
    }
    let len = (size as usize / 2).min(buf.len());
    let lines: Vec<String> =
        String::from_utf16_lossy(&buf[..len]).split('\0').map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
    let files = parse_paging_files(&lines, &std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()));
    // SAFETY: yapı sıfırla doldurulup boyutu yazıldıktan sonra yalnızca okunmak üzere API'ye verilir.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        return None;
    }
    let disk = |drive: &str| -> Option<(u64, u64)> {
        let root = wide(&format!("{drive}\\"));
        let (mut free, mut total) = (0u64, 0u64);
        // SAFETY: yol sıfırla biten geniş dizgi, çıktılar geçerli değişkenler.
        let ok = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
        (ok != 0).then_some((free, total))
    };
    Some(pagefile_growth(m.ullTotalPhys, m.ullTotalPageFile, &files, disk))
}

#[cfg(not(windows))]
fn commit_growable() -> Option<u64> {
    None
}

/// Ad karşılaştırması için: küçük harf, "(TM)"/"(R)" ve harf/rakam dışı karakterler atılır.
#[cfg_attr(not(windows), allow(dead_code))]
fn gpu_name_key(s: &str) -> String {
    s.to_lowercase().replace("(tm)", "").replace("(r)", "").chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// Windows'taki ekran kartlarının sürücü adları (kayıt defterinden; PowerShell/WMI çalıştırılmaz).
#[cfg(windows)]
pub fn windows_gpu_names() -> Vec<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    const CLASS: &str = "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let desc_name = wide("DriverDesc");
    let mut names = vec![];
    for i in 0..32 {
        let key = wide(&format!("{CLASS}\\{i:04}"));
        let mut buf = [0u16; 512];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: arabellek ve boyutu birlikte verilir; yalnızca okuma yapılır.
        let rc = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), desc_name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size)
        };
        if rc == 0 {
            let len = (size as usize / 2).min(buf.len());
            let name = String::from_utf16_lossy(&buf[..len]).trim_end_matches('\0').trim().to_string();
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

#[cfg(windows)]
fn windows_dedicated_vram(gpu_name: &str) -> Option<u64> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_ANY, RRF_RT_REG_SZ};
    const CLASS: &str = "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let desc_name = wide("DriverDesc");
    let mem_name = wide("HardwareInformation.qwMemorySize");
    let want = gpu_name_key(gpu_name);
    let mut found: Vec<(String, u64)> = vec![];
    for i in 0..32 {
        let key = wide(&format!("{CLASS}\\{i:04}"));
        let mut buf = [0u16; 512];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: arabellekler geçerli ve boyutları doğru; yalnızca okuma yapılır.
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                desc_name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if rc != 0 {
            continue;
        }
        let len = (size as usize / 2).min(buf.len());
        let desc = String::from_utf16_lossy(&buf[..len]).trim_end_matches('\0').to_string();
        let mut mem: u64 = 0;
        let mut msize = 8u32;
        // SAFETY: 8 baytlık arabellek; değer QWORD (bazı sürücülerde 8 baytlık BINARY) olarak saklanır.
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                mem_name.as_ptr(),
                RRF_RT_ANY,
                std::ptr::null_mut(),
                (&mut mem as *mut u64).cast(),
                &mut msize,
            )
        };
        if rc == 0 && msize == 8 && mem > 0 {
            found.push((gpu_name_key(&desc), mem));
        }
    }
    found
        .iter()
        .find(|(d, _)| !d.is_empty() && (*d == want || want.contains(d.as_str()) || d.contains(want.as_str())))
        .map(|x| x.1)
        .or_else(|| (found.len() == 1).then(|| found[0].1))
}

/// Linux AMD APU (küçük VRAM + GTT): GPU'nun kullanabildiği bellek GTT'dir; çekirdek
/// varsayılanı RAM'in yarısı. Önerilen sınır: RAM − 12 GiB.
#[allow(unused_variables)]
fn linux_amd_apu_limits(ram_total: u64) -> Option<(u64, u64)> {
    #[cfg(target_os = "linux")]
    {
        let rd = std::fs::read_dir("/sys/class/drm").ok()?;
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.starts_with("card") || !name[4..].chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let dev = e.path().join("device");
            let (Ok(v), Ok(g)) = (
                std::fs::read_to_string(dev.join("mem_info_vram_total")),
                std::fs::read_to_string(dev.join("mem_info_gtt_total")),
            ) else {
                continue;
            };
            let (Ok(vram), Ok(gtt)) = (v.trim().parse::<u64>(), g.trim().parse::<u64>()) else { continue };
            if vram > (8u64 << 30) {
                continue; // ayrık ekran kartı
            }
            let suggested = ram_total.saturating_sub(12u64 << 30);
            return Some((gtt, suggested.max(gtt)));
        }
        None
    }
    #[cfg(not(target_os = "linux"))]
    None
}

#[cfg(test)]
mod name_tests {
    #[test]
    fn gpu_name_key() {
        assert_eq!(super::gpu_name_key("AMD Radeon(TM) 8060S Graphics"), "amdradeon8060sgraphics");
        assert_eq!(super::gpu_name_key("AMD Radeon 8060S Graphics"), "amdradeon8060sgraphics");
    }

    #[test]
    fn own_process_memory() {
        let (rss, commit) = super::process_memory(std::process::id()).expect("kendi sürecimiz okunabilmeli");
        assert!(rss > 0);
        if cfg!(windows) {
            assert!(commit.unwrap_or(0) > 0);
        }
    }

    /// Elle: `FERIDE_TEST_PID=<llama-server pid> cargo test -p feride-core -- --ignored --nocapture running_pid`
    #[test]
    #[ignore]
    fn running_pid_memory() {
        let pid: u32 = std::env::var("FERIDE_TEST_PID").unwrap().parse().unwrap();
        let (rss, commit) = super::process_memory(pid).expect("süreç okunamadı");
        println!("pid {pid}: RAM {:.1} GiB, taahhüt {:.1} GiB", rss as f64 / (1u64 << 30) as f64, commit.unwrap_or(0) as f64 / (1u64 << 30) as f64);
    }

    #[cfg(windows)]
    #[test]
    fn windows_registry_read_does_not_panic() {
        let _ = super::windows_dedicated_vram("AMD Radeon(TM) 8060S Graphics");
        let grow = super::commit_growable();
        println!("sayfa dosyası daha {:?} GiB büyüyebilir", grow.map(|g| g >> 30));
    }

    #[test]
    fn pagefile_growth_rules() {
        use super::{pagefile_growth, parse_paging_files};
        const G: u64 = 1 << 30;
        let lines = |v: &[&str]| -> Vec<String> { v.iter().map(|s| s.to_string()).collect() };
        // Bu bilgisayar: Windows 31,6 GB RAM görüyor, sayfa dosyası 31,6 GB (sınır 63,3 GB), 913 GB disk.
        let auto = parse_paging_files(&lines(&["?:\\pagefile.sys"]), "C:");
        assert_eq!(auto, vec![("C:".to_string(), None)]);
        let disk = |free: u64| move |d: &str| (d == "C:").then_some((free, 913 * G));
        let (phys, limit) = (316 * G / 10, 633 * G / 10);
        // En çok RAM'in 2 katı (63,2 GB) − bugünkü 31,7 GB.
        assert_eq!(pagefile_growth(phys, limit, &auto, disk(109 * G)), 2 * phys - (limit - phys));
        // Disk dolarken 20 GiB yer bırakılır.
        assert_eq!(pagefile_growth(phys, limit, &auto, disk(30 * G)), 10 * G);
        assert_eq!(pagefile_growth(phys, limit, &auto, disk(15 * G)), 0);
        // Sabit boyut (MB): en büyük boyuta kadar.
        let fixed = parse_paging_files(&lines(&["c:\\pagefile.sys 16384 40960"]), "C:");
        assert_eq!(fixed, vec![("C:".to_string(), Some(40 * G))]);
        assert_eq!(pagefile_growth(phys, phys + 16 * G, &fixed, disk(109 * G)), 24 * G);
        // "Boyutu sistem yönetir" satırı (0 0).
        assert_eq!(parse_paging_files(&lines(&["C:\\pagefile.sys 0 0"]), "C:"), vec![("C:".to_string(), None)]);
        // Sayfa dosyası yok ya da birden çok: temkinli.
        assert_eq!(pagefile_growth(phys, phys, &[], disk(109 * G)), 0);
        let two = parse_paging_files(&lines(&["C:\\pagefile.sys 0 0", "D:\\pagefile.sys 0 0"]), "C:");
        assert_eq!(pagefile_growth(phys, limit, &two, disk(109 * G)), 0);
    }
}

#[cfg(test)]
mod rocm_tests {
    use super::rocm_family;

    #[test]
    fn families() {
        assert_eq!(rocm_family("AMD Radeon(TM) 8060S Graphics"), Some("gfx1151"));
        assert_eq!(rocm_family("AMD Radeon 890M Graphics"), Some("gfx1150"));
        assert_eq!(rocm_family("AMD Radeon(TM) 780M"), Some("gfx110X"));
        assert_eq!(rocm_family("AMD Radeon RX 7900 XTX"), Some("gfx110X"));
        assert_eq!(rocm_family("AMD Radeon RX 9070 XT"), Some("gfx120X"));
        assert_eq!(rocm_family("AMD Radeon RX 6800"), Some("gfx103X"));
        assert_eq!(rocm_family("NVIDIA GeForce RTX 4090"), None);
        assert_eq!(rocm_family("Intel(R) Arc(TM) Graphics"), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_devices() {
        let d = parse_list_devices(
            "Available devices:\n  Vulkan0: AMD Radeon 8060S Graphics (RADV STRIX_HALO) (64481 MiB, 5543 MiB free)\n  CUDA0: NVIDIA GeForce RTX 4090 (24563 MiB, 23400 MiB free)\n",
        );
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].id, "Vulkan0");
        assert_eq!(d[0].total_bytes, 64481 << 20);
        assert_eq!(d[0].free_bytes, 5543 << 20);
        assert_eq!(d[1].name, "NVIDIA GeForce RTX 4090");
        assert!(is_integrated_gpu(&d[0].name));
        assert!(!is_integrated_gpu(&d[1].name));
    }

    #[test]
    fn integrated_or_discrete() {
        for n in [
            "AMD Radeon(TM) 8060S Graphics",
            "AMD Radeon 8060S Graphics (RADV STRIX_HALO)",
            "AMD Radeon Graphics (RADV GFX1151)",
            "AMD Radeon(TM) Graphics",
            "AMD Radeon 890M Graphics",
            "AMD Radeon(TM) 780M",
            "AMD Radeon(TM) Vega 8 Graphics",
            "Intel(R) UHD Graphics 630",
            "Intel(R) Iris(R) Xe Graphics",
            "Intel(R) Arc(TM) Graphics",
            "Intel(R) Arc(TM) 140V GPU (16GB)",
            "Apple M4 Max",
            "NVIDIA GB10",
        ] {
            assert!(is_integrated_gpu(n), "tümleşik olmalı: {n}");
        }
        for n in [
            "NVIDIA GeForce GTX 1660 Ti",
            "NVIDIA GeForce RTX 2060",
            "NVIDIA GeForce RTX 4050 Laptop GPU",
            "NVIDIA RTX A2000 Laptop GPU",
            "AMD Radeon RX 7900 XTX",
            "AMD Radeon RX 9070 XT (RADV GFX1201)",
            "AMD Radeon Pro W7900",
            "AMD Radeon AI PRO R9700",
            "AMD Radeon RX Vega 64",
            "AMD Radeon R9 390",
            "Intel(R) Arc(TM) A770 Graphics",
            "Intel(R) Arc(TM) B580 Graphics",
            "Intel(R) Arc(TM) Pro B60 Graphics",
        ] {
            assert!(!is_integrated_gpu(n), "ayrık olmalı: {n}");
        }
    }

    #[test]
    fn discrete_gpu_first() {
        // NVIDIA'lı dizüstünde Vulkan, Intel UHD'yi de listeler; model NVIDIA'da çalışmalı.
        let mut g = parse_list_devices(
            "Available devices:\n  Vulkan0: Intel(R) UHD Graphics 630 (8064 MiB, 7000 MiB free)\n  Vulkan1: NVIDIA GeForce RTX 2060 (6144 MiB, 5427 MiB free)\n",
        );
        sort_gpus(&mut g);
        assert_eq!(g[0].id, "Vulkan1");
        assert!(!is_integrated_gpu(&g[0].name));
    }

    #[test]
    fn ram_works() {
        let (t, a, c, _) = ram_and_cpu();
        assert!(t > 0 && a > 0 && a <= t && c > 0);
    }
}
