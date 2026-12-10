//! `cargo run -p open-schema-core --example canonicalize -- <project dir>`: open and save a Project.
fn main() {
    let dir = std::env::args().nth(1).expect("project dir");
    let mut p = open_schema_core::project::Project::open(dir).unwrap();
    for i in &p.issues {
        eprintln!("{:?} {} {}: {}", i.severity, i.code, i.file.as_deref().unwrap_or(""), i.message);
    }
    let r = p.save().unwrap();
    eprintln!("written {:?}\ndeleted {:?}", r.written, r.deleted);
}
