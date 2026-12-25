//! OpenAI uyumlu (llama-server, Ollama, LM Studio, vLLM, bulut) akışlı istemci.
//!
//! Yanıt SSE ile alınır. Araç çağrıları hem standart `tool_calls` alanından hem de
//! bazı modellerin metne yazdığı `<tool_call>` bloklarından (Qwen/Hermes JSON veya
//! `<function=..><parameter=..>` biçimi) ayrıştırılır.

use futures::StreamExt;
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

pub use crate::config::ThinkingLevel;
pub use crate::kv::Cache;
use crate::kv::{Keeper, Ready, Seat, Want};

#[derive(Clone, Debug, Serialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub raw_arguments: String,
}

impl ToolCall {
    /// Argümanları çözer; bozuksa `None`.
    pub fn arguments(&self) -> Option<Value> {
        let raw = self.raw_arguments.trim();
        if raw.is_empty() {
            return Some(json!({}));
        }
        match serde_json::from_str::<Value>(raw) {
            Ok(v @ Value::Object(_)) => Some(v),
            Ok(Value::String(s)) => serde_json::from_str::<Value>(&s).ok().filter(|v| v.is_object()),
            _ => repair_json(raw),
        }
    }

    /// Onarmadan çözer: yalnızca kendiliğinden geçerli bir JSON nesnesi kabul edilir (yarıda kesilen yanıtta onarılmış
    /// argüman, eksik bir dosya içeriği olabilir).
    pub fn arguments_strict(&self) -> Option<Value> {
        let raw = self.raw_arguments.trim();
        match serde_json::from_str::<Value>(raw) {
            Ok(v @ Value::Object(_)) => Some(v),
            Ok(Value::String(s)) => serde_json::from_str::<Value>(&s).ok().filter(|v| v.is_object()),
            _ => None,
        }
    }

    pub fn to_payload(&self) -> Value {
        // Geçersiz JSON'u sunucuya geri göndermek llama-server'da 500 hatası doğurur.
        let args = match self.arguments() {
            Some(v) => v.to_string(),
            None => "{}".into(),
        };
        json!({"id": self.id, "type": "function", "function": {"name": self.name, "arguments": args}})
    }
}

/// Modelin ürettiği hafif bozuk JSON'u onarmayı dener (sondaki virgül, eksik kapanış).
fn repair_json(raw: &str) -> Option<Value> {
    let mut s = raw.trim().trim_end_matches(',').to_string();
    let opens = s.matches('{').count() as i64 - s.matches('}').count() as i64;
    for _ in 0..opens.max(0) {
        s.push('}');
    }
    serde_json::from_str::<Value>(&s).ok().filter(|v| v.is_object())
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Turn {
    pub content: String,
    pub reasoning: String,
    pub tool_calls: Vec<ToolCall>,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    /// Üretim hızı (çıktı token/sn). llama-server'da sunucunun ölçtüğü değer,
    /// diğer uç noktalarda ilk token ile akış sonu arasındaki süreden hesaplanır.
    pub tokens_per_second: Option<f64>,
    /// İstem işleme hızı (girdi token/sn); yalnızca llama-server bildirir.
    pub prompt_per_second: Option<f64>,
    /// Önbellekten (KV cache) gelen, yeniden işlenmeyen girdi tokenları.
    pub cached_tokens: Option<u64>,
    /// Çıktı üretiminin süresi (sn).
    pub gen_seconds: f64,
    pub finish_reason: Option<String>,
}

#[derive(Debug)]
pub enum LlmError {
    Cancelled,
    Http { status: u16, message: String },
    /// İstem modelin bağlamına sığmadı. llama-server istemin gerçek uzunluğunu ve bağlam boyunu da bildirir.
    ContextOverflow { message: String, n_prompt: Option<i64>, n_ctx: Option<i64> },
    Other(String),
}

impl std::fmt::Display for LlmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LlmError::Cancelled => write!(f, "İptal edildi"),
            LlmError::Http { message, .. } | LlmError::ContextOverflow { message, .. } => write!(f, "{message}"),
            LlmError::Other(m) => write!(f, "{m}"),
        }
    }
}

/// Sunucu "istem bağlama sığmıyor" dediyse ayrı hata (ajan döngüsü bağlamı sıkıştırıp yeniden dener).
fn context_overflow(status: u16, body: &str) -> Option<LlmError> {
    let lower = body.to_lowercase();
    let hit = matches!(status, 400 | 413 | 500)
        && (lower.contains("exceed_context_size")
            || lower.contains("maximum context length")
            || (lower.contains("context") && (lower.contains("exceed") || lower.contains("too long") || lower.contains("n_ctx"))));
    if !hit {
        return None;
    }
    let j: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let e = &j["error"];
    Some(LlmError::ContextOverflow {
        message: describe_http_error(status, body),
        n_prompt: e["n_prompt_tokens"].as_i64(),
        n_ctx: e["n_ctx"].as_i64(),
    })
}
impl std::error::Error for LlmError {}

