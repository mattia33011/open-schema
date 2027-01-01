# index.html from its parts: python3 build.py, in this folder. t(en, it): English in the page, Italian beside it.
import html, json
def t(tag,en,it,attr=''): return f'<{tag}{" "+attr if attr else ""} data-it="{html.escape(it)}">{en}</{tag}>'
def tab(name,c,rows,style='',cls=''):
    r=''.join(f'<div{" class=new id=paid style=height:26px" if len(x)>2 else ""}><span>{x[0]}</span><i>{x[1]}</i></div>' for x in rows)
    return f'<div class="t {cls}" style="--c:var(--{c});{style}"><b>{name}</b>{r}</div>'
def node(cls,name,c,rows,x,y,w,i,tag=''):
    return f'<div class="n {cls}" style="left:{x}px;top:{y}px;width:{w}px;--i:{i}">{tag}{tab(name,c,rows)}</div>'
P=lambda d,a='':f'<path pathLength="1" d="{d}" {a}></path>'
LOGO='<svg viewBox="8 8 48 48" width="28" height="28" aria-hidden="true"><rect x="8" y="8" width="33" height="33" rx="9" fill="#2FD0BC"/><rect x="23" y="23" width="33" height="33" rx="9" fill="#D9F7F1"/><path d="M23 32a9 9 0 0 1 9-9h9v9a9 9 0 0 1-9 9h-9Z" fill="#0A4A43"/></svg>'
GH='https://github.com/mattia33011/open-schema'
SITE='https://mattia33011.github.io/open-schema/'
stage=f'''<div id="stage">
<svg class="wide" viewBox="0 0 1100 470" aria-hidden="true">{P("M280 96H330Q344 96 344 110V114Q344 128 358 128H425")}{P("M280 96H306Q320 96 320 110V310Q320 324 306 324H280")}{P("M675 102H733Q747 102 747 116V310Q747 324 761 324H820")}{P("M675 102H733Q747 102 747 112V112Q747 122 761 122H820",'id="fk"')}</svg>
<svg class="tall" viewBox="0 0 342 500" width="342" height="500" aria-hidden="true">{P("M40 170V300Q40 314 54 314H92",'class="fk2" style="stroke:var(--teal)"')}</svg>
{node('hide','customer','public',[('id','bigint'),('email','text'),('full_name','text')],40,50,240,0)}
{node('hide','address','public',[('id','bigint'),('customer_id','bigint'),('city','text')],40,252,240,1)}
{node('orders wait now','orders','store',[('id','bigint'),('customer_id','bigint'),('status','order_status'),('total','numeric(12,2)'),('paid_at','timestamptz',1)],425,56,250,2,t('span','New column','Colonna nuova','class="tag"'))}
{node('refund wait','refund','store',[('id','bigint'),('order_id','bigint'),('amount','numeric(12,2)'),('reason','text')],820,50,240,3,t('span','New table','Tabella nuova','class="tag"'))}
{node('hide','order_item','store',[('id','bigint'),('order_id','bigint'),('qty','integer')],820,252,240,4)}
</div>
<div id="bar" role="status"><span><b id="what">store.orders</b> <span id="detail" class="soft"></span></span><button class="btn no" id="no"></button><button class="btn go" id="yes"></button></div>'''
L=lambda s,a='':f'<span class="l{a}">{s}</span>'
sql=''.join([L('<span class=k>CREATE TABLE</span> store.orders ('),L('  id          <span class=y>bigint</span> <span class=k>GENERATED ALWAYS AS IDENTITY</span>,'),L('  customer_id <span class=y>bigint</span> <span class=k>NOT NULL</span>,'),L('  status      <span class=y>order_status</span> <span class=k>NOT NULL</span>,'),L('  total       <span class=y>numeric(12,2)</span>,'),L('  paid_at     <span class=y>timestamptz</span>,',' add'),L('  <span class=k>CONSTRAINT</span> orders_pkey <span class=k>PRIMARY KEY</span> (id)'),L(');')])
def job(svg,en,it,pe,pi): return f'<li class="sc"><svg viewBox="0 0 220 120" width="220" height="120" fill="none" aria-hidden="true">{svg}</svg>{t("h3",en,it)}{t("p",pe,pi,"class=soft")}</li>'
card=lambda x,y,c,cl='up',d=0,w=74,h=52:f'<g class="{cl}" style="--d:{d}"><rect x="{x}" y="{y}" width="{w}" height="{h}" rx="9" fill="#0E1C1E"/><path d="M{x} {y+18}V{y+9}a9 9 0 0 1 9-9h{w-18}a9 9 0 0 1 9 9v9z" fill="{c}"/><path d="M{x+11} {y+30}h{w-34}M{x+11} {y+40}h{w-46}" stroke="#7C979A" stroke-width="3" stroke-linecap="round"/></g>'
sh=lambda x,y,cl,d,mark='':f'<g class="{cl}" style="--d:{d}"><rect x="{x}" y="{y}" width="66" height="84" rx="10" fill="#0E1C1E" stroke="#2C4245"/><path d="M{x+13} {y+24}h40M{x+13} {y+38}h28M{x+13} {y+52}h34" stroke="{mark or "#7C979A"}" stroke-width="3.5" stroke-linecap="round"/></g>'
jobs=job(card(0,34,'#93D652','side',0)+'<path class="dash" style="--d:2" pathLength="1" d="M80 60h54" stroke="#2FD0BC" stroke-width="3"/><path class="dash" style="--d:4" pathLength="1" d="M126 52l9 8-9 8" stroke="#2FD0BC" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>'+card(146,34,'#6E9BFF','up',4),'Bring what you have','Porta quello che hai già','DbSchema models, a pg_dump, and DDL from MySQL, MariaDB, SQL Server or SQLite.','Modelli DbSchema, un pg_dump e DDL da MySQL, MariaDB, SQL Server o SQLite.')
jobs+=job(sh(0,18,'up',0)+sh(46,18,'up',2)+sh(92,18,'up',4,'#2FD0BC')+'<path class="dash" style="--d:6" pathLength="1" d="M172 60h44M206 50l11 10-11 10" stroke="#2FD0BC" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>','Write Flyway migrations','Scrivi migrazioni Flyway','Versioned files with what changed since a commit, or compared with a live database.','File versionati con ciò che è cambiato da un commit, o rispetto a un database reale.')
jobs+=job(card(0,34,'#FF9364','up',0)+card(130,34,'#FF9364','up',1)+'<path class="dash" style="--d:3" pathLength="1" d="M74 60h56" stroke="#F5C35B" stroke-width="3"/><g class="up" style="--d:5"><circle cx="102" cy="60" r="15" fill="#F5C35B"/><path d="M102 52v9M102 67v.5" stroke="#2B1D00" stroke-width="3.5" stroke-linecap="round"/></g>','Catch problems early','Trova i problemi prima','Missing references, foreign keys without an index, redundant indexes, mismatched types.','Riferimenti mancanti, chiavi esterne senza indice, indici ridondanti, tipi che non combaciano.')
jobs+=job('<g class="up"><rect x="0" y="8" width="170" height="104" rx="12" fill="#0E1C1E" stroke="#2C4245"/><path d="M0 30h170" stroke="#2C4245" stroke-width="2"/><circle cx="14" cy="19" r="3.5" fill="#7C979A"/><circle cx="26" cy="19" r="3.5" fill="#7C979A"/></g><path class="dash" style="--d:3" pathLength="1" d="M16 48h56" stroke="#2FD0BC" stroke-width="5" stroke-linecap="round"/><path class="dash" style="--d:4" pathLength="1" d="M16 66h66M16 80h50M16 94h60" stroke="#7C979A" stroke-width="3" stroke-linecap="round"/><g transform="translate(98 46) scale(.76)">'+card(0,0,'#B794FF','up',5)+'</g>','Share the documentation','Condividi la documentazione','One offline HTML file with every table and diagram.','Un solo file HTML offline con tutte le tabelle e i diagrammi.')
shot=lambda l,alt:f'<picture class="{l}"><source media="(max-width: 860px)" srcset="phone-{l}.png" width="800" height="980"><img src="app-{l}.png" width="2880" height="1720" loading="lazy" alt="{html.escape(alt)}"></picture>'
# What search engines read about the app.
about=json.dumps({'@context':'https://schema.org','@type':'SoftwareApplication','name':'open-schema','url':SITE,
 'description':'A visual schema modeller for PostgreSQL and SQLite: ER diagrams over plain SQL files in Git, with every change by a coding agent reviewed by you.',
 'applicationCategory':'DeveloperApplication','operatingSystem':'macOS, Windows, Linux','image':SITE+'app-en.png',
 'downloadUrl':GH+'/releases/latest','sameAs':GH,'license':'https://www.apache.org/licenses/LICENSE-2.0','offers':{'@type':'Offer','price':'0','priceCurrency':'EUR'}})
