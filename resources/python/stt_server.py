#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
FerIDE konuşma tanıma sunucusu (işlemci motoru) — tamamen yerel — yalnızca 127.0.0.1
====================================================================================
Ekran kartı motoru (whisper.cpp) yoksa, "hızlı" kip seçiliyse ya da ekran kartı meşgulken kullanılır.

* Gelen her biçimi (WAV, WebM, M4A, MP3, OGG; her örnekleme hızı) 16 kHz tek kanala çevirip faster-whisper'a verir.
* İki model: small (çabuk) ve large-v3-turbo (doğru). Başlangıçta yalnızca gereken yüklenir (FERIDE_STT_PRELOAD),
  öbürü ilk istendiğinde.
* Aynı anda tek kayıt çevrilir. Yanıtı artık beklenmeyen (bağlantısı kapanmış) istekler çevrilmeden atlanır.
* FerIDE her başlatmada rastgele bir anahtar verir (FERIDE_VOICE_KEY); anahtarı bilmeyen istek geri çevrilir.
"""

import os as _os
_os.environ.setdefault("HF_HUB_OFFLINE", "1")  # çalışma anında ağ yok: modeller yalnızca kurulumda iner
_os.environ.setdefault("TRANSFORMERS_OFFLINE", "1")
import argparse
import hmac
import importlib.util
import io
import json
import logging
import os
import re
import select
import shutil
import socket
import subprocess
import tempfile
import threading
import wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import numpy as np

HOME_DIR = os.path.expanduser("~")
FERIDE_DIR = os.path.join(HOME_DIR, ".feride")
CACHE_DIR = os.path.join(FERIDE_DIR, "cache", "whisper")

# Çıktıyı FerIDE logs/stt_server.log dosyasına yönlendirir.
logging.basicConfig(level=logging.INFO, format="%(asctime)s [STT] %(message)s")
log = logging.getLogger("feride-stt")

parser = argparse.ArgumentParser(description="FerIDE STT Server")
parser.add_argument("--device", type=str, default="auto", choices=["auto", "cuda", "cpu"])
parser.add_argument("--port", type=int, default=5052)
args = parser.parse_args()

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
APP_ROOT = os.environ.get("FERIDE_ROOT") or os.path.abspath(os.path.join(SCRIPT_DIR, ".."))
BUNDLED_BASE_DIR = os.path.join(APP_ROOT, "models", "whisper", "base")
BUNDLED_SMALL_DIR = os.path.join(APP_ROOT, "models", "whisper", "small")
BUNDLED_TURBO_DIR = os.path.join(APP_ROOT, "models", "whisper", "large-v3-turbo")
# CTranslate2 varsayılan olarak 4 iş parçacığı kullanır; çok çekirdekli işlemcilerde biraz artır.
CPU_THREADS = int(os.environ.get("FERIDE_STT_THREADS", "0")) or max(4, min(16, (os.cpu_count() or 8) // 2))
KEY = os.environ.get("FERIDE_VOICE_KEY", "")
MAX_BODY = 60 << 20
BEAM_SIZE = int(os.environ.get("FERIDE_STT_BEAM", "5"))
# "auto" kipinde hızlı modelin sonucu bu ortalama log-olasılığın altındaysa doğru modelle yeniden çevrilir.
AUTO_LOGPROB = float(os.environ.get("FERIDE_STT_AUTO_LOGPROB", "-0.28"))
# Anlaşılmayan ses (gürültü, uzaktaki konuşma) kitaplığın varsayılanıyla altı ayrı ayarla yeniden çözülür: 3 saniyelik kayıt
# 40 saniye sürebiliyor, o sırada söylenen söz de bekliyordu. Söz en çok iki kez, kısa yoklama ("fast") bir kez çözülür.
TRIES = (0.0, 0.4)

_model_lock = threading.Lock()
_backend = None
_model_label = "initializing"
_model = None
# İkinci, daha doğru (ve daha yavaş) model: large-v3-turbo. "auto" ve "accurate" kiplerinde kullanılır.
_accurate = None
# faster-whisper modellerinin yolları (yüklenmemiş olanlar ilk istendiğinde yüklenir).
_small_path = None
_turbo_path = None
# Aynı anda tek çeviri: üst üste binen işler birbirini yavaşlatıyordu.
_work_lock = threading.Lock()


def _find_cached_hf_snapshot(repo_folder_name: str):
    """~/.feride/cache/whisper altında indirilmiş faster-whisper snapshot dizinini bulur."""
    snaps_root = os.path.join(CACHE_DIR, repo_folder_name, "snapshots")
    if not os.path.isdir(snaps_root):
        return None
    for entry in sorted(os.listdir(snaps_root), reverse=True):
        candidate = os.path.join(snaps_root, entry)
        if os.path.isfile(os.path.join(candidate, "model.bin")):
            return candidate
    return None


def _background_upgrade_to_small():
    """Gömülü base ile anında açıldıktan sonra internet varsa small modelini önbelleğe alıp yükseltir."""
    global _model, _model_label
    try:
        from faster_whisper import WhisperModel

        log.info("Arka planda faster-whisper 'small' modeli kontrol ediliyor/indiriliyor...")
        upgraded = WhisperModel("small", device="cpu", compute_type="int8", download_root=CACHE_DIR)
        with _model_lock:
            _model = upgraded
            _model_label = "faster-whisper-small"
        log.info("✅ STT motoru arka planda 'faster-whisper-small' modeline yükseltildi!")
    except Exception as e:
        log.info("Arka plan 'small' yükseltmesi atlandı (gömülü base aktif kalmaya devam ediyor): %s", e)


def _load(path, label):
    from faster_whisper import WhisperModel

    log.info("faster-whisper-%s yükleniyor (%d iş parçacığı): %s", label, CPU_THREADS, path)
    m = WhisperModel(path, device="cpu", compute_type="int8", cpu_threads=CPU_THREADS)
    log.info("✅ faster-whisper (%s) hazır!", label)
    return m


def _get(accurate: bool):
    """İstenen model (yüklü değilse yükler); o model kurulu değilse öbürü."""
    global _model, _accurate, _model_label
    with _model_lock:
        if accurate and _accurate is None and _turbo_path:
            _accurate = _load(_turbo_path, "large-v3-turbo")
            _model_label = "faster-whisper-large-v3-turbo"
        if not accurate and _model is None and _small_path:
            _model = _load(_small_path, "small")
            _model_label = "faster-whisper-small"
        return (_accurate or _model) if accurate else (_model or _accurate)


def _init_model():
    global _backend, _model, _model_label, _small_path, _turbo_path

    # 1. İsteğe bağlı: openai-whisper + torch (özel GPU ses ortamı kuruluysa)
    if os.environ.get("FERIDE_FORCE_FASTER_WHISPER") != "1" and importlib.util.find_spec("whisper") is not None:
        try:
            import torch
            import whisper

            dev = ("cuda" if torch.cuda.is_available() else "cpu") if args.device == "auto" else args.device
            log.info("openai-whisper turbo yükleniyor (device=%s)...", dev)
            _model = whisper.load_model("turbo", device=dev)
            _backend = "openai-whisper"
            _model_label = f"whisper-turbo-{dev}"
            log.info("✅ openai-whisper turbo hazır (%s)", dev)
            return
        except Exception:
            pass

    # 2. Yerleşik hızlı motor: faster-whisper (CTranslate2 int8 — tüm işletim sistemlerinde çalışır)
    def has(path):
        return os.path.isfile(os.path.join(path, "model.bin"))

    # Hızlı model: small (~1 sn). Doğru model: large-v3-turbo (~3 sn, Türkçede belirgin biçimde daha iyi).
    _small_path = BUNDLED_SMALL_DIR if has(BUNDLED_SMALL_DIR) else _find_cached_hf_snapshot("models--Systran--faster-whisper-small")
    _turbo_path = BUNDLED_TURBO_DIR if has(BUNDLED_TURBO_DIR) else None
    if _small_path or _turbo_path:
        _backend = "faster-whisper"
        _get(os.environ.get("FERIDE_STT_PRELOAD", "accurate") != "fast")
        return

    from faster_whisper import WhisperModel

    if os.path.isfile(os.path.join(BUNDLED_BASE_DIR, "model.bin")):
        log.info("Gömülü çevrimdışı faster-whisper-base yükleniyor: %s", BUNDLED_BASE_DIR)
        _model = WhisperModel(BUNDLED_BASE_DIR, device="cpu", compute_type="int8", cpu_threads=CPU_THREADS)
        _backend = "faster-whisper"
        _model_label = "faster-whisper-base (embedded)"
        log.info("✅ Gömülü faster-whisper (base) 0 internetle anında hazır!")
        threading.Thread(target=_background_upgrade_to_small, daemon=True).start()
        return

    preferred = os.environ.get("FERIDE_WHISPER_MODEL", "base")
    log.info("faster-whisper (%s) indiriliyor/yükleniyor...", preferred)
    os.makedirs(CACHE_DIR, exist_ok=True)
    _model = WhisperModel(preferred, device="cpu", compute_type="int8", download_root=CACHE_DIR)
    _backend = "faster-whisper"
    _model_label = f"faster-whisper-{preferred}"
    log.info("✅ faster-whisper (%s) hazır!", preferred)


_init_model()


def _decode_with_pyav(audio_bytes: bytes) -> np.ndarray:
    """Her biçimi (OGG/Opus, MP3, M4A…) PyAV ile 16 kHz tek kanal float32'ye çevirir."""
    import av

    chunks = []
    with av.open(io.BytesIO(audio_bytes), mode="r") as container:
        stream = next(s for s in container.streams if s.type == "audio")
        resampler = av.AudioResampler(format="s16", layout="mono", rate=16000)

        def take(frames):
            for f in frames if isinstance(frames, list) else [frames]:
                if f is not None:
                    chunks.append(f.to_ndarray().reshape(-1))

        for frame in container.decode(stream):
            take(resampler.resample(frame))
        take(resampler.resample(None))
    if not chunks:
        return np.zeros(0, dtype=np.float32)
    return np.concatenate(chunks).astype(np.float32) / 32768.0


