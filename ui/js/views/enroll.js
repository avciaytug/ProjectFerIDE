// Ses tanıtma: kullanıcı ekrandaki metni okur, sesinin izi yalnızca bu cihazda saklanır (bkz. speaker.rs).
// Canlı sohbet ilk açıldığında bir kez önerilir; Ayarlar > Ses'ten yinelenir ya da silinir.
import { S, saveSettings } from '../app.js';
import { h, icon, modal } from '../util.js';
import { Mic, encodeWav, bytesToB64, levelDb, voicing } from '../audio.js';

// Türkçenin seslerini ve canlı sohbette en çok geçen kısa sözleri içerir; okuması yaklaşık yarım dakika sürer.
const TEXT = [
  'Hey Feride, bu cihazı ben kullanıyorum ve sana sesimi tanıtıyorum.',
  'Sabahları kahvemi içerken günün haberlerini dinlemeyi, yağmurlu havada pencerenin önünde uzun uzun kitap okumayı severim.',
  'Bana bir şey sorduğunda "evet, izin veriyorum" ya da "hayır, şimdi değil" diyeceğim.',
  'Televizyon açık olsa da, odada başkaları konuşsa da yalnızca beni dinle.',
  'Çocukluğumda gördüğüm en güzel şey, üzeri karla kaplı o büyük dağdı.',
  'Teşekkür ederim, görüşmek üzere.',
];
// Bu kadar konuşmadan sonra uzunca susulursa kayıt kendiliğinden biter; en azı dolmadan bitirilemez.
const ENOUGH_MS = 18000;
const LEAST_MS = 12000;
const PAUSE_MS = 2000;
const LIMIT_MS = 90000;

/** Ses tanıtma penceresi. `first`: canlı sohbetin ilk açılışında önerildi. Dönüş: ses tanıtıldıysa { mic: mikrofonun adı }. */
export function open({ first = false } = {}) {
  return new Promise((resolve) => {
    let rec = null;
    let done = null;
    let closed = false;
    const body = h('div', { class: 'enroll' });
    const stop = () => { clearInterval(rec?.timer); rec?.mic.stop(); rec = null; };
    const m = modal({ title: 'Sesini tanıt', body, sticky: true, onClose: () => { closed = true; stop(); resolve(done); } });
    const show = (...kids) => { if (!closed) body.replaceChildren(...kids); };
    const button = (label, cls, run) => h('button', { class: `btn ${cls}`, onclick: run }, label);
    const buttons = (...b) => h('div', { class: 'row', style: { justifyContent: 'flex-end', gap: '8px', marginTop: '14px' } }, b);
    const cancel = (label = 'Vazgeç') => button(label, '', () => m.close());

    const intro = () => {
      const start = button('Başla', 'primary', record);
      show(
        h('p', {}, first ? 'Canlı sohbete başlamadan önce Feride sesini tanısın mı? ' : null,
          'Feride, FerIDE\'yi bu cihazda kullanan kişinin sesini öğrenir ve canlı sohbette yalnızca onu dinler: televizyon, sokak sesi ya da '
          + 'odadaki başka biri mesaja dönüşmez.'),
        h('p', {}, 'Sessiz bir yerde, her zaman oturduğun uzaklıktan ve her zamanki sesinle ekrandaki kısa metni okuyacaksın (yaklaşık yarım dakika).'),
        h('p', { class: 'muted small' }, 'Ses kaydı saklanmaz. Yalnızca sesinin sayısal izi bu cihazda durur; başka kullanıcı hesapları onu açamaz, hiçbir yere gönderilmez. İstediğin an '
          + 'Ayarlar > Ses\'ten silebilirsin. FerIDE\'yi başka bir cihaza kuran kişi orada kendi sesini tanıtır.'),
        buttons(cancel(first ? 'Şimdi değil' : 'Vazgeç'), start));
      start.focus?.();
    };

    const record = async () => {
      const bar = h('div');
      const hint = h('div', { class: 'small muted enroll-hint' }, 'Mikrofon açılıyor…');
      const end = button('Bitirdim', 'primary', () => finish());
      end.disabled = true;
      show(h('p', { class: 'muted small' }, 'Metni yüksek sesle oku; bitince kendiliğinden ilerler.'),
        h('div', { class: 'enroll-text' }, TEXT.map((t) => h('p', {}, t))),
        h('div', { class: 'progress' }, bar), hint, buttons(cancel(), end));
      const r = rec = { mic: new Mic(), frames: [], ms: 0, spoken: 0, quiet: 0, levels: [], vst: null, timer: 0 };
      r.mic.onEnded = () => { if (rec === r) { stop(); failed('Mikrofon bağlantısı kesildi.'); } };
      try {
        await r.mic.start((f) => {
          if (rec !== r) return;
          const ms = (f.length / r.mic.rate) * 1000;
          const x = voicing(f, r.mic.rate, r.vst);
          r.vst = x.st;
          r.frames.push(f);
          r.ms += ms;
          const db = levelDb(f);
          if (x.v >= 0.5 && db > -65) { r.quiet = 0; r.levels.push(db); } else r.quiet += ms;
          if (r.levels.length && r.quiet < 300) r.spoken += ms;
        });
      } catch (e) {
        if (rec === r) { stop(); failed(`Mikrofona erişilemedi: ${e.message}`); }
        return;
      }
      if (rec !== r) { r.mic.stop(); return; }
      r.timer = setInterval(() => {
        bar.style.width = `${Math.min(100, (r.spoken / ENOUGH_MS) * 100)}%`;
        end.disabled = r.spoken < LEAST_MS;
        const mid = r.levels.slice(-100).sort((a, b) => a - b)[Math.min(50, r.levels.length >> 1)];
        hint.textContent = !r.spoken ? (r.quiet > 4000 ? 'Seni duyamıyorum. Mikrofonun açık ve doğru mikrofonun seçili olduğuna bak.' : 'Mikrofon açık, okumaya başlayabilirsin.')
          : mid < -52 ? 'Sesin çok kısık geliyor; biraz yaklaş ya da daha yüksek sesle oku.'
            : r.spoken < ENOUGH_MS ? 'Seni duyuyorum, okumayı sürdür…' : 'Bu kadarı yeterli; metni bitirebilirsin.';
        if ((r.spoken >= ENOUGH_MS && r.quiet >= PAUSE_MS) || r.ms >= LIMIT_MS) finish();
      }, 150);
    };

    const finish = async () => {
      const r = rec;
      if (!r) return;
      const mic = r.mic.label;
      stop();
      show(h('div', { class: 'row', style: { gap: '8px', padding: '18px 0' } }, icon('loader', 'spin'), 'Sesin inceleniyor…'));
      try {
        await S.rpc.call('voice.enroll', { audio: bytesToB64(encodeWav(r.frames, r.mic.rate)) });
        await saveSettings({ voice: { only_me: true } });
      } catch (e) { failed(e.message); return; }
      done = { mic };
      show(h('p', {}, 'Sesini öğrendim. Canlı sohbette artık yalnızca seni dinleyeceğim.'),
        h('p', { class: 'muted small' }, 'Başkasının sözü mesaj olmaz ama ekranda görünür; yanılırsam tek tıkla gönderebilirsin. "Herkesi dinle" dersen o sohbette herkesi dinlerim.'),
        buttons(button('Tamam', 'primary', () => m.close())));
    };

    const failed = (why) => show(h('p', {}, why), buttons(cancel(), button('Yeniden dene', 'primary', record)));

    intro();
  });
}