pub enum Delta<'a> {
    Content(&'a str),
    Reasoning(&'a str),
    Status(String),
    /// Uzun istemin işlenme ilerlemesi (llama-server `return_progress`): durum metni, yüzde ve kalan süre (sn; bilinmiyorsa 0).
    Progress { text: String, pct: i64, eta: u64 },
}

/// llama-server'ın istem işleme ilerlemesini (`return_progress`) arayüz bildirimine çevirir: yalnızca uzun istemlerde ve
/// en çok 2 sn'de bir.
#[derive(Default)]
pub struct Progress {
    last: Option<Instant>,
    /// Sunucunun şimdiye kadar okuduğu token (önbellekten gelenler dahil), istemin tamamı ve önbellekten gelen kısım.
    pub read: u64,
    pub total: u64,
    pub cached: u64,
}

impl Progress {
    pub fn read(&mut self, chunk: &Value) -> Option<Delta<'static>> {
        let p = chunk.get("prompt_progress").filter(|p| p.is_object())?;
        let num = |k: &str| p[k].as_u64().unwrap_or(0);
        (self.read, self.total, self.cached) = (num("processed"), num("total"), num("cache"));
        let cache = p["cache"].as_i64().unwrap_or(0);
        let total = p["total"].as_i64().unwrap_or(0) - cache;
        let done = self.read as i64 - cache;
        if total < 4096 || done >= total || self.last.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return None;
        }
        self.last = Some(Instant::now());
        let secs = p["time_ms"].as_f64().unwrap_or(0.0) / 1000.0;
        let eta = if done > 0 && secs > 1.0 { ((total - done) as f64 * secs / done as f64) as u64 } else { 0 };
        let pct = done.max(0) * 100 / total;
        Some(Delta::Progress {
            text: format!(
                "İstem işleniyor: {} / {} token (%{pct}){}",
                fmt_k(done.max(0)),
                fmt_k(total),
                if eta >= 5 { format!(", ~{} kaldı", fmt_secs(eta)) } else { String::new() }
            ),
            pct,
            eta,
        })
    }
}

#[derive(Clone)]
pub struct LlmClient {
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    /// Yerel modelin düşünme yetenekleri (sohbet şablonundan; bkz. `ThinkingCaps`).
    pub caps: ThinkingCaps,
    /// Yerel sunucunun okuduğu sohbetleri saklayan bekçi (bkz. `kv`); uzak sağlayıcıda yok.
    keeper: Option<Arc<Keeper>>,
    http: reqwest::Client,
}

/// Yerel modelin sohbet şablonuna göre düşünme yetenekleri.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct ThinkingCaps {
    /// Şablonun kabul ettiği `reasoning_effort` değerleri (boş: şablon seviye almaz).
    pub efforts: Vec<String>,
    /// Şablon llama.cpp'nin tanıdığı düşünme etiketlerini kullanıyor (`<think>`, Gemma `<|channel>` …): sunucu düşünme
    /// bütçesini uygulayabilir. O zaman düşünme hep "açık" gönderilir, derinlik yalnızca bütçeyle ayarlanır (0 =
    /// düşünmeden). Böylece istem öneki seviye değişse de aynı kalır ve sunucu önbelleği korunur (Gemma'da düşünme
    /// anahtarı istemin en başını değiştirir).
    pub budget: bool,
    /// Şablon eski yanıtların düşünme bölümünü isteğe bağlı tutar (`preserve_thinking`; Qwen 3.6+). Hep tutması istenir:
    /// yoksa her yeni kullanıcı mesajında önceki adımların yazımı değişir ve yerel model o adımları baştan okur.
    #[serde(default)]
    pub preserve: bool,
}

/// İstek başına düşünme ayarı. `level` sohbet şablonuna gider (Qwen 3.8'de sistem isteminin başına bir talimat ekler):
/// oturum boyunca sabit kalmalı, yoksa yerel sunucu tüm sohbeti yeniden işler. `budget` yalnızca bu isteği etkiler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thinking {
    pub level: ThinkingLevel,
    /// Düşünme bütçesi (token): 0 = düşünmeden, -1 = sınırsız.
    pub budget: i32,
}

impl Thinking {
    /// Ayarlardaki seviye ve bütçe.
    pub fn from_settings(a: &crate::config::AgentSettings) -> Self {
        Self { level: a.level(), budget: a.budget() }
    }
    /// Aynı şablon seviyesiyle, düşünmeden (özetleme gibi iç işler; önbellek ortak kalır).
    pub fn quiet(self) -> Self {
        Self { budget: 0, ..self }
    }
    pub fn none() -> Self {
        Self { level: ThinkingLevel::Minimal, budget: 0 }
    }
    pub fn thinks(&self) -> bool {
        self.budget != 0
    }
}

/// Düşünme bütçesi dolunca düşüncenin sonuna eklenir: model düşünceyi yarıda bırakıp yanıtın içinde sürdürmesin
/// (ölçülen: Gemma 4'te kesilen İngilizce düşünce yoksa yanıta taşıyordu).
const BUDGET_MESSAGE: &str = "\n\nDüşünme süresi doldu; şimdi yanıtı doğrudan yazıyorum.\n";