def decode_audio_bytes_to_16k_float32(audio_bytes: bytes) -> np.ndarray:
    """
    Gelen ses baytlarını PyAV kullanmadan 16000 Hz mono float32 NumPy dizisine dönüştürür.
    1) Önce ffmpeg ile tüm ses kodeklerini (WAV/MP3/M4A/WebM/OGG, her örnekleme hızı) çözer.
    2) Sistemde ffmpeg yoksa standart Python `wave` modülü + doğrusal yeniden örnekleme kullanır.
    """
    if not audio_bytes or len(audio_bytes) < 64:
        return np.zeros(0, dtype=np.float32)

    ffmpeg_bin = shutil.which("ffmpeg")
    if ffmpeg_bin:
        fd, tmp_in = tempfile.mkstemp(suffix=".audio", prefix="feride_stt_in_")
        os.close(fd)
        try:
            with open(tmp_in, "wb") as f:
                f.write(audio_bytes)
            proc = subprocess.run(
                [
                    ffmpeg_bin,
                    "-nostdin",
                    "-threads",
                    "0",
                    "-i",
                    tmp_in,
                    "-f",
                    "s16le",
                    "-ac",
                    "1",
                    "-acodec",
                    "pcm_s16le",
                    "-ar",
                    "16000",
                    "-",
                ],
                capture_output=True,
                timeout=30,
            )
            if proc.returncode == 0 and len(proc.stdout) > 0:
                pcm = np.frombuffer(proc.stdout, dtype=np.int16).astype(np.float32) / 32768.0
                return pcm
        except Exception as e:
            log.warning("ffmpeg ses çözme uyarısı, wave yedeğine geçiliyor: %s", e)
        finally:
            try:
                os.remove(tmp_in)
            except Exception:
                pass

    # WAV değilse (ör. Telegram sesli mesajı: OGG/Opus) ve ffmpeg yoksa: faster-whisper ile gelen PyAV çözer.
    # (faster_whisper.audio.decode_audio kullanılmıyor: yeni PyAV sürümleriyle uyumsuz.)
    if audio_bytes[:4] != b"RIFF":
        try:
            return _decode_with_pyav(audio_bytes)
        except Exception as e:
            log.warning("PyAV ile ses çözülemedi: %s", e)

    # Saf Python WAV yedeği (ffmpeg kurulu olmayan Windows/macOS/Linux sistemler için)
    with wave.open(io.BytesIO(audio_bytes), "rb") as wf:
        n_channels = wf.getnchannels()
        sampwidth = wf.getsampwidth()
        framerate = wf.getframerate()
        raw_frames = wf.readframes(wf.getnframes())

    if sampwidth == 2:
        samples = np.frombuffer(raw_frames, dtype=np.int16).astype(np.float32) / 32768.0
    elif sampwidth == 4:
        samples = np.frombuffer(raw_frames, dtype=np.int32).astype(np.float32) / 2147483648.0
    elif sampwidth == 1:
        samples = (np.frombuffer(raw_frames, dtype=np.uint8).astype(np.float32) - 128.0) / 128.0
    else:
        raise ValueError(f"Desteklenmeyen WAV örnek genişliği: {sampwidth}")

    if n_channels > 1:
        samples = samples.reshape(-1, n_channels).mean(axis=1)

    if framerate != 16000 and len(samples) > 0:
        duration = len(samples) / float(framerate)
        target_len = max(1, int(round(duration * 16000)))
        old_idx = np.linspace(0.0, 1.0, num=len(samples), endpoint=False)
        new_idx = np.linspace(0.0, 1.0, num=target_len, endpoint=False)
        samples = np.interp(new_idx, old_idx, samples).astype(np.float32)

    return samples.astype(np.float32)


