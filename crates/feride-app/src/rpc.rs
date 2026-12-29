//! Arayüzün çağırdığı yöntemler.

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

use feride_core::agent::{self, ApprovalAnswer};
use feride_core::config::ComputeMode;
use feride_core::fsops;
use feride_core::llama::StartRequest;

use crate::server::AppState;

fn p_str<'a>(p: &'a Value, k: &str) -> Result<&'a str> {
    p.get(k).and_then(|v| v.as_str()).ok_or_else(|| anyhow!("'{k}' parametresi eksik"))
}

fn p_path(p: &Value, k: &str) -> Result<PathBuf> {
    fsops::sanitize_ui_path(p_str(p, k)?)
}

/// Ajanın dosya değiştirdiği turlar (arayüzde "Değişiklikleri geri al").
fn checkpoints(core: &feride_core::Core, id: &str) -> Vec<Value> {
    core.sessions.checkpoints(id).into_iter().map(|(t, f)| json!({"turn": t, "files": f})).collect()
}

fn autostart_status(paths: &feride_core::paths::Paths) -> Value {
    use feride_core::autostart as a;
    let (at, after) = a::last_start(paths).unzip();
    json!({ "enabled": a::is_enabled(), "last_start": at, "after_logon": after.flatten(), "admin_mark": a::admin_mark(), "last_error": a::last_error() })
}

const SECRET_KEYS: &[&str] = &["provider_api_key", "hf_token", feride_core::telegram::TOKEN_KEY];

