# docs/index.html from ../README.md, so the site and GitHub always say the same: python3 docs.py, in this folder.
# docs.it.md is the Italian. A part whose English changed since it was translated shows in English, with a note.
import hashlib, html, os, re, sys

GH = 'https://github.com/mattia33011/open-schema'
esc = lambda s: html.escape(s, quote=False)
digest = lambda s: hashlib.sha256(s.encode()).hexdigest()[:10]


def inline(s):
    codes = []
    def keep(m): codes.append(m[1]); return f'\0{len(codes) - 1}\0'
    s = esc(re.sub(r'`([^`]+)`', keep, s))
    def link(m):
        to = m[2] if re.match(r'https?:|#', m[2]) else f'{GH}/blob/main/{m[2]}'
        return f'<a href="{html.escape(to)}">{m[1]}</a>'
    s = re.sub(r'\[([^\]]+)\]\(([^)]+)\)', link, s)
    s = re.sub(r'\*\*(.+?)\*\*', r'<strong>\1</strong>', s)
    s = re.sub(r'(?<![*\w])\*([^*\s][^*]*)\*', r'<em>\1</em>', s)
    return re.sub('\0(\\d+)\0', lambda m: f'<code>{esc(codes[int(m[1])])}</code>', s)


def render(text):
    """The Markdown the README uses: paragraphs, lists, code blocks, tables, quotes, smaller headings."""
    lines, out, i = text.split('\n'), [], 0
    special = re.compile(r'```|- |> |\||### ')
    while i < len(lines):
        l = lines[i]
        if not l.strip():
            i += 1
        elif l.startswith('```'):
            end = lines.index('```', i + 1)
            out.append(f'<div class="code"><pre tabindex="0"><code>{esc(chr(10).join(lines[i + 1:end]))}</code></pre></div>')
            i = end + 1
        elif l.startswith('### '):
            out.append(f'<h3>{inline(l[4:])}</h3>'); i += 1
        elif l.startswith('- '):
            items = []
            while i < len(lines) and lines[i].startswith('- '):
                item = [lines[i][2:]]; i += 1
                while i < len(lines) and (lines[i].startswith('  ') or (not lines[i].strip() and i + 1 < len(lines) and lines[i + 1].startswith('  '))):
                    item.append(lines[i][2:]); i += 1
                body = render('\n'.join(item))
                items.append(f'<li>{body[3:-4] if body.count("<p>") == 1 and body.endswith("</p>") else body}</li>')
                while i + 1 < len(lines) and not lines[i].strip() and lines[i + 1].startswith('- '): i += 1
            out.append(f'<ul>{"".join(items)}</ul>')
        elif l.startswith('> '):
            q = []
            while i < len(lines) and lines[i].startswith('>'): q.append(lines[i][1:].strip()); i += 1
            out.append(f'<blockquote>{render(chr(10).join(q))}</blockquote>')
        elif l.startswith('|'):
            rows = []
            while i < len(lines) and lines[i].startswith('|'): rows.append([inline(c.strip()) for c in lines[i].strip('|').split('|')]); i += 1
            row = lambda r, c: '<tr>' + ''.join(f'<{c}>{x}</{c}>' for x in r) + '</tr>'
            out.append(f'<div class="table"><table><thead>{row(rows[0], "th")}</thead><tbody>{"".join(row(r, "td") for r in rows[2:])}</tbody></table></div>')
        else:
            p = []
            while i < len(lines) and lines[i].strip() and not (p and special.match(lines[i])): p.append(lines[i].strip()); i += 1
            out.append(f'<p>{inline(" ".join(p))}</p>')
    return ''.join(out)


def parts(md):
    """(title, text) of each "## " part; a "#" inside a code block is not a title."""
    found, code = [('Overview', [])], False
    for l in md.split('\n'):
        if l.startswith('```'): code = not code
        if l.startswith('## ') and not code: found.append((l[3:].strip(), []))
        else: found[-1][1].append(l)
    return [(t, '\n'.join(b).strip()) for t, b in found]


slug = lambda t: re.sub(r'[^\w\- ]', '', t.lower()).replace(' ', '-')  # as GitHub names its anchors
english = parts(open('../README.md').read())
# The title and the centred lines (logo, links, screenshot) mean nothing here.
english[0] = ('Overview', re.sub(r'^(<p align.*|# .*)\n+', '', english[0][1], flags=re.M).strip())