# Whisper'a bağlam ipucu (X-Hint başlığı, voice.rs ile aynı). wake: "Hey Feride" denetimi, asistanın adını doğru yazması için;
# word: Feride konuşurken söylenen kısa söz ("dur", "sus"). Sohbette ipucu verilmez (off): ipucu, gürültüden söz uydurtuyor.
# "Evet" ve "tamam" bilerek yok: bir gürültü ya da söz kırıntısı onay sanılmasın.
INITIAL_PROMPT = "Bu Türkçe bir konuşmadır. Feride bir yapay zeka asistanıdır."
HINTS = {"wake": INITIAL_PROMPT, "word": "Dur. Sus. Hayır. Yeter. İptal."}


def remove_dc(x: np.ndarray, win: int = 801) -> np.ndarray:
    """DC kaymasını ve ~20 Hz altı uğultuyu kaldırır.

    Bazı dahili mikrofonlar (örn. AMD SoundWire) sinyale sabit bir DC ofseti
    ekler; bu hem sessizlik tespitini hem de normalizasyonu bozar.
    """
    if len(x) == 0:
        return x
    x = x - float(np.mean(x))
    if len(x) > win * 2:
        kernel = np.ones(win, dtype=np.float32) / win
        x = x - np.convolve(x, kernel, mode="same")
    return x.astype(np.float32)