/// Seviyenin şablonun kabul ettiği en yakın `reasoning_effort` karşılığı. Eşitlikte düşük seviyeler aşağı, yüksekler
/// yukarı yuvarlanır (Qwen 3.8: En az/Düşük → low, Orta → medium, Yüksek ve üstü → xhigh).
pub fn effort_for(efforts: &[String], level: ThinkingLevel) -> Option<String> {
    let rank = |s: &str| ThinkingLevel::ALL.iter().position(|l| l.as_str() == s).map(|i| i as i32);
    let want = rank(level.as_str())?;
    let up = level >= ThinkingLevel::High;
    efforts
        .iter()
        .filter_map(|e| rank(e).map(|r| (e, r)))
        .min_by_key(|(_, r)| ((r - want).abs(), if up { -r } else { *r }))
        .map(|(e, _)| e.clone())
}

pub struct CompleteOptions<'a> {
    pub tools: &'a [Value],
    pub temperature: f32,
    pub max_tokens: u32,
    pub thinking: Thinking,
    /// Tekrara karşı örnekleme: 0 yok, 1 hafif, 2 güçlü. Model aynı şeyi tekrar tekrar yazıp takıldıktan sonraki
    /// yeniden denemede kullanılır (`degenerate_tail`).
    pub anti_repeat: u8,
    /// Yerel sunucuda sohbetin okunmuş durumunun saklanması (bkz. `kv`).
    pub cache: Cache<'a>,
}