/// `conn`: isteğin geldiği bağlantı kapanınca iptal edilir (uzun bekleyen istekler o zaman biter).
pub async fn handle(st: &AppState, method: &str, p: Value, conn: &CancellationToken) -> Result<Value> {
    let core = &st.core;
    Ok(match method {
        // ------------------------------------------------------------ uygulama
        "app.info" => {
            let s = core.settings();
            let shell = feride_core::shell::Shell::detect(&core.paths, &s.agent.shell);
            let deps = core.deps.check(&s);
            let needs_setup = deps.iter().any(|d| d.required && !d.installed) || !core.deps.state().first_run_done;
            json!({
                "version": feride_core::VERSION,
                "display_version": feride_core::DISPLAY_VERSION,
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "data_dir": core.paths.data,
                "home": core.paths.home,
                "workspace": core.workspace(),
                "shell": shell.display_name(),
                "needs_setup": needs_setup,
                "desktop": st.desktop,
                "hidden": crate::window_hidden(),
                "memory_count": core.memory.as_ref().map(|m| m.count()).unwrap_or(0),
                "smart_app_control": feride_core::winsec::smart_app_control(),
                "sac_blocked": feride_core::winsec::engine_blocked(),
            })
        }
        "app.hotkey" => {
            let (key, taken) = crate::SUMMON_KEY.lock().map(|k| k.clone()).unwrap_or_default();
            json!({ "key": if key.is_empty() { None } else { Some(key) }, "taken": taken })
        }
        // İkinci kez açılan FerIDE sorar: pencere tepside gizliyse o gösterilir (`true`), değilse yeni pencere açılır.
        "app.show" => json!(crate::show_hidden_window()),
        "app.autostart" => tokio::task::spawn_blocking({
            let paths = core.paths.clone();
            move || autostart_status(&paths)
        })
        .await?,
        "app.autostart_set" => {
            let on = p["enabled"].as_bool().ok_or_else(|| anyhow!("'enabled' parametresi eksik"))?;
            let paths = core.paths.clone();
            tokio::task::spawn_blocking(move || feride_core::autostart::set(on).map(|_| autostart_status(&paths))).await??
        }
        // feride.exe'nin "yönetici olarak çalıştır" işaretini kaldırır (kullanıcı Ayarlar'da düğmeye bastı).
        "app.autostart_clear_admin" => {
            let paths = core.paths.clone();
            tokio::task::spawn_blocking(move || feride_core::autostart::clear_admin_mark().map(|_| autostart_status(&paths))).await??
        }
        "app.quit" => {
            st.quit.notify_waiters();
            st.quit.notify_one();
            json!(true)
        }
        "app.hardware" => {
            let s = core.settings();
            let server = feride_core::deps::find_llama_server(&core.paths, &s);
            serde_json::to_value(core.llama.hardware(server.as_deref(), p["fresh"].as_bool().unwrap_or(false)).await)?
        }
        "app.open_path" => {
            let path = p_str(&p, "path")?;
            let target = match path {
                "data" => core.paths.data.clone(),
                "logs" => core.paths.logs(),
                "skills" => core.paths.skills(),
                "models" => core.paths.models(),
                "browser" => {
                    // İki motorun da verisi: browser/webview (FerIDE'nin içindeki tarayıcı), browser/profile (ayrı pencere).
                    let d = core.paths.data.join("browser");
                    std::fs::create_dir_all(&d)?;
                    d
                }
                other => fsops::sanitize_ui_path(other)?,
            };
            open::that_detached(&target)?;
            json!(true)
        }
        "app.install_info" => {
            let info = crate::installer::running_info();
            json!({
                "installed": info.is_some(),
                "info": info,
                "exe_dir": feride_core::install::current_exe_dir(),
                "data_dir": core.paths.data,
            })
        }
        "app.data_size" => {
            let d = core.paths.data.clone();
            json!(tokio::task::spawn_blocking(move || feride_core::install::dir_size(&d)).await?)
        }
        "app.uninstall" => {
            if crate::installer::running_info().is_none() {
                bail!("Bu FerIDE kurulmadan (taşınabilir) çalışıyor; kaldırmak için klasörünü silmeniz yeterli.");
            }
            crate::installer::spawn_uninstaller(p["purge"].as_bool().unwrap_or(false))?;
            // Yanıt arayüze ulaşsın, sonra kapan: kaldırıcı bu sürecin bitmesini bekliyor.
            let quit = st.quit.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                quit.notify_waiters();
                quit.notify_one();
            });
            json!(true)
        }
        // ------------------------------------------------------------ güncelleme
        "update.status" => serde_json::to_value(core.updater.status())?,
        // "Şimdi denetle": otomatik güncelleme kapalıysa yalnızca denetler, hiçbir şey indirmez.
        "update.check" => {
            let c = Arc::clone(core);
            let mode = core.update_mode();
            tokio::spawn(async move { c.updater.run(mode).await });
            serde_json::to_value(core.updater.status())?
        }
        // "İndir ve kur" / "Yeniden dene": kullanıcının açık isteği.
        "update.install" => {
            let c = Arc::clone(core);
            tokio::spawn(async move { c.updater.run(feride_core::update::UpdateMode::Install).await });
            serde_json::to_value(core.updater.status())?
        }
        "update.restart" => {
            if core.updater.status().state != "ready" {
                bail!("Kurulup yeniden başlatmayı bekleyen bir güncelleme yok.");
            }
            // Yüklü model yeni sürümde yeniden yüklensin.
            let ms = core.llama.status();
            if matches!(ms.state.as_str(), "ready" | "starting") {
                if let Some(m) = ms.model_path.clone() {
                    core.deps.update_state(|s| s.resume_model = Some(m));
                }
            }
            if let Err(e) = core.updater.spawn_restart() {
                core.deps.update_state(|s| s.resume_model = None);
                return Err(e);
            }
            // Yanıt arayüze ulaşsın, sonra kapan: yeni sürüm bu sürecin bitmesini bekliyor.
            let quit = st.quit.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                quit.notify_waiters();
                quit.notify_one();
            });
            json!(true)
        }
        "app.open_security" => {
            feride_core::winsec::open_security_settings()?;
            json!(true)
        }
        "app.open_url" => {
            let u = p_str(&p, "url")?;
            if !(u.starts_with("https://") || u.starts_with("http://")) {
                bail!("yalnızca web adresleri açılabilir");
            }
            open::that_detached(u)?;
            json!(true)
        }

        // ------------------------------------------------------------ ayarlar
        "settings.get" => {
            let s = core.settings();
            let secrets: Vec<&str> = SECRET_KEYS.iter().copied().filter(|k| core.secrets.is_set(k)).collect();
            json!({"settings": s, "secrets_set": secrets})
        }
        "settings.set" => {
            let s = core.update_settings(&p["patch"])?;
            // Telegram açılıp kapandıysa bağlantı yeniden kurulur.
            if p["patch"].get("telegram").is_some() {
                feride_core::telegram::restart(core);
            }
            serde_json::to_value(s)?
        }
        "secrets.set" => {
            let key = p_str(&p, "key")?;
            if !SECRET_KEYS.contains(&key) {
                bail!("bilinmeyen sır anahtarı");
            }
            let value = p["value"].as_str().map(str::trim);
            if key == feride_core::telegram::TOKEN_KEY {
                // BotFather anahtarı: "123456789:AA…" biçiminde olmalı.
                if let Some(v) = value.filter(|v| !v.is_empty()) {
                    let ok = v.split_once(':').is_some_and(|(id, rest)| {
                        !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) && rest.len() >= 20 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                    });
                    if !ok {
                        bail!("Bu bir Telegram bot anahtarına benzemiyor. BotFather'ın verdiği, \"123456789:AA…\" biçimindeki anahtarın tamamını yapıştırın.");
                    }
                }
            }
            core.secrets.set(key, value)?;
            if key == feride_core::telegram::TOKEN_KEY {
                feride_core::telegram::restart(core);
            }
            json!(true)
        }

        // ------------------------------------------------------------ Telegram
        "telegram.status" => core.telegram.status_json(core),
        "telegram.pair" => {
            let (code, secs) = core.telegram.start_pairing(core)?;
            json!({"code": code, "expires_secs": secs})
        }
        "telegram.pair_cancel" => {
            core.telegram.cancel_pairing(core);
            json!(true)
        }
        "telegram.remove_user" => {
            let id = p["id"].as_i64().ok_or_else(|| anyhow!("'id' parametresi eksik"))?;
            core.telegram.remove_user(core, id)?;
            json!(true)
        }
        "telegram.test" => json!({"sent": feride_core::telegram::send_test(core).await?}),
        "telegram.reconnect" => {
            feride_core::telegram::restart(core);
            json!(true)
        }

        // ------------------------------------------------------------ zamanlanmış görevler
        "schedule.list" => feride_core::schedule::list_json(core),
        "schedule.save" => {
            let input: feride_core::schedule::ScheduleInput = serde_json::from_value(p["schedule"].clone())?;
            let s = core.schedules.upsert(input, feride_core::schedule::local_now()).map_err(|e| anyhow!(e))?;
            core.events.emit("schedule.changed", json!({}));
            serde_json::to_value(s)?
        }
        "schedule.delete" => {
            let ok = core.schedules.remove(p_str(&p, "id")?);
            core.events.emit("schedule.changed", json!({}));
            json!(ok)
        }
        "schedule.run" => json!({"session": feride_core::schedule::run_now(core, p_str(&p, "id")?)?}),
        // Düzenleme penceresindeki önizleme: zaman tanımının açıklaması ve sonraki üç çalışma.
        "schedule.preview" => feride_core::schedule::preview_json(serde_json::from_value(p["when"].clone())?),

        // ------------------------------------------------------------ kurulum
        "setup.status" => {
            let s = core.settings();
            json!({
                "deps": core.deps.check(&s),
                "state": core.deps.state(),
                "busy": core.deps.installing(),
                "smart_app_control": feride_core::winsec::smart_app_control(),
                "sac_blocked": feride_core::winsec::engine_blocked(),
                "sac_help": feride_core::winsec::SAC_HELP,
            })
        }
        "setup.install" => {
            let ids: Vec<String> = serde_json::from_value(p["ids"].clone()).unwrap_or_default();
            let force = p["force"].as_bool().unwrap_or(false);
            let c = Arc::clone(core);
            tokio::spawn(async move {
                let s = c.settings();
                let results = c.deps.install_selected(&s, &ids, force).await;
                c.events.emit("setup.finished", json!({"results": feride_core::deps::results_json(&results)}));
            });
            json!({"started": true})
        }
        "setup.skip" => {
            core.deps.update_state(|s| s.first_run_done = true);
            json!(true)
        }

        // ------------------------------------------------------------ dosyalar
        "fs.pick_folder" => {
            #[cfg(feature = "desktop")]
            {
                let picked = rfd::AsyncFileDialog::new().set_title("Çalışma klasörü seçin").pick_folder().await;
                json!(picked.map(|f| f.path().to_path_buf()))
            }
            #[cfg(not(feature = "desktop"))]
            {
                json!(null)
            }
        }
        "fs.pick_files" => {
            #[cfg(feature = "desktop")]
            {
                let picked = rfd::AsyncFileDialog::new().set_title("Dosya seçin").pick_files().await;
                json!(picked.map(|v| v.iter().map(|f| f.path().to_path_buf()).collect::<Vec<_>>()))
            }
            #[cfg(not(feature = "desktop"))]
            {
                json!(null)
            }
        }
        "fs.open_workspace" => serde_json::to_value(core.set_workspace(p_path(&p, "path")?)?)?,
        "fs.list" => serde_json::to_value(fsops::list_dir(&p_path(&p, "path")?)?)?,
        "fs.read" => serde_json::to_value(fsops::read_text(&p_path(&p, "path")?)?)?,
        "fs.read_base64" => {
            use base64::Engine;
            let path = p_path(&p, "path")?;
            let md = std::fs::metadata(&path)?;
            if md.len() > 25 << 20 {
                bail!("dosya çok büyük");
            }
            let b = std::fs::read(&path)?;
            let mime = mime_guess::from_path(&path).first_or_octet_stream().to_string();
            json!({"mime": mime, "data": base64::engine::general_purpose::STANDARD.encode(b)})
        }
        "fs.write" => {
            fsops::write_text(&p_path(&p, "path")?, p_str(&p, "text")?)?;
            json!(true)
        }
        "fs.create" => {
            fsops::create(&p_path(&p, "path")?, p["dir"].as_bool().unwrap_or(false))?;
            json!(true)
        }
        "fs.rename" => {
            fsops::rename(&p_path(&p, "from")?, &p_path(&p, "to")?)?;
            json!(true)
        }
        "fs.delete" => json!(fsops::trash(&p_path(&p, "path")?, &core.paths.trash())?),
        "fs.git_status" => {
            let root = match p["root"].as_str() {
                Some(r) if !r.is_empty() => fsops::sanitize_ui_path(r)?,
                _ => core.workspace(),
            };
            serde_json::to_value(fsops::git_status(&core.paths, &root).await)?
        }

        // ------------------------------------------------------------ modeller
        "models.list" => {
            let s = core.settings();
            let dirs = core.llama.model_dirs(&s);
            let models = tokio::task::spawn_blocking(move || feride_core::llama::scan_models(&dirs)).await?;
            let c = Arc::clone(core);
            let expert = tokio::task::spawn_blocking(move || c.expert_model()).await?;
            json!({
                "models": models, "selected": s.model.selected, "status": core.llama.status(), "dirs": core.llama.model_dirs(&s),
                "expert": expert, "expert_status": core.expert.status(),
            })
        }
        "models.status" => serde_json::to_value(core.llama.status())?,
        // Orkestratör + uzman: uzman modelin seçimi ve durumu.
        "expert.status" => {
            let c = Arc::clone(core);
            let model = tokio::task::spawn_blocking(move || c.expert_model()).await?;
            json!({"model": model, "status": core.expert.status()})
        }
        "expert.suggest" => {
            let c = Arc::clone(core);
            match tokio::task::spawn_blocking(move || c.orchestrator_suggestion()).await? {
                Some((o, e)) => json!({
                    "orchestrator": o, "orchestrator_name": feride_core::gguf::base_name(&o),
                    "expert": e, "expert_name": feride_core::gguf::base_name(&e),
                }),
                None => Value::Null,
            }
        }
        "expert.stop" => {
            core.expert.stop().await;
            json!(true)
        }
        "models.logs" => json!(core.llama.logs()),
        "models.plan" => {
            let s = core.settings();
            let req = start_request(&p, &s)?;
            let (plan, info, hw) = core.llama.preview_plan(&s, &req).await?;
            json!({"plan": plan, "info": info, "hardware": hw})
        }
        "models.start" => {
            let s = core.settings();
            let req = start_request(&p, &s)?;
            core.update_settings(&json!({"model": {"selected": req.model}}))?;
            let c = Arc::clone(core);
            tokio::spawn(async move {
                let s = c.settings();
                let _ = c.llama.start(&s, req).await;
            });
            json!({"started": true})
        }
        "models.stop" => {
            core.llama.stop().await;
            json!(true)
        }
        "models.delete" => {
            let path = p_path(&p, "path")?;
            let s = core.settings();
            if !core.llama.model_dirs(&s).iter().any(|d| feride_core::paths::is_within(d, &path)) {
                bail!("yalnızca model klasöründeki dosyalar silinebilir");
            }
            if core.llama.status().model_path.as_deref() == Some(path.as_path()) {
                core.llama.stop().await;
            }
            if core.expert.status().model_path.as_deref() == Some(path.as_path()) {
                core.expert.stop().await;
            }
            for part in feride_core::gguf::split_parts(&path) {
                let _ = std::fs::remove_file(part);
            }
            core.events.emit("models.changed", json!({}));
            json!(true)
        }
        "hub.search" => serde_json::to_value(core.hub.search(p_str(&p, "query")?, core.secrets.get("hf_token").as_deref()).await?)?,
        "hub.files" => serde_json::to_value(core.hub.files(p_str(&p, "repo")?, core.secrets.get("hf_token").as_deref()).await?)?,
        "hub.download" => {
            let parts: Vec<String> = serde_json::from_value(p["parts"].clone()).unwrap_or_default();
            let (id, existing) = core.hub.start_download(
                p_str(&p, "repo")?,
                p_str(&p, "file")?,
                parts,
                p["mmproj_for"].as_str().map(String::from),
                p["size"].as_u64(),
                core.secrets.get("hf_token"),
            )?;
            // existing: görsel adaptör bu bilgisayarda zaten vardı, yeniden indirilmedi.
            json!({"id": id, "existing": existing})
        }
        "hub.downloads" => serde_json::to_value(core.hub.list_downloads())?,
        "hub.cancel" => json!(core.hub.cancel(p_str(&p, "id")?)),

        // ------------------------------------------------------------ sohbet / ajan
        "chat.sessions" => {
            let running: Vec<String> = core.runs.lock().unwrap().keys().cloned().collect();
            json!({"sessions": core.sessions.list(), "running": running})
        }
        "chat.load" => {
            let id = p_str(&p, "id")?;
            // Parça parça: `last: n` son n kayıt, `before: k` k. kayıttan öncesi (verilmezse geçmişin tamamı).
            let before = p["before"].as_u64().map(|n| n as usize);
            let count = p["last"].as_u64().map_or(usize::MAX, |n| n as usize);
            let (c, sid) = (Arc::clone(core), id.to_string());
            let page = tokio::task::spawn_blocking(move || c.sessions.page(&sid, before, count)).await??;
            let meta = core.sessions.meta(id)?;
            json!({
                // İlk kullanıcı mesajının tur numarası (kontrol noktaları bununla eşleşir).
                "turn_base": (meta.turns as i64 - page.turns as i64 + page.turns_before as i64).max(0),
                "first": page.first,
                "meta": meta,
                "messages": page.messages,
                "todos": core.sessions.todos(id),
                "checkpoints": checkpoints(core, id),
                "running": core.runs.lock().unwrap().contains_key(id),
                // Sohbet sonradan açıldıysa (ör. görevi Claude Code başlattı) yanıt bekleyen onay kartları.
                "approvals": agent::pending_approvals(core, id),
            })
        }
        // Tur bitince ekrandaki sohbetin güncellenmesi gerekenleri (geçmiş yeniden gönderilmez).
        "chat.info" => {
            let id = p_str(&p, "id")?;
            json!({"meta": core.sessions.meta(id)?, "checkpoints": checkpoints(core, id)})
        }
        "chat.image" => {
            let (c, sid) = (Arc::clone(core), p_str(&p, "id")?.to_string());
            let (n, part) = (p["n"].as_u64().unwrap_or(0) as usize, p["part"].as_u64().unwrap_or(0) as usize);
            json!(tokio::task::spawn_blocking(move || c.sessions.image(&sid, n, part)).await??)
        }
        "chat.new" => {
            let ws = core.workspace();
            let s = core.settings();
            serde_json::to_value(core.sessions.create(Some(ws), s.model.selected.as_ref().map(|m| feride_core::gguf::base_name(m)))?)?
        }
        "chat.send" => {
            let text = p_str(&p, "text")?.to_string();
            if text.trim().is_empty() {
                bail!("boş mesaj");
            }
            let images: Vec<String> = serde_json::from_value(p["images"].clone()).unwrap_or_default();
            let voice = p["voice"].as_bool().unwrap_or(false);
            // Yeni oturumun çalışma klasörü (ör. Claude Code'un proje klasörü); verilmezse seçili çalışma alanı.
            let workspace = match p["workspace"].as_str().map(str::trim).filter(|w| !w.is_empty()) {
                Some(w) => {
                    let w = fsops::sanitize_ui_path(w)?;
                    if !w.is_dir() {
                        bail!("Klasör bulunamadı: {}", w.display());
                    }
                    Some(w)
                }
                None => None,
            };
            // Oturumu başlatan istemci (sohbet listesinde gösterilir): kısa, yalnızca harf/rakam/tire.
            let origin = p["origin"]
                .as_str()
                .map(str::trim)
                .filter(|o| !o.is_empty() && o.len() <= 40 && o.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
                .map(String::from);
            // Canlı sohbet: kullanıcı, yanıtını henüz duymadığı mesajını (tur `amend`) sürdürdü. Eski mesaj geri alınır; `text`
            // iki parçanın birleşimidir. O turda araç çalıştıysa mesaj gönderilmez (`busy`): söz ek talimat olur.
            let (mut amended, mut info) = (false, None);
            if let (Some(s), Some(t)) = (p["session"].as_str(), p["amend"].as_u64()) {
                match agent::withdraw(core, s, t as u32).await? {
                    agent::Withdraw::Busy => return Ok(json!({"session": s, "busy": true})),
                    agent::Withdraw::Kept => {}
                    agent::Withdraw::Gone(i) => (amended, info) = (true, i),
                }
            }
            let (sid, turn) = agent::start_with(
                core,
                agent::StartOptions {
                    session: p["session"].as_str().map(String::from),
                    text,
                    images,
                    voice,
                    aside: p["aside"].as_bool().unwrap_or(false),
                    typed: origin.is_none(),
                    workspace,
                    origin,
                    info,
                },
            )?;
            json!({"session": sid, "turn": turn, "amended": amended})
        }
        // Canlı sohbet: son söz (tur `turn`) Feride'ye söylenmemiş; sohbetten çıkar.
        "chat.withdraw" => {
            let turn = p["turn"].as_u64().ok_or_else(|| anyhow!("turn eksik"))? as u32;
            let id = p_str(&p, "session")?;
            let (gone, empty) = agent::take_back(core, id, turn).await?;
            if empty {
                forget_read(core, id);
            }
            json!({"gone": gone, "empty": empty})
        }
        // Kısa görev raporu (MCP köprüsü): `wait_secs` > 0 ise tur bitene, yeni bir onay isteği çıkana ya da süre
        // dolana kadar bekler. Dönüş: rapor, istemciye gidecek metin ve beklemenin neden bittiği.
        "chat.report" => {
            let id = p_str(&p, "session")?;
            let max_words = p["max_words"]
                .as_u64()
                .map(|n| n.clamp(20, 3000) as usize)
                .unwrap_or(agent::report::DEFAULT_MAX_WORDS);
            // Oturum yoksa beklemeden hata ver.
            if !feride_core::sessions::valid_id(id) || core.sessions.meta(id).is_err() {
                bail!("FerIDE'de böyle bir oturum yok: {id}");
            }
            let wait = p["wait_secs"].as_u64().unwrap_or(0).min(3600);
            let ended = agent::report::wait(core, id, Duration::from_secs(wait), conn).await;
            let report = agent::report::build(core, id, max_words)?;
            agent::report::mark_reported(core, &report);
            json!({"text": report.to_text(), "report": report, "ended": ended})
        }
        "chat.stop" => json!(agent::stop(core, p_str(&p, "session")?)),
        // Sesli komut "diğer işi durdur": verilen sohbet dışındaki görevler (ve ön ısıtmalar) durur.
        "chat.stop_others" => json!(agent::stop_others(core, p["session"].as_str().unwrap_or(""))),
        // Canlı sohbet kapandı: bekleyen görevler modeli hemen kullanabilir.
        "voice.released" => {
            core.flights.release_voice();
            json!(true)
        }
        "chat.prewarm" => {
            let c = Arc::clone(core);
            let sid = p["session"].as_str().map(String::from);
            // live: canlı sohbet şu an açık (model yüklenince ya da yazmaya başlayınca yapılan hazırlıkta değil).
            let live = p["live"].as_bool().unwrap_or(false);
            tokio::spawn(async move { agent::prewarm(&c, sid, live).await });
            json!(true)
        }
        "chat.approve" => {
            let answer = match p_str(&p, "answer")? {
                "allow" => ApprovalAnswer::Allow,
                "session" => ApprovalAnswer::AllowSession,
                _ => ApprovalAnswer::Deny(p["message"].as_str().map(String::from)),
            };
            let via = if p["via"].as_str() == Some("voice") { "ses" } else { "ekran" };
            json!(agent::answer_approval(core, p_str(&p, "session")?, p_str(&p, "id")?, answer, via))
        }
        // Görev sürerken ek talimat: ajan bir sonraki adımda görür.
        "chat.steer" => {
            let sid = p_str(&p, "session")?;
            let text = p_str(&p, "text")?.trim().to_string();
            if text.is_empty() {
                anyhow::bail!("Mesaj boş.");
            }
            // Görev listesi kilitliyken eklenir: biten görev listeden çıktıktan sonra kalanları toplar, mesaj kaybolmaz.
            let runs = core.runs.lock().unwrap();
            let run = runs.get(sid).ok_or_else(|| anyhow::anyhow!("Bu sohbette çalışan bir görev yok."))?;
            run.steer.lock().unwrap().push(agent::Steer { text, aside: p["aside"].as_bool().unwrap_or(false) });
            json!(true)
        }
        "chat.delete" => {
            let id = p_str(&p, "id")?;
            agent::stop(core, id);
            core.sessions.delete(id, &core.paths.trash())?;
            forget_read(core, id);
            json!(true)
        }
        "chat.rename" => serde_json::to_value(core.sessions.touch(p_str(&p, "id")?, |m| {
            m.title = feride_core::util::truncate_end(p["title"].as_str().unwrap_or("Sohbet"), 80)
        })?)?,
        "chat.pin" => serde_json::to_value(core.sessions.touch(p_str(&p, "id")?, |m| m.pinned = p["pinned"].as_bool().unwrap_or(false))?)?,
        "chat.export" => json!(core.sessions.export_markdown(p_str(&p, "id")?)?),
        "chat.revert" => {
            let id = p_str(&p, "id")?;
            if core.runs.lock().unwrap().contains_key(id) {
                bail!("Ajan çalışırken geri alınamaz; önce durdurun.");
            }
            let turn = p["turn"].as_u64().ok_or_else(|| anyhow!("turn eksik"))? as u32;
            json!(core.sessions.revert_from(id, turn)?)
        }

        // Araçsız tek soru (MCP aracı `feride_sor`): yerel modele doğrudan gider, isteğe bağlı dosyaları FerIDE okur.
        "llm.ask" => {
            let mut files = vec![];
            for f in p["files"].as_array().cloned().unwrap_or_default() {
                let Some(f) = f.as_str() else { bail!("'files' yalnızca dosya yollarından oluşmalı") };
                files.push(fsops::sanitize_ui_path(f)?);
            }
            let req = feride_core::ask::AskRequest {
                prompt: p_str(&p, "prompt")?.to_string(),
                system: p["system"].as_str().map(String::from),
                files,
                max_tokens: p["max_tokens"]
                    .as_u64()
                    .map(|n| n.min(feride_core::ask::MAX_TOKENS_LIMIT as u64) as u32)
                    .unwrap_or(feride_core::ask::DEFAULT_MAX_TOKENS),
                thinking: p["thinking"].as_bool().unwrap_or(false),
            };
            serde_json::to_value(feride_core::ask::ask(core, req, conn).await?)?
        }

        // ------------------------------------------------------------ MCP / skill / hafıza
        "mcp.list" => json!({"servers": core.mcp.statuses(), "tools": core.mcp.tools()}),
        "mcp.config_get" => serde_json::to_value(core.mcp.load_config())?,
        "mcp.config_set" => {
            let cfg: feride_core::mcp::McpConfig = serde_json::from_value(p["config"].clone())?;
            core.mcp.save_config(&cfg)?;
            core.mcp.stop_all();
            core.mcp.start_all();
            json!(true)
        }
        "mcp.restart" => {
            core.mcp.restart(p_str(&p, "name")?).await?;
            json!(true)
        }
        "mcp.toggle" => {
            let name = p_str(&p, "name")?;
            let mut cfg = core.mcp.load_config();
            let enabled = p["enabled"].as_bool().unwrap_or(true);
            cfg.servers.get_mut(name).ok_or_else(|| anyhow!("sunucu yok"))?.disabled = !enabled;
            core.mcp.save_config(&cfg)?;
            if enabled {
                let _ = core.mcp.restart(name).await;
            } else {
                core.mcp.stop(name);
            }
            json!(true)
        }
        "skills.list" => serde_json::to_value(core.skills())?,
        "skills.read" => {
            let name = p_str(&p, "name")?;
            let sk = core.skills().into_iter().find(|s| s.name == name).ok_or_else(|| anyhow!("skill yok"))?;
            json!(std::fs::read_to_string(sk.dir.join("SKILL.md"))?)
        }
        "skills.toggle" => {
            let name = p_str(&p, "name")?.to_string();
            let mut disabled = core.settings().disabled_skills;
            disabled.retain(|n| n != &name);
            if !p["enabled"].as_bool().unwrap_or(true) {
                disabled.push(name);
            }
            core.update_settings(&json!({"disabled_skills": disabled}))?;
            json!(true)
        }
        "memory.list" => json!(core.memory.as_ref().map(|m| m.list(500)).unwrap_or_default()),
        "memory.add" => json!(core.memory.as_ref().ok_or_else(|| anyhow!("hafıza yok"))?.add(
            p["kind"].as_str().unwrap_or("fact"),
            p_str(&p, "content")?,
            p["tags"].as_str().unwrap_or("")
        )?),
        "memory.delete" => {
            core.memory.as_ref().ok_or_else(|| anyhow!("hafıza yok"))?.delete(p["id"].as_i64().ok_or_else(|| anyhow!("id"))?)?;
            json!(true)
        }

        // ------------------------------------------------------------ terminal / süreçler
        "term.open" => {
            let cwd = match p["cwd"].as_str() {
                Some(c) if !c.is_empty() => fsops::sanitize_ui_path(c)?,
                _ => core.workspace(),
            };
            let s = core.settings();
            json!(core.terminals.open(&cwd, &s.agent.shell, p["cols"].as_u64().unwrap_or(100) as u16, p["rows"].as_u64().unwrap_or(30) as u16)?)
        }
        "term.write" => {
            core.terminals.write(p_str(&p, "id")?, p_str(&p, "data")?)?;
            json!(true)
        }
        "term.resize" => {
            core.terminals.resize(p_str(&p, "id")?, p["cols"].as_u64().unwrap_or(100) as u16, p["rows"].as_u64().unwrap_or(30) as u16)?;
            json!(true)
        }
        "term.close" => {
            core.terminals.close(p_str(&p, "id")?);
            json!(true)
        }
        "proc.list" => json!(core.background.list()),
        "proc.kill" => json!(core.background.kill(p_str(&p, "id")?)),

        // ------------------------------------------------------------ ses
        "voice.status" => {
            let mut v = serde_json::to_value(core.voice.status())?;
            if feride_core::speaker::AVAILABLE {
                v["speaker"] = serde_json::to_value(core.speaker.status())?;
            }
            v
        }
        "voice.warmup" => serde_json::to_value(core.voice.warmup().await?)?,
        "voice.transcribe" => {
            let quality = p["quality"].as_str().map(String::from).unwrap_or_else(|| core.settings().voice.stt_quality);
            let mime = p["mime"].as_str().unwrap_or("audio/webm");
            // speech (kullanıcının bitmiş sözü) | word (Feride konuşurken kısa söz: "dur", "sus") | early (duraklamada erken
            // çeviri) | check (konuşma sürerken ara denetim) | wake ("Hey Feride" denetimi)
            let purpose = feride_core::voice::Purpose::parse(p["purpose"].as_str().unwrap_or_default());
            // GPU, model sunucusuyla meşgul olduğu için gecikirse işlemci motoru ayrı görevde hazırlanır.
            let (c, q) = (Arc::clone(core), quality.clone());
            let start_cpu = move || {
                let (c, q) = (Arc::clone(&c), q.clone());
                tokio::spawn(async move { c.voice.start_cpu(purpose, &q).await });
            };
            let audio = p_str(&p, "audio")?;
            let vad = p["vad"].as_bool().unwrap_or(true);
            let busy = core.flights.reading_long();
            // Canlı sohbet (`purpose` verir) sürekli dinler: oyundaki ya da videodaki konuşma kullanıcının sözü değildir. Mikrofon
            // düğmesiyle yazdırılan ve Telegram'dan gelen kayıtlarda böyle bir eleme yok.
            let live = p["purpose"].is_string();
            let ask = feride_core::voice::Ask { mime, vad, quality: &quality, purpose };
            let text = async {
                let mut t = core.voice.transcribe_with(audio, ask, busy, &start_cpu).await?;
                if live {
                    // `check`: gerçekten Türkçe konuşma mı diye de bakılır. `doubt`: kuşkulu olan ne olsun (bkz. live.js DOUBT)?
                    if p["check"] == true {
                        core.voice.check_language(audio, &mut t).await;
                    } else {
                        t.turkish = None;
                    }
                    let doubt = feride_core::voice::Doubt::parse(p["doubt"].as_str().unwrap_or_default());
                    if feride_core::voice::not_the_user(&t, doubt) {
                        tracing::info!("ortamdaki konuşma atlandı ({} karakter, Türkçe olasılığı {:?})", t.text.chars().count(), t.turkish);
                        t.ambient = Some(std::mem::take(&mut t.text));
                    }
                }
                anyhow::Ok(t)
            };
            // `info`: metnin yanında hangi motorla çevrildiği ve (kullanıcı sesini tanıttıysa) sözü kimin söylediği de döner.
            if p["info"] == true {
                let who = async {
                    use feride_core::voice::Purpose;
                    // Ara denetimde ve "dur" aranırken kimin söylediği önemsizdir; sırada bekleyen sözde ise zaten bilinir.
                    let skip = p["who"] == false || matches!(purpose, Purpose::Check | Purpose::Word);
                    if skip { None } else { who_speaks(core, audio).await }
                };
                let (text, who) = tokio::join!(text, who);
                serde_json::to_value(feride_core::voice::Transcript { who, ..text? })?
            } else {
                json!(text.await?.text)
            }
        }
        // Süren sözün son parçasını kim söylüyor (canlı sohbet, konuşma bitmeden)?
        "voice.who" => json!({"who": who_speaks(core, p_str(&p, "audio")?).await}),
        // Kullanıcının okuduğu metinden sesinin izi çıkarılır; kayıt saklanmaz.
        "voice.enroll" => {
            let wav = b64(p_str(&p, "audio")?)?;
            let c = Arc::clone(core);
            tokio::task::spawn_blocking(move || c.speaker.enroll(&wav)).await??;
            json!(true)
        }
        "voice.forget" => {
            core.speaker.forget()?;
            json!(true)
        }
        "voice.speak" => {
            let s = core.settings();
            let text = p_str(&p, "text")?;
            if p["keep"] == true {
                json!(core.voice.speak_kept(text, &s.voice.voice, s.voice.speed).await?)
            } else {
                json!(core.voice.speak(text, &s.voice.voice, s.voice.speed).await?)
            }
        }

        // ------------------------------------------------------------ tarayıcı
        "browser.status" => serde_json::to_value(core.browser.status())?,
        "browser.detect" => serde_json::to_value(feride_core::browser::detect_all())?,
        "browser.start" => {
            core.browser.tab(&core.settings().browser).await.map_err(|e| anyhow!(e))?;
            serde_json::to_value(core.browser.status())?
        }
        "browser.close" => {
            core.browser.close().await;
            json!(true)
        }
        "browser.open" => {
            core.browser.user_open(&core.settings().browser, p_str(&p, "url")?).await.map_err(|e| anyhow!(e))?;
            json!(true)
        }
        "browser.nav" => {
            core.browser.user_nav(&core.settings().browser, p_str(&p, "action")?).await.map_err(|e| anyhow!(e))?;
            json!(true)
        }
        "browser.view" => {
            core.browser.set_view(p["on"].as_bool().unwrap_or(false)).await;
            json!(true)
        }
        "browser.input" => {
            core.browser.user_input(&p).await.map_err(|e| anyhow!(e))?;
            json!(true)
        }
        "browser.control" => {
            core.browser.set_user_control(p["user"].as_bool().unwrap_or(false));
            json!(true)
        }
        "browser.switch" => {
            core.browser.user_switch(&core.settings().browser, p_str(&p, "id")?).await.map_err(|e| anyhow!(e))?;
            json!(true)
        }
        "browser.close_tab" => {
            core.browser.close_tab(p_str(&p, "id")?).await.map_err(|e| anyhow!(e))?;
            json!(true)
        }
        "browser.front" => {
            core.browser.front(&core.settings().browser).await.map_err(|e| anyhow!(e))?;
            json!(true)
        }
        "browser.login" => {
            core.browser.open_login(&core.settings().browser, p["url"].as_str().unwrap_or("")).await.map_err(|e| anyhow!(e))?;
            json!(true)
        }
        "browser.login_done" => json!(core.browser.finish_login().await),
        // Tarayıcı panelinin pencere içindeki yeri (gömülü tarayıcı oraya yerleşir); `hidden`: panel görünmüyor.
        "browser.layout" => {
            let rect = if p["hidden"].as_bool().unwrap_or(false) {
                None
            } else {
                serde_json::from_value::<feride_core::browser::embedded::Rect>(p.clone()).ok()
            };
            core.browser.set_layout(rect);
            json!(true)
        }

        other => bail!("bilinmeyen yöntem: {other}"),
    })
}