def _faster(model, audio_f32: np.ndarray, lang: str, vad: bool, prompt=None, tries=TRIES):
    """faster-whisper ile çevirir; (metin, ortalama log-olasılık, Türkçe olma olasılığı ya da None) döndürür."""
    # Dile bakmak için kayıt yeniden çözümlenmez: çevirinin ilk 30 saniyelik çözümü saklanır.
    first = []

    def encode(features):
        out = type(model).encode(model, features)
        if not first:
            first.append(out)
        return out

    model.encode = encode
    try:
        text, logprob = _faster_text(model, audio_f32, lang, vad, prompt, tries)
    finally:
        del model.encode
    turkish = None
    if first and text:
        try:
            langs = model.model.detect_language(first[0])[0]  # en olasıdan başlayarak
            turkish = float(dict(langs).get("<|tr|>", 0.0))
            # Arkasında başka konuşmalar duyulan Türkçe, İzlandaca sanılıyor (bkz. voice.rs, LIKE_TURKISH).
            if langs[0][0] == "<|is|>":
                turkish += float(langs[0][1])
        except Exception as e:
            log.warning("Kaydın diline bakılamadı: %s", e)
    return text, logprob, turkish


def _faster_text(model, audio_f32: np.ndarray, lang: str, vad: bool, prompt=None, tries=TRIES):
    kwargs = dict(
        language=lang or "tr",
        beam_size=BEAM_SIZE,
        temperature=tries,
        best_of=1,
        condition_on_previous_text=False,
        initial_prompt=prompt,
        without_timestamps=True,
    )
    try:
        # Arayüz konuşmayı zaten ayırdıysa (canlı sohbet) Silero VAD kapalı: kısık ya da alışılmadık
        # mikrofonlarda kaydın tamamını "konuşma yok" diye atabiliyordu.
        segments, _ = model.transcribe(audio_f32, vad_filter=vad,
                                       vad_parameters={"min_silence_duration_ms": 500, "threshold": 0.35}, **kwargs)
        seg_list = list(segments)
    except Exception as vad_err:
        log.warning("VAD filtresi atlandı, doğrudan deşifre uygulanıyor: %s", vad_err)
        segments, _ = model.transcribe(audio_f32, vad_filter=False, **kwargs)
        seg_list = list(segments)
    # Konuşma arayüzde algılandıysa (vad=False) "konuşma yok" olasılığına daha az güven.
    keep = [g for g in seg_list if getattr(g, "no_speech_prob", 0.0) < (0.70 if vad else 0.90)]
    text = " ".join(g.text.strip() for g in keep)
    logprob = float(np.mean([g.avg_logprob for g in keep])) if keep else -9.0
    return text, logprob


