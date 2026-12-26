//! Where the content of each file goes in a save. From names alone a dropped table looks the same as
//! a renamed one, so the edits say which is which; whatever they do not say is in doubt.

use crate::model::{QName, Schema};
use crate::sql::read::Item;
use crate::sql::{assemble, parse_file};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

/// The edits made to tables or diagrams since the disk last held the whole Project.
#[derive(Clone, Debug)]
pub(crate) struct Track<K> {
    /// Current name → name on disk of what it holds (`None`: not known to be on disk). Names not
    /// listed hold what the disk has under the same name.
    ids: BTreeMap<K, Option<K>>,
    /// Names on disk whose content was dropped on purpose.
    dropped: BTreeSet<K>,
}

impl<K> Default for Track<K> {
    fn default() -> Self {
        Self { ids: BTreeMap::new(), dropped: BTreeSet::new() }
    }
}

impl<K: Ord + Clone> Track<K> {
    fn id(&self, name: &K) -> Option<K> {
        self.ids.get(name).map_or_else(|| Some(name.clone()), Clone::clone)
    }

    pub fn create(&mut self, name: &K) {
        self.ids.insert(name.clone(), None);
    }

    pub fn drop_it(&mut self, name: &K) {
        self.dropped.extend(self.id(name));
        self.create(name);
    }

    pub fn rename(&mut self, from: &K, to: &K) {
        if from != to {
            let id = self.id(from);
            self.ids.insert(to.clone(), id);
            self.create(from);
        }
    }

    /// `name` was changed by something that does not say how (undo, redo, Reject).
    pub fn forget(&mut self, name: &K) {
        if let Some(id) = self.id(name) {
            self.dropped.remove(&id);
        }
        self.dropped.remove(name);
        self.create(name);
    }

    /// Whether `name` now holds something the disk has under another name: finding the name in a
    /// file then says nothing about what was there.
    fn taken(&self, name: &K) -> bool {
        self.ids.get(name).is_some_and(|id| id.as_ref().is_some_and(|id| id != name))
    }

    /// The current name of what the disk has as `disk`, if it is still there.
    fn holder(&self, disk: &K, present: impl Fn(&K) -> bool) -> Option<K> {
        if self.id(disk).as_ref() == Some(disk) && present(disk) {
            return Some(disk.clone());
        }
        self.ids.iter().find(|(name, id)| id.as_ref() == Some(disk) && present(name)).map(|(name, _)| name.clone())
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Moves {
    pub tables: Track<QName>,
    pub diagrams: Track<String>,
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

fn objects(sql: &str) -> Option<Objects> {
    let (schema, _): (Schema, _) = assemble(vec![(String::new(), parse_file(sql).ok()?.0)]);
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
pub(super) fn without_dropped(schema: &Schema, moves: &Moves, text: &str) -> Option<String> {
    let (stmts, _) = parse_file(text).ok()?;
    let mut before = assemble(vec![(String::new(), stmts.clone())]).0;
    let kept_as_text = |t: &QName| schema.opaque.iter().any(|o| o.kind.starts_with("table") && o.name.as_ref() == Some(t));
    let gone: BTreeSet<QName> = before.tables.keys().filter(|t| moves.tables.dropped.contains(t) && moves.tables.holder(t, |n| schema.tables.contains_key(n)).is_none() && !kept_as_text(t)).cloned().collect();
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

    let after = assemble(vec![(String::new(), parse_file(&out).ok()?.0)]).0;
    before.tables.retain(|t, _| !gone.contains(t));
    let others = |s: &Schema| s.opaque.iter().map(|o| (o.sql.clone(), o.annotations.clone())).collect::<Vec<_>>();
    (before.tables == after.tables && others(&before) == others(&after)).then_some(out)
}

/// The files that hold each table, and each object kept as text.
type Homes = (BTreeMap<QName, BTreeSet<String>>, BTreeMap<String, BTreeSet<String>>);

/// The files a save renders, and which of them holds each table and object.
pub(super) struct Rendered<'a> {
    pub files: &'a BTreeMap<String, String>,
    /// Read only when something moves: it means parsing every file.
    homes: OnceCell<Homes>,
}

impl<'a> Rendered<'a> {
    pub fn new(files: &'a BTreeMap<String, String>) -> Self {
        Self { files, homes: OnceCell::new() }
    }

    fn homes(&self) -> &Homes {
        self.homes.get_or_init(|| {
            let (mut tables, mut others) = (BTreeMap::<_, BTreeSet<_>>::new(), BTreeMap::<_, BTreeSet<_>>::new());
            for (path, content) in self.files.iter().filter(|(p, _)| p.ends_with(".sql")) {
                let found = objects(content).unwrap_or_default();
                found.tables.into_iter().for_each(|t| _ = tables.entry(t).or_default().insert(path.clone()));
                found.others.into_iter().for_each(|o| _ = others.entry(o).or_default().insert(path.clone()));
            }
            (tables, others)
        })
    }

    /// What leaves `path`, which holds `old` on disk, in this save.
    pub fn leaving(&self, schema: &Schema, moves: &Moves, path: &str, old: &str) -> Leaving {
        let mut out = Leaving::default();
        let new = self.files.get(path);
        if !path.ends_with(".sql") {
            // A diagram file holds one diagram, known by its path.
            let disk = path.to_string();
            match moves.diagrams.holder(&disk, |p| self.files.contains_key(p)) {
                Some(now) if now != disk => out.moved(Some(&BTreeSet::from([now]))),
                Some(_) => {}
                None if moves.diagrams.dropped.contains(&disk) => out.any = true,
                None if new.is_some() && !moves.diagrams.taken(&disk) => {}
                None => out.moved(None),
            }
            return out;
        }
        let (Some(old), Some(new)) = (objects(old), new.map_or_else(|| Some(Objects::default()), |n| objects(n))) else {
            out.moved(None);
            return out;
        };
        for table in &old.tables {
            match moves.tables.holder(table, |t| schema.tables.contains_key(t)) {
                Some(now) if new.tables.contains(&now) => {}
                Some(now) => out.moved(self.homes().0.get(&now)),
                None if moves.tables.dropped.contains(table) => out.any = true,
                None if new.tables.contains(table) && !moves.tables.taken(table) => {}
                None => out.moved(None),
            }
        }
        for object in old.others.difference(&new.others) {
            out.moved(self.homes().1.get(object));
        }
        out
    }
}
