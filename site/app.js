{
const $ = (s) => document.querySelector(s), $$ = (s) => [...document.querySelectorAll(s)];
const still = matchMedia('(prefers-reduced-motion: reduce)');
const store = { get: (k) => { try { return localStorage.getItem(k); } catch { return null; } }, set: (k, v) => { try { localStorage.setItem(k, v); } catch { /* private window */ } } };

// Words the script writes. The rest is in the page: English inside, Italian in data-it.
const WORDS = {
  en: { yes: 'Accept', no: 'Reject', again: 'Ask again', column: 'column paid_at, 1 of 2', table: 'new table, 2 of 2', kept: (n) => ['Nothing changed.', '1 accepted.', '2 accepted.'][n], after: (n) => n ? 'Follow it down.' : 'That was up to you.', copy: 'Copy', copied: 'Copied', select: 'Press Ctrl+C or ⌘C' },
  it: { yes: 'Accetta', no: 'Rifiuta', again: 'Chiedi ancora', column: 'colonna paid_at, 1 di 2', table: 'tabella nuova, 2 di 2', kept: (n) => ['Nulla è cambiato.', '1 accettata.', '2 accettate.'][n], after: (n) => n ? 'Seguila verso il basso.' : 'Lo hai deciso tu.', copy: 'Copia', copied: 'Copiato', select: 'Premi Ctrl+C o ⌘C' },
};
let lang = store.get('lang') || (navigator.language?.startsWith('it') ? 'it' : 'en');

// The review in the first screen.
let step = 0, paid = null, refund = null;
function review() {
  const w = WORDS[lang], n = (paid ? 1 : 0) + (refund ? 1 : 0), done = step === 2;
  $('#what').textContent = done ? w.kept(n) : ['store.orders', 'store.refund'][step];
  $('#detail').textContent = done ? w.after(n) : [w.column, w.table][step];
  $('#yes').textContent = done ? w.again : w.yes;
  $('#no').textContent = w.no;
  $('#no').hidden = done; $('#no').style.display = done ? 'none' : '';
  const o = $('.orders'), r = $('.refund');
  o.classList.toggle('wait', step < 1); o.classList.toggle('now', step === 0);
  r.classList.toggle('wait', step < 2); r.classList.toggle('now', step === 1);
  $('#paid').classList.toggle('gone', paid === false);
  r.classList.toggle('gone', refund === false);
  for (const p of [$('#fk'), $('.fk2')]) p.style.opacity = refund === false ? 0 : 1;
  $('#change').style.visibility = paid === false && refund === false ? 'hidden' : '';
}
function decide(ok) {
  if (step === 2) { step = 0; paid = refund = null; }
  else if (step === 0) { paid = ok; step = 1; }
  else { refund = ok; step = 2; }
  review();
}
$('#yes').onclick = () => decide(true);
$('#no').onclick = () => decide(false);

// Install command.
const RAW = 'https://raw.githubusercontent.com/mattia33011/open-schema/main/';
const CMD = { unix: `curl -fsSL ${RAW}install.sh | sh`, win: `irm ${RAW}install.ps1 | iex` };
let os = /Win/.test(navigator.platform) ? 'win' : 'unix';
function command() {
  $('#cmd').textContent = CMD[os];
  $('#copy').textContent = WORDS[lang].copy;
  $$('[data-os]').forEach((b) => b.setAttribute('aria-pressed', b.dataset.os === os));
}
$$('[data-os]').forEach((b) => { b.onclick = () => { os = b.dataset.os; command(); }; });
$('#copy').onclick = async () => {
  let ok = true;
  try { await navigator.clipboard.writeText(CMD[os]); } catch { ok = false; getSelection().selectAllChildren($('#cmd')); }
  $('#copy').textContent = WORDS[lang][ok ? 'copied' : 'select'];
  setTimeout(command, 2200);
};

// Language.
const texts = $$('[data-it]').map((e) => ({ e, en: e.innerHTML, it: e.dataset.it }));
function speak(l) {
  lang = l; document.documentElement.lang = l;
  texts.forEach((x) => { x.e.innerHTML = x[l]; });
  $$('[data-lang]').forEach((b) => b.setAttribute('aria-pressed', b.dataset.lang === l));
  review(); command(); requestAnimationFrame(lay);
}
$$('[data-lang]').forEach((b) => { b.onclick = () => { store.set('lang', b.dataset.lang); speak(b.dataset.lang); }; });

// Far tables on the horizon, and the large model.
const HUES = ['public', 'store', 'billing', 'other'];
const rnd = ((s) => () => (s = (s * 16807) % 2147483647) / 2147483647)(42);
const TOWN = [{ low: 70, high: 160, w: 76, gap: 14, fall: 3 }, { low: 44, high: 124, w: 70, gap: 20, fall: 2.5 }, { low: 22, high: 84, w: 64, gap: 34, fall: 2 }];
// Every table has its place in the town, a moment to leave the top of the window and a fall as long as its row is far.
const homes = $$('#city > div').flatMap((row, i) => {
  const r = TOWN[i], list = [];
  for (let x = -1500; x < 1500;) {
    const w = r.w * (.8 + rnd() * .9), h = Math.round(r.low + rnd() ** 1.4 * (r.high - r.low)), e = document.createElement('s');
    e.style.cssText = `left:calc(50% + ${x.toFixed(1)}px);width:${w.toFixed(1)}px;--h:calc(${h} * var(--u));--rows:${Math.max(3, 18 + 15 * Math.floor(rnd() * Math.max(1, (h - 30) / 15)))}px`;
    row.append(e); list.push({ e, x, w, h, fall: r.fall, turn: rnd() }); x += w + r.gap;
  }
  return list;
});
let falling = [];
function plan() {
  const W = innerWidth;
  falling = homes.filter((b) => { const on = b.x + b.w > -W / 2 - 10 && b.x < W / 2 + 10; b.e.style.display = on ? '' : 'none'; return on; }).sort((p, q) => p.turn - q.turn);
  falling.forEach((b, i) => { b.at = i / falling.length; b.tall = b.e.offsetHeight; });
}
const NAMES = 'orders customer product payment shipment invoice refund address coupon category supplier warehouse stock price review basket session employee team role contract account ledger entry tax country city region currency carrier parcel return ticket message campaign segment event visit page asset media tag label audit export report'.split(' ');
const COLS = 11, ROWS = 7;
$('#sky > div').innerHTML = Array.from({ length: COLS * ROWS }, (_, i) => {
  const cx = i % COLS, cy = Math.floor(i / COLS), k = cx === 5 && cy === 3 ? 0 : (i * 7 + 3) % NAMES.length, hue = k === 0 ? 'store' : HUES[(Math.floor(cx / 3) + Math.floor(cy / 2)) % 4];
  return `<div class="card" style="--c:var(--${hue});left:${(cx - 5) * 296 - 118 + (cy % 2 ? 60 : 0)}px;top:${(cy - 3) * 226 - 84}px"><span>${NAMES[k]}</span><div class="t"><b>${NAMES[k]}</b><div>id<i>bigint</i></div><div>created_at<i>timestamptz</i></div><div>status<i>text</i></div><div>note<i>text</i></div></div></div>`;
}).join('');

// The line. Each link leaves the bottom of one scene and enters the top of the next, turning like a relationship on the diagram.
const page = $('#page'), rail = $('#rail'), drawn = $('#drawn'), change = $('#change'), sky = $('#sky > div');
let links = [], vh = innerHeight, whole = false;
function lay() {
  const P = page.getBoundingClientRect(), box = (e) => { const r = e.getBoundingClientRect(); return { x: r.left + r.width / 2 - P.left, t: r.top - P.top, b: r.bottom - P.top, e, head: (e.closest('.row') || e).getBoundingClientRect().top - P.top }; };
  const slim = innerWidth <= 860, stops = $$('.stop').filter((e) => e.offsetParent || !slim).map(box);
  stops[0].b += 14;
  if (slim) stops.forEach((s, i) => { s.x = 30; if (i) { s.b = s.t; } });
  const last = stops[stops.length - 1]; last.t -= 30; last.head -= 30;
  const zoom = stops.find((s) => s.e.matches('.zoom')); if (!slim) { zoom.t -= 22; zoom.head -= 22; } if (slim) { last.t = last.b; }
  let d = ''; links = [];
  for (let i = 0; i < stops.length - 1; i++) {
    const a = stops[i], z = stops[i + 1], dx = z.x - a.x, H = z.t - a.b;
    // Turn just above the next scene, where no text is.
    const my = Math.max(a.b + H * .3, Math.min(z.t, z.head) - (z.t === z.b ? 30 : 56)), r = Math.min(26, Math.abs(dx) / 2, (z.t - my) / 1.2), s = Math.sign(dx);
    const seg = Math.abs(dx) < 3 ? `M${a.x} ${a.b}V${z.t}` : `M${a.x} ${a.b}V${my - r}Q${a.x} ${my} ${a.x + s * r} ${my}H${z.x - s * r}Q${z.x} ${my} ${z.x} ${my + r}V${z.t}`;
    const p = document.createElementNS('http://www.w3.org/2000/svg', 'path'); p.setAttribute('d', seg);
    const len = p.getTotalLength(); links.push({ p, len, from: a.b, to: z.t, end: z.b, scene: z.e }); d += seg;
  }
  rail.setAttribute('d', d); drawn.replaceChildren(...links.map((k) => k.p));
  plan();
  vh = innerHeight; whole = still.matches || vh > P.height * .8;
  tick(true);
}
let shown = -1;
// The town has a weight of its own: it follows the page late, starts and stops softly, and never rushes.
let drift = -1, speed = 0, clock = 0;
function follow(goal) {
  const now = performance.now(), dt = Math.min(.04, (now - clock) / 1000), soft = 2.2, most = vh * 1.3;
  clock = now;
  if (drift < 0) { drift = goal; return; }
  speed += ((goal - drift) * soft * soft - speed * 2 * soft) * dt;
  speed = Math.max(-most, Math.min(most, speed));
  drift = Math.max(0, drift + speed * dt);
  if (Math.abs(goal - drift) < .5 && Math.abs(speed) < 2) { drift = goal; speed = 0; }
}
function tick(force) {
  const top = -page.getBoundingClientRect().top;
  // The change stays a little above the middle, and reaches the end when the page does.
  const goal = whole ? Infinity : top + vh * .56 + Math.max(0, 1 - (page.offsetHeight - vh - top) / 400) * vh * .4;
  shown = force || shown < 0 || Math.abs(goal - shown) > vh * 1.5 ? goal : shown + (goal - shown) * .16;
  let pt = null, behind = false;
  for (const k of links) {
    const f = Math.min(1, Math.max(0, (shown - k.from) / (k.to - k.from)));
    k.p.style.strokeDasharray = `${k.len * f} ${k.len + 9}`; k.p.style.opacity = f > 0 ? 1 : 0;
    if (f > 0) { pt = k.p.getPointAtLength(k.len * f); behind = f === 1 && k !== links[links.length - 1]; }
    if (f === 1) k.scene.classList.add('on');
  }
  for (const j of $$('.jobs li')) if (whole || j.getBoundingClientRect().top < vh * .82) j.classList.add('on');
  if (pt) { change.style.transform = `translate(${pt.x}px, ${pt.y}px) translate(-50%, -50%)`; change.style.opacity = behind ? 0 : 1; }
  else change.style.opacity = 0;
  const r = $('#sky').getBoundingClientRect(), z = whole ? 1 : Math.min(1, Math.max(0, (vh * .8 - r.top) / (vh * .95)));
  const e = z * z * (3 - 2 * z), sc = 1.5 * Math.pow(.34 / 1.5, e), far = Math.min(1, Math.max(0, (.82 - sc) / .3));
  sky.style.transform = `scale(${sc})`; sky.style.setProperty('--far', far); sky.style.setProperty('--near', 1 - far);
  // The town: tables come down from the top as the page goes up, and the last one lands before the footer.
  const nav = $('footer nav').getBoundingClientRect().top, base = Math.max(0, vh - nav), road = nav + top - vh * 1.02;
  const aim = Math.max(0, top);
  follow(aim);
  $('#city').classList.toggle('home', base > 0);
  for (const b of falling) {
    // A few are already home, or on their way, on the first screen.
    const start = (b.at * 1.16 - .16) * (road - b.fall * vh), f = whole ? 1 : Math.min(1, Math.max(0, (drift - start) / (b.fall * vh)));
    const land = f < .6 ? f * 1.25 : 1 - (1 - f) ** 2 * 1.5625; // comes to rest without a bump
    b.e.style.transform = `translate3d(0, ${((land - 1) * (vh + b.tall) - base).toFixed(2)}px, 0)`;
  }
  if (!whole && (Math.abs(goal - shown) > .5 || drift !== aim)) ask();
}
let asked = 0;
function ask() { if (!asked) asked = requestAnimationFrame(() => { asked = 0; tick(); }); }
addEventListener('scroll', ask, { passive: true });
new ResizeObserver(lay).observe(page);
addEventListener('resize', lay);
still.addEventListener('change', lay);
document.fonts.ready.then(lay);
speak(lang);
}