def _clean(text: str) -> str:
    # Whisper'ın uydurduğu cümleleri FerIDE siler (voice.rs, clean_transcript).
    text = re.sub(r"\s+", " ", text).strip()
    return re.sub(r"^[\.,\?!\s]+", "", text)


def transcribe_audio_bytes(audio_bytes: bytes, lang: str = "tr", vad: bool = True, quality: str = "auto", hint: str = "off"):
    """(metin, Türkçe olma olasılığı ya da None) döndürür."""
    raw = decode_audio_bytes_to_16k_float32(audio_bytes)
    if len(raw) == 0:
        return "", None
    # Tanı: mikrofon sorunlarını (DC kayması, çok kısık ses) günlükten görebilmek için.
    dc = float(np.mean(raw))
    rms = float(np.sqrt(np.mean((raw - dc) ** 2))) + 1e-9
    log.info("Giriş: %.2f sn, tepe=%.3f, RMS=%.1f dBFS, DC=%.3f, VAD=%s, kip=%s",
             len(raw) / 16000, float(np.max(np.abs(raw))), 20 * np.log10(rms), dc, "açık" if vad else "kapalı", quality)
    audio_f32 = remove_dc(raw)
    if len(audio_f32) < 1600:  # < 0.1 saniye
        return "", None

    # Tamamen sessiz kayıtları filtrele
    peak = float(np.max(np.abs(audio_f32)))
    if peak < 0.003:
        log.info("Ses tepe genliği çok düşük (peak=%.5f), sessizlik olarak atlandı.", peak)
        return "", None

    # Kısık kayıtları duyulur düzeye getir
    if peak < 0.3:
        gain = min(20.0, 0.6 / peak)
        audio_f32 = np.clip(audio_f32 * gain, -1.0, 1.0)

    prompt = HINTS.get(hint)
    if _backend == "openai-whisper":
        result = _model.transcribe(audio_f32, language=lang or "tr", task="transcribe", temperature=TRIES,
                                 condition_on_previous_text=False, initial_prompt=prompt)
        text = " ".join(g.get("text", "") for g in result.get("segments", []) if g.get("no_speech_prob", 0.0) < 0.65)
        return _clean(text), None

    import time as _t
    t0 = _t.time()
    # "auto" (varsayılan) ve "accurate": en doğru model. Gerçek konuşmada small, sentetik testlerde iyi görünse
    # de Türkçede belirgin hata yapıyor ("beni duyabiliyor musun" → "benim diyebiliyor musun").
    # "hybrid": önce small, emin değilse turbo (eski "auto").
    if quality in ("auto", "accurate"):
        text, lp, turkish = _faster(_get(True), audio_f32, lang, vad, prompt)
        used = "doğru"
    else:
        text, lp, turkish = _faster(_get(False), audio_f32, lang, vad, prompt, TRIES[:1] if quality == "fast" else TRIES)
        used = "hızlı"
        # Belirsiz ya da boş sonuç: doğru modelle bir kez daha dene.
        if quality == "hybrid" and _turbo_path and (lp < AUTO_LOGPROB or not _clean(text)):
            log.info("Hızlı model emin değil (logprob=%.3f, %d karakter) — turbo ile yeniden çevriliyor", lp, len(text))
            text, lp, turkish = _faster(_get(True), audio_f32, lang, vad, prompt)
            used = "hızlı→doğru"
    log.info("Çeviri: %s, %.2f sn, logprob=%.3f", used, _t.time() - t0, lp)
    return _clean(text), turkish


