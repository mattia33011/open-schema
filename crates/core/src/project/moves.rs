//! Where the content of each file goes in a save. From names alone a dropped table looks the same as
//! a renamed one, so each table and diagram has an identity, which follows it through the edits and in
//! the files. What was changed without saying how is in doubt.

use crate::dialect::Dialect;
use crate::model::{QName, Schema};
use crate::sql::read::Item;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

/// Which table or diagram it is, whatever its name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Id<K> {
    /// The one that had this name when the Project was opened.
    First(K),
    New(u64),
}

impl<K> Id<K> {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Id::New(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// The identities of the objects one step added, removed or changed, before and after it.
pub(crate) type StepIds<K> = BTreeMap<K, (Option<Id<K>>, Option<Id<K>>)>;

#[derive(Clone, Debug)]
pub(crate) struct Track<K> {
    /// What each name of the Project holds; `First` of the name if not listed.
    now: BTreeMap<K, Id<K>>,
    /// What each name in a file on disk holds; `First` of the name if not listed.
    disk: BTreeMap<(String, K), Id<K>>,
    /// Dropped on purpose.
    gone: BTreeSet<Id<K>>,
}

impl<K> Default for Track<K> {
    fn default() -> Self {
        Self { now: BTreeMap::new(), disk: BTreeMap::new(), gone: BTreeSet::new() }
    }
}

impl<K: Ord + Clone> Track<K> {
    pub fn id(&self, name: &K) -> Id<K> {
        self.now.get(name).cloned().unwrap_or_else(|| Id::First(name.clone()))
    }

    fn on_disk(&self, path: &str, name: &K) -> Id<K> {
        self.disk.get(&(path.to_string(), name.clone())).cloned().unwrap_or_else(|| Id::First(name.clone()))
    }

    pub fn create(&mut self, name: &K) {
        self.now.insert(name.clone(), Id::new());
    }

    pub fn drop_it(&mut self, name: &K) {
        self.gone.insert(self.id(name));
        self.now.remove(name);
    }

    pub fn rename(&mut self, from: &K, to: &K) {
        let id = self.id(from);
        self.now.remove(from);
        self.now.insert(to.clone(), id);
    }

    /// A Reject took away or put back these names. If it only took away, they are dropped; otherwise
    /// it may have renamed them, and which one became which is not known.
    pub fn rejected(&mut self, removed: &[K], added: &[K]) {
        for name in removed {
            if added.is_empty() {
                self.drop_it(name);
            } else {
                self.now.remove(name);
            }
        }
        for name in added {
            self.unsure(name);
            self.create(name);
        }
    }

    /// What the disk has under `name` may be needed again.
    fn unsure(&mut self, name: &K) {
        self.gone.remove(&Id::First(name.clone()));
        for id in self.disk.iter().filter(|((_, n), _)| n == name).map(|(_, id)| id) {
            self.gone.remove(id);
        }
    }

    /// Undo or redo of a step: the names `names` get back the identities on the side `backwards`.
    pub fn swap(&mut self, step: &StepIds<K>, backwards: bool) {
        let side = |ids: &(Option<Id<K>>, Option<Id<K>>), first: bool| if first { ids.0.clone() } else { ids.1.clone() };
        // A reload may have given a table another identity since: the one it has now counts.
        let current: Vec<(Option<Id<K>>, Id<K>)> = step.iter().filter(|(_, ids)| side(ids, !backwards).is_some()).map(|(name, ids)| (side(ids, !backwards), self.id(name))).collect();
        let next: Vec<(K, Id<K>)> = step
            .iter()
            .filter_map(|(name, ids)| side(ids, backwards).map(|id| (name.clone(), id)))
            .map(|(name, id)| {
                let id = current.iter().find(|(then, _)| then.as_ref() == Some(&id)).map_or(id, |(_, now)| now.clone());
                (name, id)
            })
            .collect();
        step.keys().for_each(|name| _ = self.now.remove(name));
        self.gone.extend(current.into_iter().map(|(_, id)| id));
        for (name, id) in next {
            let id = if self.now.values().any(|held| *held == id) { Id::new() } else { id };
            self.gone.remove(&id);
            self.now.insert(name, id);
        }
    }

    /// The name of `id` in the Project, if it is still there.
    fn holder(&self, id: &Id<K>, present: impl Fn(&K) -> bool) -> Option<K> {
        if let Some((name, _)) = self.now.iter().find(|(name, held)| *held == id && present(name)) {
            return Some(name.clone());
        }
        match id {
            Id::First(name) if !self.now.contains_key(name) && present(name) => Some(name.clone()),
            _ => None,
        }
    }

    /// `path` was written with these names in it.
    fn written(&mut self, path: &str, names: impl IntoIterator<Item = K>) {
        for name in names {
            let id = self.id(&name);
            self.disk.insert((path.to_string(), name), id);
        }
    }

    fn file_renamed(&mut self, old: &str, new: &str) {
        let moved: Vec<(String, K)> = self.disk.keys().filter(|(p, _)| p == old).cloned().collect();
        for key in moved {
            if let Some(id) = self.disk.remove(&key) {
                self.disk.insert((new.to_string(), key.1), id);
            }
        }
    }

    /// The names whose content is not known to be in a file.
    fn unwritten(&self) -> Vec<K> {
        self.now.iter().filter(|(_, id)| matches!(id, Id::New(_)) && !self.disk.values().any(|d| d == *id)).map(|(name, _)| name.clone()).collect()
    }

    /// The Project was read again from the files; `files(name)` are those that have the name.
    fn reread(&mut self, present: impl Fn(&K) -> bool, files: impl Fn(&K) -> Vec<String>) {
        let ids = self.now.values().chain(self.disk.values()).chain(&self.gone);
        let mut names: BTreeSet<K> = ids.filter_map(|id| if let Id::First(name) = id { Some(name.clone()) } else { None }).collect();
        names.extend(self.now.keys().chain(self.disk.keys().map(|(_, name)| name)).cloned());
        self.now.clear();
        for name in names.into_iter().filter(|n| present(n)) {
            let files = files(&name);
            // One name in several files, or one table under two names: they are told apart from now on.
            let id = match &files[..] {
                [file] => Some(self.on_disk(file, &name)).filter(|id| !self.now.values().any(|held| held == id)),
                _ => None,
            };
            let id = id.unwrap_or_else(Id::new);
            for file in &files {
                self.disk.insert((file.clone(), name.clone()), if files.len() == 1 { id.clone() } else { Id::new() });
            }
            self.gone.remove(&id);
            self.now.insert(name, id);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Moves {
    pub tables: Track<QName>,
    pub diagrams: Track<String>,
}

impl Moves {
    /// `path` was written with `content`, as rendered from the Project.
    pub fn written(&mut self, dialect: Dialect, path: &str, content: &str) {
        if path.ends_with(".sql") {
            self.tables.written(path, objects(dialect, content).unwrap_or_default().tables);
        } else {
            self.diagrams.written(path, [path.to_string()]);
        }
    }

    pub fn file_renamed(&mut self, old: &str, new: &str) {
        if old.ends_with(".sql") {
            return self.tables.file_renamed(old, new);
        }
        // The name of a diagram is its path: the content under the new one is the old diagram.
        let id = self.diagrams.on_disk(old, &old.to_string());
        self.diagrams.disk.insert((new.to_string(), new.to_string()), id);
    }

    /// The Project was read again from the files, after a save.
    pub fn reread(&mut self, schema: &Schema, diagrams: &BTreeSet<String>, on_disk: &BTreeMap<String, String>) {
        let texts: Vec<(&String, String, OnceCell<BTreeSet<QName>>)> = on_disk.iter().filter(|(p, _)| p.ends_with(".sql")).map(|(p, sql)| (p, sql.to_lowercase(), OnceCell::new())).collect();
        self.tables.reread(
            |t| schema.tables.contains_key(t),
            |t| {
                let name = t.name.to_lowercase().replace('"', "\"\"");
                let has = |(path, sql, tables): &&(&String, String, OnceCell<BTreeSet<QName>>)| sql.contains(&name) && tables.get_or_init(|| objects(schema.dialect, &on_disk[*path]).unwrap_or_default().tables).contains(t);
                texts.iter().filter(has).map(|(path, ..)| path.to_string()).collect()
            },
        );
        self.diagrams.reread(|d| diagrams.contains(d), |d| vec![d.clone()]);
    }
}

/// What a file stops holding when it is rewritten or deleted.
#[derive(Default)]
pub(super) struct Leaving {
    /// Something leaves the file.
    pub any: bool,
    /// Something leaves that was not dropped and is in no other file, as far as can be told.
    pub doubt: bool,
    /// The files that must be on disk before this one gives up its content.
    pub needs: BTreeSet<String>,
}

impl Leaving {
    fn moved(&mut self, to: Option<&BTreeSet<String>>) {
        self.any = true;
        match to {
            Some(files) => self.needs.extend(files.iter().cloned()),
            None => self.doubt = true,
        }
    }
}

#[derive(Default)]
struct Objects {
    tables: BTreeSet<QName>,
    others: BTreeSet<String>,
}

fn objects(dialect: Dialect, sql: &str) -> Option<Objects> {
    let (schema, _) = dialect.language().ok()?.read("", sql).ok()?;
    // Views, functions and types are known by name, so that editing one does not count.
    let others = schema.opaque.iter().map(|o| match &o.name {
        Some(n) if matches!(o.kind.as_str(), "view" | "function" | "type") => format!("{} {n}", o.kind),
        _ => o.sql.clone(),
    });
    let others = others.collect();
    Some(Objects { tables: schema.tables.into_keys().collect(), others })
}

/// `text` without the statements of the tables in it that were dropped, for a file that has to be
/// kept for its other content. `None` when nothing was dropped or the cut would change anything else.
pub(super) fn without_dropped(schema: &Schema, moves: &Moves, path: &str, text: &str) -> Option<String> {
    let lang = schema.dialect.language().ok()?;
    let text = super::without_mark(text);
    let (stmts, _) = lang.parse(text).ok()?;
    let mut before = lang.assemble(vec![(String::new(), stmts.clone())]).0;
    let kept_as_text = |t: &QName| schema.opaque.iter().any(|o| o.kind.starts_with("table") && o.name.as_ref() == Some(t));
    let dropped = |t: &QName| {
        let id = moves.tables.on_disk(path, t);
        moves.tables.gone.contains(&id) && moves.tables.holder(&id, |n| schema.tables.contains_key(n)).is_none()
    };
    let gone: BTreeSet<QName> = before.tables.keys().filter(|t| dropped(t) && !kept_as_text(t)).cloned().collect();
    if gone.is_empty() {
        return None;
    }
    let (mut out, mut at) = (String::new(), 0);
    for stmt in &stmts {
        let start = at + text[at..].find(&stmt.sql)?;
        let mut end = start + stmt.sql.len();
        let of_gone = match &stmt.item {
            Item::Table(t) => gone.contains(&t.name),
            Item::Constraint { table, .. }
            | Item::ForeignKey { table, .. }
            | Item::Index { table, .. }
            | Item::TableComment { table, .. }
            | Item::ColumnComment { table, .. }
            | Item::Owner { table, .. }
            | Item::Several { table, .. }
            | Item::Column { table, .. } => gone.contains(table),
            Item::Opaque { .. } => false,
        };
        if of_gone {
            // Its annotations go too, or they would pass to the next statement.
            out.extend(text[at..start].split_inclusive('\n').filter(|l| !l.trim_start().trim_start_matches('-').trim_start().starts_with('@')));
            let rest = text[end..].trim_start();
            if let Some(after) = rest.strip_prefix(';') {
                end = text.len() - after.len();
            }
        } else {
            out.push_str(&text[at..end]);
        }
        at = end;
    }
    out.push_str(&text[at..]);

    let after = lang.read("", &out).ok()?.0;
    before.tables.retain(|t, _| !gone.contains(t));
    let others = |s: &Schema| s.opaque.iter().map(|o| (o.sql.clone(), o.annotations.clone())).collect::<Vec<_>>();
    (before.tables == after.tables && others(&before) == others(&after)).then_some(out)
}

/// The files that hold each table, and each object kept as text.
type Homes = (BTreeMap<QName, BTreeSet<String>>, BTreeMap<String, BTreeSet<String>>);

/// The files a save renders, and which of them holds each table and object.
pub(super) struct Rendered<'a> {
    dialect: Dialect,
    pub files: &'a BTreeMap<String, String>,
    /// Read only when something moves: it means parsing every file.
    homes: OnceCell<Homes>,
}

impl<'a> Rendered<'a> {
    pub fn new(dialect: Dialect, files: &'a BTreeMap<String, String>) -> Self {
        Self { dialect, files, homes: OnceCell::new() }
    }

    fn homes(&self) -> &Homes {
        self.homes.get_or_init(|| {
            let (mut tables, mut others) = (BTreeMap::<_, BTreeSet<_>>::new(), BTreeMap::<_, BTreeSet<_>>::new());
            for (path, content) in self.files.iter().filter(|(p, _)| p.ends_with(".sql")) {
                let found = objects(self.dialect, content).unwrap_or_default();
                found.tables.into_iter().for_each(|t| _ = tables.entry(t).or_default().insert(path.clone()));
                found.others.into_iter().for_each(|o| _ = others.entry(o).or_default().insert(path.clone()));
            }
            (tables, others)
        })
    }

    /// Notes the names whose file already had the right content, so that nothing was written: a table
    /// dropped and created again the same, for example.
    pub fn note_unwritten(&self, moves: &mut Moves, on_disk: &BTreeMap<String, String>) {
        let current = |p: &String| on_disk.get(p) == self.files.get(p);
        for table in moves.tables.unwritten() {
            for file in self.homes().0.get(&table).into_iter().flatten().filter(|p| current(p)) {
                moves.tables.written(file, [table.clone()]);
            }
        }
        for path in moves.diagrams.unwritten().into_iter().filter(|p| self.files.contains_key(p) && current(p)) {
            moves.diagrams.written(&path.clone(), [path]);
        }
    }

    /// What leaves `path`, which holds `old` on disk, in this save.
    pub fn leaving(&self, schema: &Schema, moves: &Moves, path: &str, old: &str) -> Leaving {
        let mut out = Leaving::default();
        let new = self.files.get(path);
        if !path.ends_with(".sql") {
            // A diagram file holds one diagram, known by its path.
            let id = moves.diagrams.on_disk(path, &path.to_string());
            match moves.diagrams.holder(&id, |p| self.files.contains_key(p)) {
                Some(now) if now != path => out.moved(Some(&BTreeSet::from([now]))),
                Some(_) => {}
                None if moves.diagrams.gone.contains(&id) => out.any = true,
                None => out.moved(None),
            }
            return out;
        }
        let (Some(old), Some(new)) = (objects(self.dialect, old), new.map_or_else(|| Some(Objects::default()), |n| objects(self.dialect, n))) else {
            out.moved(None);
            return out;
        };
        for table in &old.tables {
            let id = moves.tables.on_disk(path, table);
            match moves.tables.holder(&id, |t| schema.tables.contains_key(t)) {
                Some(now) if new.tables.contains(&now) => {}
                Some(now) => out.moved(self.homes().0.get(&now)),
                None if moves.tables.gone.contains(&id) => out.any = true,
                None => out.moved(None),
            }
        }
        for object in old.others.difference(&new.others) {
            out.moved(self.homes().1.get(object));
        }
        out
    }
}