fn b64(s: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    Ok(base64::engine::general_purpose::STANDARD.decode(s)?)
}

/// Kayıttaki sözü kim söyledi (bkz. `speaker`)? "Yalnızca beni dinle" kapalıysa ya da ses tanıtılmadıysa `None`.
async fn who_speaks(core: &Arc<feride_core::Core>, audio: &str) -> Option<feride_core::speaker::Who> {
    if !feride_core::speaker::AVAILABLE || !core.settings().voice.only_me || !core.speaker.enrolled() {
        return None;
    }
    let (c, wav) = (Arc::clone(core), b64(audio));
    let who = tokio::task::spawn_blocking(move || c.speaker.who(&wav.ok()?)).await.ok().flatten();
    // Bakılamadıysa belirsizdir: söz geçer ama izin sayılmaz.
    who.or(Some(feride_core::speaker::Who::Unsure))
}

/// Silinen sohbetin modelde saklı okunmuş hali de silinir (yuva meşgulse beklenir; kullanıcı beklemez).
fn forget_read(core: &feride_core::Core, id: &str) {
    let (keeper, root, id) = (core.llama.keeper(), feride_core::kv::root(&core.paths), id.to_string());
    tokio::spawn(async move {
        if let Some(k) = keeper {
            k.forget(&id).await;
        }
        feride_core::kv::forget(&root, &id);
    });
}

fn start_request(p: &Value, s: &feride_core::config::Settings) -> Result<StartRequest> {
    let model = match p["model"].as_str() {
        Some(m) => fsops::sanitize_ui_path(m)?,
        None => s.model.selected.clone().ok_or_else(|| anyhow!("model seçilmedi"))?,
    };
    let mode: ComputeMode = match p.get("mode").filter(|m| !m.is_null()) {
        Some(m) => serde_json::from_value(m.clone())?,
        None => s.model.compute_mode,
    };
    let ctx = p["ctx"].as_u64().map(|c| c as u32).unwrap_or(s.model.context);
    Ok(StartRequest { model, mode, ctx, auto_base: None })
}