impl LlmClient {
    pub fn new(base_url: &str, model: &str, api_key: Option<String>) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .expect("http istemcisi");
        Self { base_url: base_url.trim_end_matches('/').to_string(), model: model.to_string(), api_key, caps: ThinkingCaps::default(), keeper: None, http }
    }

    pub fn with_caps(mut self, caps: ThinkingCaps) -> Self {
        self.caps = caps;
        self
    }

    pub fn with_keeper(mut self, keeper: Option<Arc<Keeper>>) -> Self {
        self.keeper = keeper;
        self
    }

    /// Bu istek gönderilse ne kadarı baştan okunmayacak? Bekçi yoksa (uzak sağlayıcı, desteklemeyen sunucu) `None`.
    pub fn prepared(&self, messages: &[Value], tools: &[Value], thinking: Thinking, cache: Cache<'_>) -> Option<Ready> {
        let k = self.keeper.as_ref()?;
        let mut body = json!({});
        self.thinking_fields(thinking, &mut body);
        let want = Want { cache, messages, tools, kwargs: &body["chat_template_kwargs"] };
        Some(k.prepared(&want))
    }

    /// Az önce kesilen bir istek (ön hazırlık) yerel sunucudan kalkana kadar kısa süre bekler (bkz. `Keeper::settle`).
    pub async fn settle(&self) {
        if let Some(k) = &self.keeper {
            k.settle().await;
        }
    }

    /// Yerel sunucunun ölçülen okuma hızı (token/sn; henüz ölçülmediyse `Some(None)`). Yuvası izlenmeyen (uzak) sağlayıcıda
    /// `None`.
    pub fn read_speed(&self) -> Option<Option<f64>> {
        Some(self.keeper.as_ref()?.speed())
    }

    /// Yerel sunucuya giden düşünme alanları (`complete_once` istek gövdesine ekler).
    fn thinking_fields(&self, t: Thinking, body: &mut Value) {
        let mut kw = json!({ "enable_thinking": if self.caps.budget { true } else { t.thinks() } });
        if let Some(e) = effort_for(&self.caps.efforts, t.level) {
            kw["reasoning_effort"] = json!(e);
        }
        if self.caps.preserve {
            kw["preserve_thinking"] = json!(true);
        }
        body["chat_template_kwargs"] = kw;
        if t.budget >= 0 && (self.caps.budget || t.budget > 0) {
            body["thinking_budget_tokens"] = json!(t.budget);
        }
        if t.budget > 0 {
            body["reasoning_budget_message"] = json!(BUDGET_MESSAGE);
        }
    }

    /// Bir tur tamamlama. Yerel sunucuda önce bu sohbetin okunmuş durumu hazırlanır (bkz. `kv`).
    pub async fn complete(
        &self,
        messages: &[Value],
        opts: &CompleteOptions<'_>,
        cancel: &CancellationToken,
        on_delta: &mut (dyn FnMut(Delta) + Send),
    ) -> Result<Turn, LlmError> {
        let Some(keeper) = &self.keeper else { return self.attempts(messages, opts, &mut None, cancel, on_delta).await };
        let mut body = json!({});
        self.thinking_fields(opts.thinking, &mut body);
        let want = Want { cache: opts.cache, messages, tools: opts.tools, kwargs: &body["chat_template_kwargs"] };
        let mut seat = Some(keeper.enter(&want, cancel, on_delta).await?);
        let res = self.attempts(messages, opts, &mut seat, cancel, on_delta).await;
        if let Some(s) = seat {
            s.finish(&res);
        }
        res
    }

    /// Geçici hatalarda (503 model yükleniyor, 5xx, 429) yeniden dener.
    async fn attempts(
        &self,
        messages: &[Value],
        opts: &CompleteOptions<'_>,
        seat: &mut Option<Seat>,
        cancel: &CancellationToken,
        on_delta: &mut (dyn FnMut(Delta) + Send),
    ) -> Result<Turn, LlmError> {
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            match self.complete_once(messages, opts, seat, cancel, on_delta).await {
                Ok(t) => return Ok(t),
                Err(LlmError::Http { status, message }) => {
                    let transient = matches!(status, 500 | 502 | 503 | 504 | 429);
                    let max = if status == 503 { 40 } else { 5 };
                    if !transient || attempt >= max {
                        return Err(LlmError::Http { status, message });
                    }
                    let wait = if status == 503 { 3 } else { attempt as u64 };
                    on_delta(Delta::Status(if status == 503 {
                        format!("Model belleğe yükleniyor ({attempt}/{max})…")
                    } else {
                        format!("Sunucu geçici hata verdi (HTTP {status}), {wait} sn sonra yeniden deneniyor…")
                    }));
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
                        _ = cancel.cancelled() => return Err(LlmError::Cancelled),
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    async fn complete_once(
        &self,
        messages: &[Value],
        opts: &CompleteOptions<'_>,
        seat: &mut Option<Seat>,
        cancel: &CancellationToken,
        on_delta: &mut (dyn FnMut(Delta) + Send),
    ) -> Result<Turn, LlmError> {
        let mut body = json!({
            "model": self.model,
            "messages": messages,
            "stream": true,
            "stream_options": {"include_usage": true},
            "max_tokens": opts.max_tokens,
            "temperature": opts.temperature,
        });
        if opts.anti_repeat > 0 {
            // Qwen ve benzerlerinin önerisi: sonsuz tekrara karşı presence_penalty ve biraz daha yüksek sıcaklık.
            // Güçlü düzeyde llama-server'ın DRY örnekleyicisi de açılır (aynı diziyi sürdürmeyi cezalandırır).
            let strong = opts.anti_repeat > 1;
            body["temperature"] = json!(opts.temperature.max(if strong { 0.9 } else { 0.7 }));
            body["presence_penalty"] = json!(if strong { 1.5 } else { 0.8 });
            if self.is_local() {
                body["repeat_penalty"] = json!(if strong { 1.1 } else { 1.05 });
                if strong {
                    body["frequency_penalty"] = json!(0.5);
                    body["dry_multiplier"] = json!(0.8);
                    body["dry_base"] = json!(1.75);
                    body["dry_allowed_length"] = json!(2);
                }
            }
        }
        if self.is_local() {
            body["cache_prompt"] = json!(true);
            self.thinking_fields(opts.thinking, &mut body);
            // Uzun istem işlenirken llama-server ilerleme bildirsin: hem arayüzde gösterilir hem de bağlantı canlı kalır.
            body["return_progress"] = json!(true);
        }
        if !opts.tools.is_empty() {
            body["tools"] = Value::Array(opts.tools.to_vec());
        }
        let mut req = self.http.post(format!("{}/chat/completions", self.base_url)).json(&body);
        if let Some(k) = &self.api_key {
            req = req.bearer_auth(k);
        }
        let resp = tokio::select! {
            r = req.send() => r,
            _ = cancel.cancelled() => return Err(LlmError::Cancelled),
        }
        .map_err(|e| {
            LlmError::Other(format!(
                "Model sunucusuna ulaşılamadı ({}). Modelin çalıştığından emin olun. Ayrıntı: {e}",
                self.base_url
            ))
        })?;
        let status = resp.status().as_u16();
        if status != 200 {
            let text = resp.text().await.unwrap_or_default();
            if let Some(e) = context_overflow(status, &text) {
                return Err(e);
            }
            return Err(LlmError::Http { status, message: describe_http_error(status, &text) });
        }

        let mut stream = resp.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        let mut content = String::new();
        let mut reasoning = String::new();
        let mut calls: Vec<ToolCall> = Vec::new();
        let mut call_index: Vec<i64> = Vec::new();
        let mut turn = Turn::default();
        let mut last_flush = Instant::now();
        let mut pending_c = String::new();
        let mut pending_r = String::new();
        let mut first_token: Option<Instant> = None;
        let mut predicted_ms: Option<f64> = None;
        let mut got_chunk = false;
        let mut progress = Progress::default();
        // Tekrar denetimi: metin her ~256 bayt büyüdüğünde sonu incelenir.
        let (mut checked_c, mut checked_r) = (0usize, 0usize);

        'outer: loop {
            // İlk parça gelene kadar sunucu istemi işliyor: yerel modelde uzun bir geçmişin yeniden işlenmesi (ör. bağlam
            // büyütüldükten sonra) yavaş donanımda dakikalar sürebilir. Sunucu ilerleme bildiriyorsa parçalar zaten gelir.
            let wait = if got_chunk || !self.is_local() { 300 } else { 3600 };
            let chunk = tokio::select! {
                c = tokio::time::timeout(Duration::from_secs(wait), stream.next()) => c,
                _ = cancel.cancelled() => return Err(LlmError::Cancelled),
            };
            got_chunk = true;
            let chunk = match chunk {
                Err(_) => return Err(LlmError::Other(format!("Model {} dakikadır yanıt üretmiyor; bağlantı kesildi.", wait / 60))),
                Ok(None) => break,
                Ok(Some(Err(e))) => return Err(LlmError::Other(format!("Akış kesildi: {e}"))),
                Ok(Some(Ok(b))) => b,
            };
            buf.extend_from_slice(&chunk);
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&line);
                let line = line.trim();
                let Some(data) = line.strip_prefix("data:") else { continue };
                let data = data.trim();
                if data == "[DONE]" {
                    break 'outer;
                }
                let Ok(j) = serde_json::from_str::<Value>(data) else { continue };
                if let Some(d) = progress.read(&j) {
                    on_delta(d);
                }
                if let Some(s) = seat.as_mut() {
                    s.saw(&progress, first_token.is_some());
                }
                if let Some(u) = j.get("usage").filter(|u| u.is_object()) {
                    turn.prompt_tokens = u["prompt_tokens"].as_u64().or(turn.prompt_tokens);
                    turn.completion_tokens = u["completion_tokens"].as_u64().or(turn.completion_tokens);
                    turn.cached_tokens = u["prompt_tokens_details"]["cached_tokens"].as_u64().or(turn.cached_tokens);
                }
                if let Some(t) = j.get("timings").filter(|t| t.is_object()) {
                    turn.tokens_per_second = t["predicted_per_second"].as_f64().or(turn.tokens_per_second);
                    turn.prompt_per_second = t["prompt_per_second"].as_f64().or(turn.prompt_per_second);
                    predicted_ms = t["predicted_ms"].as_f64().or(predicted_ms);
                    if let Some(c) = t["cache_n"].as_u64() {
                        turn.cached_tokens = Some(c);
                    }
                    if turn.completion_tokens.is_none() {
                        turn.completion_tokens = t["predicted_n"].as_u64();
                    }
                    if turn.prompt_tokens.is_none() {
                        if let Some(n) = t["prompt_n"].as_u64() {
                            turn.prompt_tokens = Some(n + t["cache_n"].as_u64().unwrap_or(0));
                        }
                    }
                }
                let Some(choice) = j["choices"].get(0) else { continue };
                if let Some(fr) = choice["finish_reason"].as_str() {
                    turn.finish_reason = Some(fr.to_string());
                }
                let delta = &choice["delta"];
                if first_token.is_none()
                    && ["content", "reasoning_content", "reasoning", "tool_calls"]
                        .iter()
                        .any(|k| delta[k].as_str().is_some_and(|s| !s.is_empty()) || delta[k].is_array())
                {
                    first_token = Some(Instant::now());
                }
                let r = delta["reasoning_content"].as_str().or(delta["reasoning"].as_str());
                if let Some(r) = r.filter(|r| !r.is_empty()) {
                    reasoning.push_str(r);
                    pending_r.push_str(r);
                }
                if let Some(c) = delta["content"].as_str().filter(|c| !c.is_empty()) {
                    content.push_str(c);
                    pending_c.push_str(c);
                }
                if let Some(tcs) = delta["tool_calls"].as_array() {
                    for tc in tcs {
                        let idx = tc["index"].as_i64().unwrap_or(calls.len() as i64);
                        let f = &tc["function"];
                        if let Some(pos) = call_index.iter().position(|&i| i == idx) {
                            if let Some(a) = f["arguments"].as_str() {
                                calls[pos].raw_arguments.push_str(a);
                            }
                            if let Some(n) = f["name"].as_str().filter(|n| !n.is_empty()) {
                                if calls[pos].name.is_empty() {
                                    calls[pos].name = n.to_string();
                                }
                            }
                        } else {
                            call_index.push(idx);
                            calls.push(ToolCall {
                                id: tc["id"].as_str().map(String::from).unwrap_or_else(new_call_id),
                                name: f["name"].as_str().unwrap_or("").to_string(),
                                raw_arguments: f["arguments"].as_str().unwrap_or("").to_string(),
                            });
                        }
                    }
                }
            }
            // Model takıldı mı (ör. "//////…" ya da aynı cümle tekrar tekrar)? Akışı kes: bağlantı kapanınca sunucu da
            // üretimi bırakır. Tekrarlanan kısım atılır; ajan döngüsü tekrarı önleyen ayarlarla yeniden dener.
            let mut degenerate = false;
            if content.len() >= checked_c + 256 {
                checked_c = content.len();
                if let Some(cut) = degenerate_tail(&content) {
                    content.truncate(cut);
                    degenerate = true;
                }
            }
            if reasoning.len() >= checked_r + 256 {
                checked_r = reasoning.len();
                if let Some(cut) = degenerate_tail(&reasoning) {
                    reasoning.truncate(cut);
                    degenerate = true;
                }
            }
            if degenerate {
                tracing::warn!("model aynı şeyi tekrar ediyor; akış kesildi");
                pending_c.clear();
                pending_r.clear();
                calls.clear();
                turn.finish_reason = Some("repetition".into());
                break 'outer;
            }
            // Arayüzü en fazla ~30 fps güncelle.
            if last_flush.elapsed() >= Duration::from_millis(33) {
                flush(&mut pending_c, &mut pending_r, on_delta);
                last_flush = Instant::now();
            }
        }
        flush(&mut pending_c, &mut pending_r, on_delta);

        let wall = first_token.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
        turn.gen_seconds = predicted_ms.map(|ms| ms / 1000.0).unwrap_or(wall);
        if turn.tokens_per_second.is_none() {
            if let Some(n) = turn.completion_tokens.filter(|n| *n > 0) {
                if turn.gen_seconds > 0.05 {
                    turn.tokens_per_second = Some(n as f64 / turn.gen_seconds);
                }
            }
        }

        let mut calls: Vec<ToolCall> = calls.into_iter().filter(|c| !c.name.is_empty()).collect();
        let mut text = content;
        if calls.is_empty() {
            let (parsed, rest) = parse_inline_tool_calls(&text);
            if !parsed.is_empty() {
                calls = parsed;
                text = rest;
            }
        }
        let (visible, think) = split_think(&text);
        if !think.is_empty() && reasoning.is_empty() {
            reasoning = think;
        }
        turn.content = visible;
        turn.reasoning = reasoning;
        turn.tool_calls = calls;
        Ok(turn)
    }

    pub fn is_local(&self) -> bool {
        self.base_url.contains("127.0.0.1") || self.base_url.contains("localhost")
    }

    /// Araçsız, akışsız kısa tamamlama (özetleme, başlık üretme).
    pub async fn simple(&self, messages: &[Value], max_tokens: u32, cancel: &CancellationToken) -> Result<String, LlmError> {
        let opts = CompleteOptions { tools: &[], temperature: 0.3, max_tokens, thinking: Thinking::none(), anti_repeat: 0, cache: Cache::default() };
        let mut sink = |_d: Delta| {};
        let t = self.complete(messages, &opts, cancel, &mut sink).await?;
        Ok(if t.content.trim().is_empty() { t.reasoning } else { t.content })
    }
}