class STTRequestHandler(BaseHTTPRequestHandler):
    def _gone(self) -> bool:
        """İstemci bağlantıyı kapattı mı (sonucu artık bekleyen yok)?"""
        try:
            ready, _, _ = select.select([self.connection], [], [], 0)
            return bool(ready) and self.connection.recv(1, socket.MSG_PEEK) == b""
        except OSError:
            return True

    def _refuse(self, code: int, text: str):
        payload = json.dumps({"error": text}, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def do_GET(self):
        if self.path.startswith("/health"):
            body = json.dumps(
                {"status": "ok", "backend": _backend, "model": _model_label}
            ).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        self.send_response(404)
        self.end_headers()

    def do_POST(self):
        if KEY and not hmac.compare_digest(self.headers.get("X-Feride-Key", "").encode("utf-8", "replace"), KEY.encode()):
            self._refuse(403, "yetkisiz")
            return
        if self.path.startswith("/transcribe"):
            try:
                content_length = int(self.headers.get("Content-Length", 0))
                if not 0 <= content_length <= MAX_BODY:
                    self._refuse(413, "ses kaydı çok büyük")
                    return
                raw_body = self.rfile.read(content_length)
                ctype = self.headers.get("Content-Type", "")
                audio_data = raw_body
                if "multipart/form-data" in ctype.lower() and "boundary=" in ctype:
                    boundary = ctype.split("boundary=", 1)[1].strip().strip('"').encode("utf-8", errors="ignore")
                    for part in raw_body.split(b"--" + boundary):
                        if b"\r\n\r\n" in part and b"Content-Disposition:" in part:
                            _, payload_part = part.split(b"\r\n\r\n", 1)
                            if payload_part.endswith(b"\r\n"):
                                payload_part = payload_part[:-2]
                            if len(payload_part) > 64:
                                audio_data = payload_part
                                break
                lang = self.headers.get("X-Language", "tr").strip() or "tr"
                vad = self.headers.get("X-Vad", "on").strip().lower() != "off"
                quality = self.headers.get("X-Quality", "auto").strip().lower()
                hint = self.headers.get("X-Hint", "off").strip().lower()
                with _work_lock:
                    if self._gone():
                        log.info("İstemci beklemiyor; kayıt atlandı")
                        return
                    text, turkish = transcribe_audio_bytes(audio_data, lang=lang, vad=vad, quality=quality, hint=hint)
                # Gizlilik: söylenenler günlüğe yazılmaz ("Hey Feride" açıkken ortamdaki konuşmalar da çevrilir).
                log.info("Deşifre tamamlandı (%d bayt) -> %d karakter", len(audio_data), len(text))
                payload = json.dumps({"text": text, "turkish": turkish}, ensure_ascii=False).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json; charset=utf-8")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)
            except ConnectionError:
                pass  # istemci beklemeyi bıraktı
            except Exception as e:
                log.exception("Deşifre hatası")
                self._refuse(500, str(e))
        else:
            self.send_response(404)
            self.end_headers()

    def log_message(self, format, *args):
        pass


if __name__ == "__main__":
    server = ThreadingHTTPServer(("127.0.0.1", args.port), STTRequestHandler)
    log.info("STT Sunucusu başlatıldı: http://127.0.0.1:%d (Motor: %s / %s)", args.port, _backend, _model_label)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    server.server_close()
