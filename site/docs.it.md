<!-- The Italian documentation: one part for each "## " part of README.md, in any order.
     `[[1]]` is the first code block of the English part. When the English changes, its part shows in English
     until it is translated again: then run `python3 docs.py --translated`. -->

<!-- Overview @5cc0d4b104 -->
## Panoramica

Un modellatore visuale di schemi per PostgreSQL e SQLite: diagrammi ER sopra file SQL semplici e revisionabili, in
Git. I coding agent possono proporre modifiche al modello; tu accetti o rifiuti ciascuna.

- **Lo schema è SQL.** Ogni tabella è un file canonico nell'SQL del tuo database (`schema/<schema>/<table>.sql`),
  leggibile e facile da confrontare. Viste, funzioni e tutto ciò che l'editor non modella restano
  esattamente come sono scritti.
- **I diagrammi sono YAML.** Ogni diagramma (`diagrams/*.yaml`) è una vista su alcune tabelle:
  posizioni, colori, note.
- **App desktop.** Tauri 2 + React, con un nucleo in Rust che legge, modifica e scrive il Progetto.

> **Stato:** sviluppo iniziale. Sono disponibili i datasource PostgreSQL e SQLite (sincronizzazione, applicazione), i
> coding agent (MCP), l'export HTML, Git e le migrazioni Flyway (`open-schema migrate`).
> [SQLite](#sqlite) richiede la versione 0.1.5. L'output per MySQL/MariaDB è previsto. L'interfaccia è in inglese, italiano, spagnolo, francese, tedesco e olandese:
> parte in inglese, e la lingua che scegli resta ([i nomi in italiano](#interface-names)).

<!-- Install @579af5cd73 -->
## Installazione

**macOS** (Apple Silicon e Intel) e **Linux** (x86_64), in un terminale:

[[1]]

**Windows**, in PowerShell:

[[2]]

Scaricano l'ultima versione, controllano che sia integra e la installano, senza diritti di amministratore;
rieseguili per reinstallarla. Se vuoi, prima leggili: [install.sh](install.sh), [install.ps1](install.ps1).

I pacchetti che scaricano sono nella
[pagina delle versioni](https://github.com/mattia33011/open-schema/releases/latest), creati da GitHub a partire
da questo codice.

La versione è nella barra di stato. All'avvio l'app chiede a GitHub se ne esiste una più nuova (non invia
nulla su di te o sul tuo Progetto) e propone di installarla; *Controlla aggiornamenti* nel menu "…" fa lo
stesso su richiesta. Si installano solo pacchetti firmati con la chiave del progetto.

<!-- Editing @2e3f3ea1b2 -->
## Modificare il modello

- **Diagrammi.** *Tutte le tabelle* mostra ogni tabella; gli altri diagrammi (in cartelle) mostrano le tabelle
  che ci metti. Raggruppa le tabelle in aree colorate (Maiusc+clic, poi *Crea area*), aggiungi note, scegli se
  vedere colonne, chiavi o solo nomi, disponi in automatico (*Disponi*), esporta in PNG o SVG. Da lontano le
  tabelle diventano schede con un nome leggibile.
- **Chiavi trascinando.** Trascina il punto di una colonna su una colonna chiave primaria o unica di un'altra
  tabella, o sulla sua intestazione, e scegli la relazione: **N:1** (la chiave esterna sulla tabella
  trascinata), **1:1** (con anche un `UNIQUE`) o **1:N** (la chiave esterna sull'altra tabella;
  sull'intestazione si crea una colonna nuova). La cardinalità non viene salvata: una chiave esterna le cui
  colonne sono già uniche è 1:1. Gli archi la mostrano (zampa di gallina), insieme al fatto che la chiave sia
  facoltativa (nullable); passa da 1:1 a N:1 dal menu del tasto destro sull'arco o dall'ispettore.
- **Tasto destro** sul canvas, su una tabella, un arco, un'area o una nota per vedere le azioni.
- **Aspetto.** Tema scuro o chiaro, dal menu "…".
- **Lint.** Tipi sconosciuti (con un tipo PostgreSQL suggerito), riferimenti mancanti, tipi diversi nelle
  chiavi esterne, nomi duplicati, tabelle senza chiave o commento, chiavi esterne senza indice, indici
  ridondanti, viste rimaste su una tabella rinominata, e altro. I livelli stanno in `open-schema.yaml`:

  [[1]]

  `-- @lint-ignore <regola> [motivo]` sopra una tabella o una colonna spegne una regola in quel punto.
- **Trova utilizzi.** L'ispettore elenca chi usa una tabella: chiavi esterne, indici, check, trigger, viste e
  possibili usi nelle funzioni. Se rinomini o elimini una tabella usata da viste o funzioni, prima le vedi
  elencate: restano come sono scritte e vanno aggiornate a mano.
- **Documentazione.** Una vista *Documentazione* con un indice, la copertura di tabelle e colonne commentate, e
  pagine i cui commenti si modificano sul posto; è anche una scheda dell'ispettore.
- **Ctrl+K** salta a qualsiasi tabella o colonna.

<!-- Import @d2e1f8914b -->
## Importare

- **Modelli DbSchema.** *Importa da DbSchema*, nella schermata iniziale, trasforma un modello PostgreSQL `.dbs`
  in un nuovo Progetto: tabelle, chiavi, indici, viste, funzioni, trigger e tipi diventano SQL dello schema; i
  diagrammi mantengono cartelle, gruppi (aree), note, colonne visibili e script salvati. Un report elenca ciò
  che non ha un equivalente in PostgreSQL. I modelli Cassandra non sono supportati.
- **DDL da altri database.** Il DDL di MySQL, MariaDB, SQL Server e SQLite viene convertito in PostgreSQL:
  incollalo o trascina un file `.sql` sul diagramma, oppure usa *Importa DDL* nel menu "…" per vedere sorgente
  e risultato affiancati. Ogni istruzione è segnata come esatta, approssimata o non convertita, con il motivo;
  i nomi diventano minuscoli (come PostgreSQL si aspetta dai nomi senza virgolette); per alcune mancanze c'è
  un'alternativa che puoi accettare (un indice GIN per `FULLTEXT`, un trigger per
  `ON UPDATE CURRENT_TIMESTAMP`). Le tabelle il cui nome è già nel Progetto si importano con un altro nome,
  oppure sostituiscono, estendono o saltano quella esistente. Trigger e procedure non vengono convertiti.
  L'importazione è un solo passo, che puoi annullare.

<!-- Databases (PostgreSQL) @06c1f27685 -->
## Database (PostgreSQL)

- **I datasource** sono personali: `datasources.yaml` nella tua cartella di configurazione
  (`~/.config/open-schema/` su Linux, `~/Library/Application Support/open-schema/` su macOS,
  `%APPDATA%\open-schema\` su Windows), mai nel Progetto. Ognuno ha host, porta, database, utente, modalità SSL
  (da `disable` a `verify-full`, predefinita `prefer`), un tunnel SSH facoltativo con l'`ssh` del sistema (solo
  host già noti), `read_only`, `ai_access`, `role_map`, `ignore_owner`, `ignore_grants` e filtri
  `include`/`exclude` su `schema.tabella`.
- **Le password** arrivano dal portachiavi del sistema (salvate dall'app), da `~/.pgpass` o da
  `OPEN_SCHEMA_PASSWORD_<ID>`. Non vengono mai scritte in un file, mostrate, registrate nei log o date agli
  agenti.
- **Gli ambienti** (`dev`, `test`, `prod`, salvo che `open-schema.yaml` ne elenchi altri) appartengono al
  Progetto; ognuno vi collega i propri datasource (`.open-schema/targets.yaml`, locale). *Gestisci ambienti…* nel
  menu dell'ambiente li aggiunge, rinomina, colora, protegge e collega. Un ambiente protetto
  (e un datasource senza ambiente) chiede di scrivere il nome del database prima di applicare.
- **Sincronizza** chiede la direzione. *Importa nel Progetto dal database* legge il database (sempre in una
  transazione `READ ONLY`) e importa ciò che è cambiato lì dall'ultimo allineamento. *Importa nel database dal
  Progetto* (Applica) mostra ciò che è cambiato nel Progetto come script di migrazione, con le istruzioni che
  perdono dati evidenziate e contate, e lo esegue in una sola transazione, con il risultato di ogni istruzione.
  Nulla cambia finché non confermi l'ultimo passo. Se qualcosa è cambiato da entrambe le parti è un conflitto,
  mostrato in entrambe: tieni il Progetto, prendi il database, o lascialo per ora. Le rinomine `@prior`
  diventano `RENAME`, mai un drop seguito da un add. L'ultimo allineamento è in `.open-schema/baseline/`.
- **Due connessioni.** Il confronto, il piano e Leggi dati usano una sessione che PostgreSQL stesso tiene in sola
  lettura. Quella che scrive si apre solo quando confermi, e si chiude alla fine; va al database che è stato
  confrontato, anche se intanto il datasource è stato modificato.
- **Leggi dati** (tasto destro su una tabella) mostra alcune righe, 5 se non cambi nulla, con una condizione SQL
  facoltativa: anche questo in sola lettura.
- I GRANT sono gestiti solo con `manage_grants: true`, e solo sulle tabelle che hanno righe `GRANT`: uno rimosso
  diventa un `REVOKE`, confermato come ogni passo distruttivo. Senza, non sono mai una differenza, e una vista che
  Applica deve creare di nuovo riottiene i suoi. `open-schema migrate` non può conoscerli: il suo file dice quali
  viste li perdono.
- **Le policy, la sicurezza delle righe, le regole e le statistiche** (dalla versione 0.2.0) sono confrontate una per
  una, come parti della loro tabella, e scritte nel suo file; le regole di una vista sono nel file della vista.
  Eliminarne una, o disattivare la sicurezza, si conferma come ogni passo distruttivo. Una policy o una regola che usa
  ciò che cambia, come una colonna con un nuovo tipo, viene eliminata prima e ricreata dopo, nella stessa transazione.
  Anche un trigger o una regola disattivati (`ALTER TABLE … DISABLE TRIGGER`) sono confrontati, e restano disattivati
  quando vengono ricreati; disattivarne uno si conferma. I commenti di tutti questi, delle
  sequenze, degli indici e dei vincoli sono confrontati con loro.
- **Il nome di un `NOT NULL`** (dalla versione 0.2.0) viene letto da PostgreSQL 18, che lo conserva, tranne quando è
  quello che PostgreSQL dà da solo. È una differenza solo quando sia il Progetto sia il database ne hanno uno.
- **L'indice di una partizione con un nome tutto suo** (dalla versione 0.2.0) è scritto nel file della partizione, come
  ogni indice: `CREATE INDEX my_name ON orders_2026 (customer_id);`. Quando è uguale a uno della tabella partizionata,
  ne è un pezzo. Come sopra, il nome è una differenza solo quando lo hanno entrambi.

<!-- SQLite @1f99b463ba -->
## SQLite

Dalla versione 0.1.5. Fino alla 0.1.4 l'app apre un Progetto SQLite come se fosse PostgreSQL: aggiorna prima di
condividerne uno.

- **Un Progetto per SQLite.** *Nuovo Progetto* chiede il database. I file sono scritti nell'SQL di SQLite, in
  `schema/main/`: `STRICT`, `WITHOUT ROWID`, `AUTOINCREMENT`, `COLLATE` e `ON CONFLICT` vengono conservati,
  confrontati e mostrati. Si cambiano nel file SQL. Le tabelle virtuali restano come testo.
- **Commenti.** SQLite non li ha, quindi restano nel Progetto, sulla riga sopra la tabella o la colonna:
  `-- @comment Come sulla copertina.` I commenti `--` nel testo del database non vengono importati.
- **I datasource** hanno un `path`, assoluto o che inizia con `~/`, al posto di host, utente e password. L'app crea
  un file nuovo e vuoto solo quando lo chiedi: un percorso che non esiste è un errore.
- **Applica** lavora sempre in una sola transazione. Ciò che SQLite non può cambiare sul posto si fa ricostruendo la
  tabella con le sue righe, gli indici e i trigger. Prima vedi perché, quante righe vengono copiate e quanti
  commenti `--` escono dal database.
- **Prima le righe.** Le righe che violano una nuova regola (un `NOT NULL`, una chiave unica, una chiave esterna)
  fermano Applica prima che cominci, e puoi aprirle. I valori che cambierebbero con un nuovo tipo vengono contati e
  confermati.
- **Backup.** Prima di ricostruire una tabella o di perdere dati, il database viene copiato accanto a sé stesso, come
  `shop.backup-<data>.db`. Puoi disattivarlo (`--no-backup` dalla riga di comando). I backup non vengono mai
  cancellati.
- **Controlli prima del commit.** Le righe sono quante erano, nessuna chiave esterna è violata in più, viste e
  trigger funzionano ancora. Se uno non passa, tutto viene annullato.
- **Le migrazioni Flyway** (dalla versione 0.2.0) funzionano in modo un po' diverso: vedi [Flyway e SQLite](#flyway-migrations).
- **Non disponibili:** la conversione di DDL da altri database, le statistiche d'uso, e ciò
  che SQLite non ha (schemi, proprietari, privilegi).

<!-- Coding agents @6f5a221f55 -->
## Coding agent

- **Collega coding agent** aggiunge il server MCP `open-schema` alla configurazione del Progetto per Claude Code,
  Codex, Gemini CLI, Cursor, opencode e GitHub Copilot (`.mcp.json`, `.codex/config.toml`,
  `.gemini/settings.json`, `.cursor/mcp.json`, `opencode.json`) e una sezione in `AGENTS.md`. Vedi ogni file
  prima che venga scritto; i file malformati e le tue configurazioni personali non vengono mai toccati.
  **Scollega** toglie ciò che è stato aggiunto.
- Il **server MCP** (`open-schema mcp`) legge e modifica il modello con le stesse operazioni dell'app:
  `overview`, `describe`, `search`, `usages`, `validate`, `ddl`, `compatibility`, `review_status`, `edit`,
  `diagram_edit` e, sui datasource con `ai_access: true`, quelle di sola lettura `compare`, `plan` e `stats`
  (attività delle tabelle, indici non usati, `pg_stat_statements`). Non può applicare modifiche a un database,
  accettare revisioni, vedere credenziali o eseguire Git.
- **Revisione.** Ogni modifica non fatta nell'app (da un agente con MCP, o modificando i file) è segnata con
  `-- @ai <origine> <ora>` sull'oggetto più piccolo che ha toccato (`ai:` nei diagrammi) ed elencata nel
  pannello **Agente**, raggruppata per tabella e con il suo diff, finché non la accetti o la rifiuti. Il
  diagramma segna le tabelle modificate, e una barra le percorre una alla volta. Le modifiche che arrivano con
  un pull o un checkout di Git non vengono segnate.
- **In lettura.** Le tabelle che un agente chiede al server MCP vengono evidenziate sul diagramma per qualche
  secondo. I file che apre da solo, senza il server MCP, non si vedono.
- Il pannello **Agente** (a destra o in basso) lavora su tutto il Progetto: avvia nella cartella del Progetto gli
  agenti che trova nel PATH, o una semplice shell.
- **Analizza** (con un agente collegato) apre l'agente nel pannello Agente e gli chiede come migliorare le
  prestazioni del diagramma sullo schermo, di tutto il Progetto o di una tabella (tasto destro): indici, chiavi,
  tipi. Prima riferisce, e cambia il modello solo quando sei d'accordo, con `edit`, così le modifiche finiscono
  nella revisione. La stessa richiesta è il prompt MCP `analyze`.

<!-- Documentation export @5cf041f101 -->
## Esportare la documentazione

Nella vista Documentazione, **Esporta HTML** (o `open-schema docs --out <file>` in CI) scrive un solo file HTML
che funziona offline: le pagine della documentazione più ogni diagramma, in sola lettura, con le posizioni
salvate. Dal Progetto escono solo struttura, commenti e disposizione: annotazioni (`@flag`, `@note`, `@ai`),
proprietari delle tabelle, segni AI, ambienti e `.open-schema/` restano fuori, e il testo del modello è sempre
mostrato come testo, mai come markup. Un modello da 500 tabelle pesa circa 2 MB e si apre in circa un secondo.

<!-- Git @1cbefa856a -->
## Git

Il menu **Git** usa il `git` del tuo sistema e non gestisce mai credenziali: succede ciò che il tuo Git è
configurato per fare (credential helper, ssh agent). Servono Git nel PATH, un repository e
`user.name`/`user.email`; altrimenti ti dice solo che cosa manca (e può eseguire `git init`). Scegli **Clona da
Git** nella schermata iniziale per aprire un repository.

- L'app esegue un fetch in background quando si apre un Progetto; un banner propone **Pull** quando il remoto ha
  novità. Un pull non sovrascrive mai in silenzio: se ci sono modifiche locali ti chiede di farne il commit o di
  metterle da parte (stash, riapplicate dopo il pull).
- I conflitti si risolvono file per file: la tua versione, la loro, o il tuo strumento di merge di Git.
  Concludere o annullare il merge è sempre una tua scelta.
- **Commit e push** propone un messaggio in inglese ricavato dal diff semantico del modello (modificabile). Se ci
  sono ancora modifiche da rivedere avvisa, e aggiunge `AI-Assisted: <agenti>` quando le ha fatte un agente MCP.
  Un push rifiutato propone un pull e un nuovo tentativo.
- **Confronta con** mostra le differenze del modello con un ramo o un commit, in sola lettura.

Unire il modello oggetto per oggetto, le pull request di GitHub e la gestione delle credenziali non fanno parte
dell'app.

<!-- Command line @cc0f32edfd -->
## Riga di comando

Il programma dell'app è anche il comando `open-schema` (l'app può installarlo nel PATH):

[[1]]

`--json` stampa un output leggibile dalle macchine, `--project <dir>` sceglie il Progetto (se manca, la cartella
più vicina, risalendo, che contiene `open-schema.yaml`). Codici di uscita: 0 ok, 1 trovato qualcosa, 2 uso
sbagliato, 3 errore di esecuzione o di connessione. `apply` rifiuta i datasource `read_only` e, senza
`--allow-destructive`, ogni piano che elimina dati. Su SQLite fa prima un backup, a meno che non passi
`--no-backup`.

<!-- Flyway migrations @35f8ab024b -->
## Migrazioni Flyway

`open-schema migrate` scrive i file di migrazione Flyway a partire dal Progetto. Scrive solo file, tranne che
`--from-env` legge il database di quell'ambiente.

- **File.** `migrations/V<YYYYMMDDHHMM>__<desc>.sql` per ogni modifica. Viste, funzioni e trigger sono file
  ripetibili, `R__<NN>_<schema>.<nome>.sql`, con un numero `NN` che mantiene l'ordine delle dipendenze (funzioni
  00, viste da 10 in su per profondità, privilegi delle viste 80, trigger 90). Flyway esegue i file ripetibili dopo quelli versionati.
- **Fuori transazione.** I passi che non possono starci (come `CREATE INDEX CONCURRENTLY`) vanno in un file a
  parte, `V…__<desc>_outside_tx.sql`, con un file `.conf` che contiene `executeInTransaction=false`.
- **Cartella.** `migrations/`, oppure `flyway: { dir: db/migration }` in `open-schema.yaml`. Deve essere una
  cartella relativa dentro il Progetto, senza `..` e senza link simbolici (uscita 2).
- **Prima volta: `--baseline`.** Scrive `V…__baseline.sql` (tutto lo schema) e i file ripetibili. Se la cartella
  ha già migrazioni `V` viene rifiutato: aggiungi `--force` per una nuova baseline.
- **Volte successive.** Si scrive solo la differenza. Il punto di partenza è l'intestazione
  `-- open-schema: from <commit>` dell'ultima migrazione `V`, oppure `--from <ref>` (un riferimento Git), oppure
  `--from-env <env>` (il database reale di quell'ambiente, letto come fa `plan --env`).
- **Prima il commit.** In un repository Git i file del Progetto devono essere in un commit (uscita 1).
- **Le rinomine** si dichiarano con `-- @prior <nome vecchio>` sopra l'oggetto. Una rinomina non dichiarata non
  viene indovinata: il comando si ferma (uscita 1).
- **Le modifiche distruttive** (drop, perdita di dati) fermano il comando (uscita 1) se non passi
  `--allow-destructive`; il passo viene allora segnato nel file con `-- DESTRUCTIVE: …`.
- **File superati.** I file `R__` di oggetti rimossi, o il cui numero è cambiato, vengono eliminati da `migrate`.
  Non eliminare a mano i file `R__` generati.
- **Opzioni.** `--desc <testo>` dà il nome al file (predefinito `schema_changes`). `--json` stampa
  `{"written", "deleted", "from", "to"}`. Senza `--json` stampa ogni file scritto o eliminato, o dice che nulla è
  cambiato (i messaggi sono nella lingua scelta nell'app, o in `OPEN_SCHEMA_LANG`: `en`, `it`, `es`, `fr`,
  `de`, `nl`).
- **Codici di uscita.** 0 scritto o nulla da fare · 1 bloccato (Progetto senza commit, rinomina non dichiarata,
  modifica distruttiva, `--baseline` su migrazioni esistenti) · 2 uso sbagliato, nessun punto di partenza,
  riferimento sconosciuto o cartella non sicura · 3 errore di esecuzione o di connessione.
- **SQLite** (dalla versione 0.2.0). Tutto è in file versionati, anche viste e trigger. Una migrazione che ricostruisce una tabella, o ne
  elimina una, gira fuori dalla transazione di Flyway (ha un file `.conf`) con un suo punto di ripristino e i
  controlli sulle righe: se uno non passa non cambia nulla, e può girare di nuovo dopo che hai corretto le righe.
  Flyway non fa backup: fallo prima. Un file così lascia `foreign_keys` attivo, per i file che girano dopo di lui
  sulla stessa connessione. Escludi `flyway_schema_history` nel datasource, così il confronto non lo mostra.
- **Non supportati.** Liquibase e le migrazioni di annullamento di Flyway (`U__`).
- **Limiti noti.** Una vista modificata viene eliminata nel file versionato e ricreata dal suo file `R__`; anche
  le viste che la leggono vengono ricostruite. Le funzioni usate dai valori predefiniti o dai check delle tabelle
  non sono ripetibili: vanno nei file versionati, prima delle tabelle.

Eseguirle con Flyway (l'immagine usata nei test del progetto):

[[1]]

Mantieni `-postgresql.transactional.lock=false` ogni volta che c'è un file `.conf`: altrimenti la connessione di
Flyway stessa tiene un blocco e `CREATE INDEX CONCURRENTLY` aspetta per sempre. Flyway applica prima i file
versionati, poi quelli ripetibili.

<!-- A Project @f0d0ea8022 -->
## Com'è fatto un Progetto

[[1]]

`dialect` è l'SQL in cui sono scritti i file dello schema, fissato quando il Progetto viene creato; un Progetto che
non lo dice è PostgreSQL. I valori sono `postgres` e `sqlite`; ogni altro viene rifiutato.

Puoi scrivere SQL a mano o incollare un `pg_dump` in qualsiasi file sotto `schema/`: quando l'app salva, ogni
oggetto si sposta nel suo file canonico. I metadati che l'SQL non può esprimere stanno in annotazioni, sulla riga
sopra l'oggetto:

[[2]]

L'app non riscrive mai un file che non riesce a leggere: segnala l'errore e lo lascia com'è.

<!-- Interface names @833f4e0375 -->
## Nomi dell'interfaccia

| Inglese | Italiano |
| --- | --- |
| Check for updates | Controlla aggiornamenti |
| All tables | Tutte le tabelle |
| Create area, Arrange | Crea area, Disponi |
| Documentation, Export HTML | Documentazione, Esporta HTML |
| Import from DbSchema, Import DDL | Importa da DbSchema, Importa DDL |
| Synchronize | Sincronizza |
| Into the Project | Importa nel Progetto dal database |
| Into the database (apply) | Importa nel database dal Progetto (Applica) |
| Read data | Leggi dati |
| Connect coding agent, Disconnect | Collega coding agent, Scollega |
| Agent, Being read, Analyze | Agente, In lettura, Analizza |
| Accept, Reject | Accetta, Rifiuta |
| Clone from Git, Commit and push, Compare with | Clona da Git, Commit e push, Confronta con |

<!-- Build and run @2427e2cc02 -->
## Compilare e avviare

Requisiti: Rust 1.90+, Node 22+, un compilatore C e libclang (per `pg_query`), e i
[prerequisiti di Tauri](https://tauri.app/start/prerequisites/) per il tuo sistema.

[[1]]

<!-- Tests @5f07f30f9f -->
## Test

[[1]]

Le fixture in `fixtures/` (uno schema sintetico `shop`, Pagila, AdventureWorks) vengono aperte, controllate
perché siano canoniche e applicate a un PostgreSQL 18 vuoto in Docker. `examples/` contiene quattro piccoli Progetti
(`library`, `clinic`, `school`, e `recipes` per SQLite) da aprire nell'app; anche questi vengono controllati perché siano canonici.

<!-- Releasing @aba7dd1244 -->
## Rilasciare una versione

Imposta la versione in `app/src-tauri/tauri.conf.json`, `app/package.json` e nei crate, scrivi
`docs/release-notes.md` e le sue traduzioni (`release-notes.it.md`, …: l'app le mostra prima di un aggiornamento, un
test controlla che abbiano le stesse voci), invia il tag `v<versione>`. Il workflow *Release* crea gli installer e il manifesto degli
aggiornamenti in una bozza, da controllare e pubblicare a mano: da quel momento le app installate la vedono. Servono
i segreti `TAURI_SIGNING_PRIVATE_KEY` e `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`; senza quella chiave le app installate
non si possono più aggiornare, quindi conservane una copia.

<!-- License @4b4bb30942 -->
## Licenza

[Apache-2.0](LICENSE). Le fixture dei test mantengono le proprie licenze: Pagila (PostgreSQL License,
`fixtures/pagila/LICENSE.txt`) e AdventureWorks for Postgres (MIT, `fixtures/adventureworks/LICENSE`).
