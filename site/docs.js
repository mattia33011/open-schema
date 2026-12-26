{
const $$ = (s) => [...document.querySelectorAll(s)];
// The same choice as the first page.
const store = { get: (k) => { try { return localStorage.getItem(k); } catch { return null; } }, set: (k, v) => { try { localStorage.setItem(k, v); } catch { /* private window */ } } };
const WORDS = { en: { copy: 'Copy', copied: 'Copied', select: 'Press Ctrl+C or ⌘C', title: 'Documentation · open-schema, PostgreSQL schema modeller' }, it: { copy: 'Copia', copied: 'Copiato', select: 'Premi Ctrl+C o ⌘C', title: 'Documentazione · open-schema, modellatore di schemi PostgreSQL' } };
let lang = store.get('lang') || (navigator.language?.startsWith('it') ? 'it' : 'en');

const copies = $$('.code').map((box) => {
  const b = document.createElement('button'), code = box.querySelector('code');
  b.onclick = async () => {
    let ok = true;
    try { await navigator.clipboard.writeText(code.textContent); } catch { ok = false; getSelection().selectAllChildren(code); }
    b.textContent = WORDS[lang][ok ? 'copied' : 'select'];
    setTimeout(() => { b.textContent = WORDS[lang].copy; }, 2200);
  };
  box.append(b);
  return b;
});

const sections = $$('main section'), links = $$('.book nav a');
/** The part being read: the last one whose title passed the top. */
function here() {
  const end = innerHeight + scrollY >= document.documentElement.scrollHeight - 4;
  const now = end ? sections.at(-1) : sections.findLast((s) => s.getBoundingClientRect().top < 140) ?? sections[0];
  links.forEach((a) => {
    const on = a.hash === `#${now.id}`;
    if (on === a.hasAttribute('aria-current')) return;
    if (on) a.setAttribute('aria-current', 'true'); else a.removeAttribute('aria-current');
  });
  return now;
}
addEventListener('scroll', here, { passive: true });

function speak(l, stay) {
  const at = stay && here(), top = at && at.getBoundingClientRect().top;
  lang = l; document.documentElement.lang = l; document.title = WORDS[l].title;
  $$('[data-lang]').forEach((b) => b.setAttribute('aria-pressed', b.dataset.lang === l));
  copies.forEach((b) => { b.textContent = WORDS[l].copy; });
  // The two texts differ in length: the reader stays on the same part.
  if (at && scrollY > 0) scrollTo({ top: scrollY + at.getBoundingClientRect().top - top, behavior: 'instant' });
  here();
}
$$('[data-lang]').forEach((b) => { b.onclick = () => { store.set('lang', b.dataset.lang); speak(b.dataset.lang, true); }; });

// On a phone the index opens on request, and closes once a part is chosen.
const index = document.querySelector('.book details'), slim = matchMedia('(max-width: 860px)');
const fold = () => { index.open = !slim.matches; };
slim.addEventListener('change', fold); fold();
links.forEach((a) => a.addEventListener('click', () => { if (slim.matches) index.open = false; }));

speak(lang);
if (location.hash) document.getElementById(decodeURIComponent(location.hash.slice(1)))?.scrollIntoView({ behavior: 'instant' });
}