/// 52300 → "52K", 900 → "900".
pub fn fmt_k(n: i64) -> String {
    if n >= 10_000 {
        format!("{}K", n / 1000)
    } else if n >= 1000 {
        format!("{:.1}K", n as f64 / 1000.0).replace('.', ",")
    } else {
        n.to_string()
    }
}

/// 75 → "1 dk 15 sn".
pub fn fmt_secs(s: u64) -> String {
    if s >= 60 {
        format!("{} dk {} sn", s / 60, s % 60)
    } else {
        format!("{s} sn")
    }
}

fn flush(c: &mut String, r: &mut String, on_delta: &mut (dyn FnMut(Delta) + Send)) {
    if !r.is_empty() {
        on_delta(Delta::Reasoning(r));
        r.clear();
    }
    if !c.is_empty() {
        on_delta(Delta::Content(c));
        c.clear();
    }
}

/// Model "takılıp" aynı şeyi tekrar tekrar yazıyor mu (ör. "//////…", "hahaha…" ya da aynı cümle/satır)? Metnin
/// sonundaki tekrar yeterince uzunsa, bir kopyası kalacak şekilde kesilecek bayt konumunu döndürür.
/// Eşikler gerçek içerikte (tablo çizgisi, ayraç satırı, kısa tekrarlı kod) tetiklenmeyecek kadar yüksektir:
/// 1–8 baytlık birim en az 512 bayt; daha uzun birim (cümle, satır, paragraf) en az 8 kez ve 1024 bayt.
pub fn degenerate_tail(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let n = b.len();
    if n < 512 {
        return None;
    }
    let start = n - n.min(8192);
    for p in 1..=400usize {
        let need = if p <= 8 { 512 } else { (p * 8).max(1024) };
        if n - start < need {
            break;
        }
        // Sonu p periyotlu olan en uzun parça: b[i-p..n].
        let mut i = n;
        while i > start + p && b[i - 1] == b[i - 1 - p] {
            i -= 1;
        }
        let span = n - i + p;
        if span >= need {
            let cut = n - span + p;
            return Some((cut..=n).find(|&k| s.is_char_boundary(k)).unwrap_or(n));
        }
    }
    None
}