page=f'''<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>open-schema: visual schema modeller for PostgreSQL and SQLite</title>
<meta name="description" content="Free, open source schema modeller for PostgreSQL and SQLite: ER diagrams over plain SQL files in Git. Coding agents propose changes, you accept or reject each one.">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="google-site-verification" content="8nWhwcRSOBdqgcy4D_ES8pTXkPlg-JpKyb4HJ7qa9qY">
<link rel="canonical" href="{SITE}">
<link rel="icon" href="logo.svg" type="image/svg+xml">
<meta property="og:type" content="website">
<meta property="og:url" content="{SITE}">
<meta property="og:title" content="open-schema: agents propose, you decide">
<meta property="og:description" content="A visual modeller for PostgreSQL and SQLite. Your schema stays plain SQL in Git, and every change by an agent waits for you.">
<meta property="og:image" content="{SITE}app-en.png">
<meta name="twitter:card" content="summary_large_image">
<script type="application/ld+json">{about}</script>
<link rel="preload" href="fonts/geist.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="style.css">
<script>document.documentElement.className = 'js'</script>
</head>
<body>
<header><div class="wrap"><a class="brand" href="#top">{LOGO}open-schema</a>{t('a','Why','Perché','class="hide" href="#why"')}{t('a',"What's new",'Novità','class="hide" href="#new"')}{t('a','Install','Installa','class="hide" href="#install"')}{t('a','Docs','Documentazione','class="hide" href="docs/"')}<a class="gh" href="{GH}">GitHub</a><div class="lang" role="group" aria-label="Language"><button data-lang="en" lang="en" aria-label="English">EN</button><button data-lang="it" lang="it" aria-label="Italiano">IT</button></div></div></header>
<div id="page">
<div id="city" aria-hidden="true"><div></div><div></div><div></div></div>
<svg id="line" aria-hidden="true"><path id="rail"/><g id="drawn"></g></svg>{t('div','+ column paid_at','+ colonna paid_at','id="change" aria-hidden="true"')}
<main class="wrap" id="top">
<section class="hero">
{t('h1','Agents propose. You&nbsp;decide.','Gli agenti propongono. Tu&nbsp;decidi.')}
{t('p','open-schema is a visual modeller for PostgreSQL and SQLite. Your coding agent edits the model, and each change stays marked on the diagram until you accept or reject it.','open-schema è un modellatore visuale per PostgreSQL e SQLite. Il tuo agente modifica il modello, e ogni modifica resta segnata sul diagramma finché non la accetti o la rifiuti.')}
<div class="acts">{t('a','Install','Installa','class="btn go" href="#install"')}{t('a','View on GitHub','Vedi su GitHub',f'class="btn line" href="{GH}"')}</div>
{stage}
{t('p','Try it: accept the paid_at column and follow it to the database. Sample data.','Prova: accetta la colonna paid_at e seguila fino al database. Dati di esempio.','class="hint soft stop"')}
</section>
<section class="row" id="why"><div class="say">{t('h2','What you accept is a line of SQL','Quello che accetti è una riga di SQL')}{t('p','No proprietary model file. Each table is a SQL file you can open, read and edit by hand. The diagram is only a view of it.','Nessun formato proprietario. Ogni tabella è un file SQL che puoi aprire, leggere e modificare a mano. Il diagramma è solo un modo di vederlo.','class="soft"')}</div>
<figure class="see sc stop"><figcaption class="cap">schema/store/orders.sql</figcaption><pre>{sql}</pre></figure></section>
<section class="row flip"><figure class="see sc stop"><figcaption class="cap">main</figcaption><ol class="log"><li class="new-c">Add paid_at to orders<small>AI-Assisted: claude-code</small></li><li>Index orders by customer<small>store.orders</small></li><li>Add order items<small>store.order_item</small></li></ol></figure>
<div class="say">{t('h2','It goes through Git, like your code','Passa da Git, come il tuo codice')}{t('p','Review it in a pull request, go back to any version, and see which commits had help from an agent.','Rivedila in una pull request, torna a qualsiasi versione e vedi quali commit hanno avuto l’aiuto di un agente.','class="soft"')}</div></section>
<section class="row"><div class="say">{t('h2','Only you can open this door','Questa porta la apri solo tu')}{t('p','Through open-schema, an agent can’t:','Con open-schema, un agente non può:','class="soft"')}<ul class="cannot">{t('li','apply a change to a database','applicare una modifica a un database')}{t('li','see a password','vedere una password')}{t('li','accept its own changes','accettare le proprie modifiche')}</ul>{t('p','An agent running in a terminal keeps whatever access you gave it there.','Un agente aperto in un terminale mantiene gli accessi che gli hai dato lì.','class="soft" style="font-size:16px"')}</div>
<figure class="see sc stop"><figcaption class="cap">{t('span','Apply to prod','Applica a prod')}</figcaption><div class="gate">{t('label','Protected environment. Type the database name to continue.','Ambiente protetto. Scrivi il nome del database per continuare.')}<div class="field"><span>shop_prod</span></div>{t('span','Apply 1 change','Applica 1 modifica','class="fake"')}</div></figure></section>
<section class="row flip"><figure class="see sc stop env">{''.join(f'<div style="--i:{i}"><strong>{n}</strong>{t("em","aligned","allineato")}<u></u></div>' for i,n in enumerate(['dev','test','prod']))}</figure>
<div class="say">{t('h2','Every environment ends up the same','Tutti gli ambienti tornano uguali')}{t('p','Compare the model with each database, choose the direction, and run the script in one transaction. Statements that lose data are counted and highlighted first.','Confronta il modello con ogni database, scegli la direzione ed esegui lo script in una transazione. Le istruzioni che perdono dati vengono prima contate ed evidenziate.','class="soft"')}</div></section>
<section class="zoom stop"><div>{t('h2','Step back, and it still reads','Allontanati, e si legge ancora')}{t('p','Zoomed out, tables become cards with a clear name, one colour per schema.','Da lontano le tabelle diventano schede con un nome chiaro, un colore per ogni schema.','class="soft"')}</div><div id="sky" aria-hidden="true"><div></div></div></section>
<section class="jobs">{'<div>'+t('h2','The rest of the job, too','E anche il resto del lavoro')+'</div>'}<i class="pass"><b class="stop"></b><b class="stop"></b></i><ul>{jobs}</ul></section>
<section class="row" id="new"><div class="say">{t('h2','What’s new','Novità')}<ul class="news">{t('li','<strong>Easier to read, easier to connect.</strong> New in 0.2.0: diagrams open where the relations are, and environments are made in the app.','<strong>Più facile da leggere e da collegare.</strong> Dalla 0.2.0: i diagrammi si aprono dove sono le relazioni, e gli ambienti si creano nell’app.')}{t('li','<strong>Six languages.</strong> New in 0.1.3: English, Italian, Spanish, French, German and Dutch. Choose yours once and it stays.','<strong>Sei lingue.</strong> Dalla 0.1.3: inglese, italiano, spagnolo, francese, tedesco e olandese. Scegli la tua una volta e resta quella.')}{t('li','<strong>One panel for your agent.</strong> Start Claude Code, Codex or Gemini CLI inside the project, with their changes listed table by table.','<strong>Un solo pannello per l’agente.</strong> Avvia Claude Code, Codex o Gemini CLI nel progetto, con le modifiche elencate tabella per tabella.')}{t('li','<strong>See what it is reading.</strong> The tables an agent asks about are outlined on the diagram.','<strong>Vedi cosa sta leggendo.</strong> Le tabelle che un agente consulta vengono evidenziate sul diagramma.')}{t('li','<strong>Updates from inside the app.</strong> It tells you when a new version is out, and installs only signed packages.','<strong>Aggiornamenti dentro l’app.</strong> Ti avvisa quando esce una versione nuova e installa solo pacchetti firmati.')}</ul></div>
<figure class="see stop read">{tab('product','store',[('id','bigint'),('sku','text')],'left:7%;top:30px;width:38%;--i:0')}{tab('category','store',[('id','bigint'),('name','text')],'right:7%;top:74px;width:38%;--i:1')}{tab('invoice','billing',[('id','bigint'),('number','text')],'left:18%;top:164px;width:38%;--i:2')}<figcaption class="ask">{t('span','&gt; which tables have no index on their foreign keys?','&gt; quali tabelle non hanno un indice sulle chiavi esterne?')}</figcaption></figure></section>
<section class="app">{t('h2','This is the app','Questa è l’app')}<figure class="stop">{shot('en','The open-schema window: a diagram of six tables, two of them changed by an agent, with Reject and Accept below and the list of changes on the right')}{shot('it','La finestra di open-schema: un diagramma di sei tabelle, due modificate da un agente, con Rifiuta e Accetta sotto e l’elenco delle modifiche a destra')}</figure>{t('p','Sample data.','Dati di esempio.','class="soft"')}</section>
<section class="install stop" id="install">{t('h2','Install it with one line','Installala con una riga')}<div><div class="os" role="group" aria-label="System"><button data-os="unix">macOS, Linux</button><button data-os="win">Windows</button></div></div><div class="cmd"><code id="cmd"></code><button class="btn go" id="copy"></button></div>{t('p',f'Free and open source, Apache-2.0. PostgreSQL, and SQLite from version 0.1.5. Still early: keep your project in Git. Prefer a file? <a href="{GH}/releases/latest">Download an installer</a>. Then <a href="docs/">read the documentation</a>.',f'Gratis e open source, Apache-2.0. PostgreSQL, e SQLite dalla versione 0.1.5. Ancora agli inizi: tieni il progetto in Git. Preferisci un file? <a href="{GH}/releases/latest">Scarica un installer</a>. Poi <a href="docs/">leggi la documentazione</a>.','class="soft"')}</section>
</main>
<footer><nav><div class="wrap"><span>open-schema</span>{t('a','Documentation','Documentazione','href="docs/"')}<a href="{GH}">GitHub</a>{t('a','Releases','Versioni',f'href="{GH}/releases"')}{t('a','License','Licenza',f'href="{GH}/blob/main/LICENSE"')}</div></nav></footer>
</div>
<script src="app.js"></script>
</body>
</html>
'''
open('index.html','w').write(page)