source = open('docs.it.md').read()
MARK = re.compile(r'^<!-- ([^\n]+?)(?: @([0-9a-f]{10}))? -->\n## (.+)\n', re.M)
if '--translated' in sys.argv:
    now = {t: digest(b) for t, b in english}
    source = MARK.sub(lambda m: f'<!-- {m[1]} @{now[m[1]]} -->\n## {m[3]}\n', source)
    open('docs.it.md', 'w').write(source)
marks = list(MARK.finditer(source))
italian = {m[1]: (m[2], m[3], source[m.end():(marks[k + 1].start() if k + 1 < len(marks) else len(source))].strip()) for k, m in enumerate(marks)}

two = lambda en, it: f'<span class="en">{en}</span><span class="it" lang="it">{it}</span>'
index, body = '', ''
for title, text in english:
    seen, name, it = italian.get(title, (None, title, None))
    if seen != digest(text):
        print(f'::warning file=site/docs.it.md::"{title}" changed in README.md: its Italian text must be brought up to date')
        it, note = text, '<p class="note">Questa parte è cambiata da poco: per ora è in inglese.</p>'
    else:
        # The code comes from the English; a block inside a list keeps the indent of its place.
        blocks = re.findall(r'^ *```.*?^ *```$', text, re.M | re.S)
        it = re.sub(r'^ *\[\[(\d+)\]\]$', lambda m: blocks[int(m[1]) - 1], it, flags=re.M)
        note = ''
    s = slug(title)
    index += f'<li><a href="#{s}">{two(esc(title), esc(name))}</a></li>'
    body += f'<section id="{s}"><h2>{two(esc(title), esc(name))}</h2><div class="en">{render(text)}</div><div class="it" lang="it">{note}{render(it)}</div></section>\n'

LOGO = '<svg viewBox="8 8 48 48" width="28" height="28" aria-hidden="true"><rect x="8" y="8" width="33" height="33" rx="9" fill="#2FD0BC"/><rect x="23" y="23" width="33" height="33" rx="9" fill="#D9F7F1"/><path d="M23 32a9 9 0 0 1 9-9h9v9a9 9 0 0 1-9 9h-9Z" fill="#0A4A43"/></svg>'
page = f'''<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Documentation · open-schema, schema modeller for PostgreSQL and SQLite</title>
<meta name="description" content="How to install and use open-schema: diagrams, imports, PostgreSQL and SQLite databases, coding agents, Git, the command line and Flyway migrations.">
<meta name="viewport" content="width=device-width, initial-scale=1">
<link rel="canonical" href="https://mattia33011.github.io/open-schema/docs/">
<link rel="icon" href="../logo.svg" type="image/svg+xml">
<meta property="og:type" content="website">
<meta property="og:url" content="https://mattia33011.github.io/open-schema/docs/">
<meta property="og:title" content="open-schema documentation">
<meta property="og:description" content="Diagrams, imports, PostgreSQL and SQLite databases, coding agents, Git, the command line and Flyway migrations.">
<meta property="og:image" content="https://mattia33011.github.io/open-schema/app-en.png">
<meta name="twitter:card" content="summary_large_image">
<link rel="stylesheet" href="../style.css">
<link rel="stylesheet" href="../docs.css">
</head>
<body class="docs">
<header><div class="wrap"><a class="brand" href="../">{LOGO}open-schema</a><a class="hide" href="../#install">{two('Install', 'Installa')}</a><a class="gh" href="{GH}">GitHub</a><div class="lang" role="group" aria-label="Language"><button data-lang="en" lang="en" aria-label="English">EN</button><button data-lang="it" lang="it" aria-label="Italiano">IT</button></div></div></header>
<div class="wrap book">
<nav aria-label="Documentation"><details open><summary>{two('On this page', 'In questa pagina')}</summary><ol>{index}</ol></details></nav>
<main>
<h1>{two('Documentation', 'Documentazione')}</h1>
<p class="soft">{two(f'The same text as the <a href="{GH}#readme">README on GitHub</a>.', f'Lo stesso testo del <a href="{GH}#readme">README su GitHub</a>, in italiano.')}</p>
{body}</main>
</div>
<script src="../docs.js"></script>
</body>
</html>
'''
os.makedirs('docs', exist_ok=True)
open('docs/index.html', 'w').write(page)