pub fn new_call_id() -> String {
    format!("call_{}", &uuid::Uuid::new_v4().simple().to_string()[..20])
}

static THINK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<think>(.*?)</think>").unwrap());

/// Görünür metni ve `<think>` içeriğini ayırır; `<tool_call>` ve sonrası gizlenir.
pub fn split_think(text: &str) -> (String, String) {
    let mut t = text.to_string();
    if let Some(i) = t.find("<tool_call>") {
        t.truncate(i);
    }
    let mut think = String::new();
    for c in THINK_RE.captures_iter(&t) {
        think.push_str(c[1].trim());
        think.push('\n');
    }
    let mut visible = THINK_RE.replace_all(&t, "").to_string();
    if let Some(i) = visible.find("<think>") {
        think.push_str(&visible[i + 7..]);
        visible.truncate(i);
    }
    (visible.trim().to_string(), think.trim().to_string())
}

static BLOCK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<tool_call>(.*?)(?:</tool_call>|$)").unwrap());
static FN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<function=([^>]+)>(.*?)(?:</function>|$)").unwrap());
static PARAM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<parameter=([^>]+)>(.*?)</parameter>").unwrap());

/// Metin içine gömülü araç çağrılarını çözer.
pub fn parse_inline_tool_calls(text: &str) -> (Vec<ToolCall>, String) {
    let mut calls = vec![];
    for m in BLOCK_RE.captures_iter(text) {
        let inner = m[1].trim();
        if inner.is_empty() {
            continue;
        }
        if let Some(f) = FN_RE.captures(inner) {
            let name = f[1].trim().to_string();
            let params = f[2].trim();
            let args = if params.starts_with('{') {
                params.to_string()
            } else {
                let mut map = serde_json::Map::new();
                for p in PARAM_RE.captures_iter(params) {
                    map.insert(p[1].trim().to_string(), coerce_scalar(p[2].trim()));
                }
                Value::Object(map).to_string()
            };
            calls.push(ToolCall { id: new_call_id(), name, raw_arguments: args });
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(inner) {
            if let Some(name) = v["name"].as_str() {
                let a = v.get("arguments").or(v.get("parameters")).cloned().unwrap_or(json!({}));
                let raw = if let Value::String(s) = &a { s.clone() } else { a.to_string() };
                calls.push(ToolCall { id: new_call_id(), name: name.to_string(), raw_arguments: raw });
            }
        }
    }
    let rest = BLOCK_RE.replace_all(text, "").trim().to_string();
    (calls, rest)
}

fn coerce_scalar(v: &str) -> Value {
    match v {
        "true" => return json!(true),
        "false" => return json!(false),
        _ => {}
    }
    if let Ok(i) = v.parse::<i64>() {
        return json!(i);
    }
    if let Ok(f) = v.parse::<f64>() {
        return json!(f);
    }
    if (v.starts_with('{') && v.ends_with('}')) || (v.starts_with('[') && v.ends_with(']')) {
        if let Ok(j) = serde_json::from_str::<Value>(v) {
            return j;
        }
    }
    json!(v)
}

pub fn describe_http_error(status: u16, body: &str) -> String {
    let mut detail = body.to_string();
    if let Ok(j) = serde_json::from_str::<Value>(body) {
        if let Some(m) = j["error"]["message"].as_str() {
            detail = m.to_string();
        } else if !j["error"].is_null() {
            detail = j["error"].to_string();
        }
    }
    let detail = crate::util::truncate_end(&detail, 600);
    let lower = detail.to_lowercase();
    if lower.contains("mmproj") || lower.contains("image input is not supported") {
        return "Görsel desteği yok: model görsel adaptörü (mmproj) olmadan başlatılmış. Model Merkezi'nden adaptörü \
                indirip modeli yeniden başlatın."
            .into();
    }
    if lower.contains("context") && (lower.contains("exceed") || lower.contains("too long") || lower.contains("n_ctx")) {
        return format!(
            "Bağlam sınırı aşıldı: sohbet, modelin başlatıldığı bağlam boyutuna sığmıyor. Yeni sohbet başlatın ya da \
             Model Merkezi'nden bağlamı büyütüp modeli yeniden başlatın. ({detail})"
        );
    }
    if status == 401 || status == 403 {
        return format!("Uç nokta erişimi reddetti (HTTP {status}): API anahtarını kontrol edin. {detail}");
    }
    format!("Model sunucusu hata döndürdü [HTTP {status}]: {detail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thinking_levels_map_to_what_the_template_accepts() {
        let qwen: Vec<String> = ["low", "medium", "xhigh"].iter().map(|s| s.to_string()).collect();
        let e = |l| effort_for(&qwen, l);
        assert_eq!(e(ThinkingLevel::Minimal).as_deref(), Some("low"));
        assert_eq!(e(ThinkingLevel::Low).as_deref(), Some("low"));
        assert_eq!(e(ThinkingLevel::Medium).as_deref(), Some("medium"));
        assert_eq!(e(ThinkingLevel::High).as_deref(), Some("xhigh"));
        assert_eq!(e(ThinkingLevel::Max).as_deref(), Some("xhigh"));
        let gpt: Vec<String> = ["low", "medium", "high"].iter().map(|s| s.to_string()).collect();
        assert_eq!(effort_for(&gpt, ThinkingLevel::Max).as_deref(), Some("high"));
        assert_eq!(effort_for(&[], ThinkingLevel::High), None);
    }

    #[test]
    fn request_keeps_the_prompt_prefix_when_only_the_budget_changes() {
        let caps = ThinkingCaps { efforts: vec!["low".into(), "medium".into(), "xhigh".into()], budget: true, preserve: true };
        let c = LlmClient::new("http://127.0.0.1:1/v1", "m", None).with_caps(caps);
        let body = |t: Thinking| {
            let mut b = json!({});
            c.thinking_fields(t, &mut b);
            b
        };
        let quick = body(Thinking { level: ThinkingLevel::High, budget: 0 });
        let deep = body(Thinking { level: ThinkingLevel::High, budget: -1 });
        // Şablona giden alanlar aynı (istem öneki değişmez), yalnızca bütçe farklı.
        assert_eq!(quick["chat_template_kwargs"], deep["chat_template_kwargs"]);
        assert_eq!(quick["chat_template_kwargs"]["enable_thinking"], true);
        assert_eq!(quick["chat_template_kwargs"]["preserve_thinking"], true);
        assert_eq!(quick["chat_template_kwargs"]["reasoning_effort"], "xhigh");
        assert_eq!(quick["thinking_budget_tokens"], 0);
        assert!(deep.get("thinking_budget_tokens").is_none(), "sınırsız: alan gönderilmez");
        let some = body(Thinking { level: ThinkingLevel::High, budget: 5000 });
        assert_eq!(some["thinking_budget_tokens"], 5000);
        assert!(some["reasoning_budget_message"].as_str().unwrap().contains("Düşünme süresi doldu"));
        // Bütçeyi uygulayamayan (etiketleri bilinmeyen) şablon: eskisi gibi aç/kapa.
        let plain = LlmClient::new("http://127.0.0.1:1/v1", "m", None);
        let mut b = json!({});
        plain.thinking_fields(Thinking::none(), &mut b);
        assert_eq!(b["chat_template_kwargs"], json!({"enable_thinking": false}));
        assert!(b.get("thinking_budget_tokens").is_none());
    }

    #[test]
    fn stuck_output_is_found_and_cut() {
        // Kullanıcının gördüğü durum: model "/" yazıp duramıyor.
        let s = format!("Anladım, modeli arka planda başlatıyorum: {}", "/".repeat(2000));
        let cut = degenerate_tail(&s).expect("tekrar bulunmalı");
        assert_eq!(&s[..cut], "Anladım, modeli arka planda başlatıyorum: /");
        // Aynı cümle tekrar tekrar.
        let line = "Şimdi arka planda başlatıp API'yi test edeyim.\n";
        let s = format!("Tamam.\n{}", line.repeat(40));
        let cut = degenerate_tail(&s).expect("cümle tekrarı bulunmalı");
        // Bir kopyası (kaydırılmış olabilir) kalır, gerisi atılır.
        assert!(s[..cut].starts_with("Tamam.\nŞimdi arka planda") && cut < "Tamam.\n".len() + 2 * line.len(), "{}", &s[..cut]);
        // Türkçe çok baytlı harf tekrarı.
        assert!(degenerate_tail(&"ğ".repeat(400)).is_some());
        assert!(degenerate_tail(&"ha".repeat(400)).is_some());
    }

    #[test]
    fn normal_output_is_not_stuck() {
        let table = format!("| Ad | Değer |\n|{}|{}|\n| a | 1 |\n", "-".repeat(60), "-".repeat(60));
        let banner = format!("{}\nBaşlık\n{}\n", "=".repeat(300), "=".repeat(300));
        let code = "    x += 1;\n".repeat(30);
        let prose = "FerIDE yerel bir yapay zekâ geliştirme ortamıdır. Kodu okur, düzenler ve komut çalıştırır. ".repeat(3);
        for s in [table, banner, code, prose, "kısa".to_string(), String::new()] {
            assert_eq!(degenerate_tail(&s), None, "{s}");
        }
        // Uzun ama tekrarsız metin.
        let mut x: u32 = 12345;
        let long: String = (0..6000)
            .map(|_| {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                char::from(b'a' + ((x >> 16) % 26) as u8)
            })
            .collect();
        assert_eq!(degenerate_tail(&long), None);
    }

    #[test]
    fn inline_json_call() {
        let (c, rest) = parse_inline_tool_calls(
            "Bakıyorum.\n<tool_call>{\"name\": \"read_file\", \"arguments\": {\"path\": \"a.txt\"}}</tool_call>",
        );
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].name, "read_file");
        assert_eq!(c[0].arguments().unwrap()["path"], "a.txt");
        assert_eq!(rest, "Bakıyorum.");
    }

    #[test]
    fn inline_xml_call() {
        let (c, _) = parse_inline_tool_calls(
            "<tool_call><function=run_command><parameter=command>ls -la</parameter><parameter=timeout_secs>30</parameter></function></tool_call>",
        );
        assert_eq!(c[0].name, "run_command");
        let a = c[0].arguments().unwrap();
        assert_eq!(a["command"], "ls -la");
        assert_eq!(a["timeout_secs"], 30);
    }

    #[test]
    fn think_split() {
        let (v, t) = split_think("<think>plan yapıyorum</think>Merhaba!");
        assert_eq!(v, "Merhaba!");
        assert_eq!(t, "plan yapıyorum");
        let (v, _) = split_think("Cevap <tool_call>{...}");
        assert_eq!(v, "Cevap");
    }

    #[test]
    fn broken_args_repaired_or_rejected() {
        let c = ToolCall { id: "1".into(), name: "x".into(), raw_arguments: "{\"a\": 1".into() };
        assert_eq!(c.arguments().unwrap()["a"], 1);
        let bad = ToolCall { id: "1".into(), name: "x".into(), raw_arguments: "not json".into() };
        assert!(bad.arguments().is_none());
        assert_eq!(bad.to_payload()["function"]["arguments"], "{}");
    }

    #[test]
    fn errors_translated() {
        assert!(describe_http_error(400, r#"{"error":{"message":"the request exceeds the available context size"}}"#)
            .contains("Bağlam sınırı"));
    }

    #[test]
    fn context_overflow_is_recognised() {
        let body = r#"{"error":{"code":400,"message":"the request exceeds the available context size, try increasing it","type":"exceed_context_size_error","n_prompt_tokens":140123,"n_ctx":131072}}"#;
        match context_overflow(400, body) {
            Some(LlmError::ContextOverflow { n_prompt, n_ctx, message }) => {
                assert_eq!((n_prompt, n_ctx), (Some(140123), Some(131072)));
                assert!(message.contains("Bağlam sınırı"));
            }
            other => panic!("{other:?}"),
        }
        assert!(context_overflow(400, r#"{"error":{"message":"This model's maximum context length is 8192 tokens"}}"#).is_some());
        assert!(context_overflow(400, r#"{"error":{"message":"bad json"}}"#).is_none());
        assert!(context_overflow(503, r#"{"error":{"message":"Loading model"}}"#).is_none());
        assert_eq!(fmt_k(52300), "52K");
        assert_eq!(fmt_k(4500), "4,5K");
        assert_eq!(fmt_secs(75), "1 dk 15 sn");
    }
}
