//! A driver without a database: it keeps what it is asked, and fails where a test wants.

use crate::driver::{Answer, Driver, Ran, ReadSchema, Reader, Server, TableRows, TestReport, Writer};
use crate::secret::Password;
use open_schema_core::datasource::Datasource;
use open_schema_core::model::{QName, Schema};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct State {
    pub log: Vec<String>,
    /// What fails: a statement, `BEGIN`, `COMMIT` or `BACKUP`.
    pub fails: Vec<&'static str>,
    /// The number a query gives; the others give 0.
    pub counts: Vec<(&'static str, i64)>,
    pub schema: Schema,
}

#[derive(Clone)]
pub struct Fake {
    server: Server,
    pub state: Arc<Mutex<State>>,
}

impl Fake {
    pub fn new(state: State) -> Self {
        Fake { server: Server { version: "18.1".into(), database: "shop".into() }, state: Arc::new(Mutex::new(state)) }
    }

    pub fn log(&self) -> Vec<String> {
        self.state.lock().unwrap().log.clone()
    }

    fn does(&self, what: &str) -> Result<(), String> {
        let mut s = self.state.lock().unwrap();
        s.log.push(what.into());
        if s.fails.contains(&what) { Err(format!("no {what}")) } else { Ok(()) }
    }

    fn read_schema(&self) -> ReadSchema {
        ReadSchema { schema: self.state.lock().unwrap().schema.clone(), plain: vec![], warnings: vec![], commented: vec![] }
    }
}

impl Driver for Fake {
    fn read<'a>(&'a self, _: &'a Datasource, _: Option<&'a Password>) -> Answer<'a, Box<dyn Reader>> {
        Box::pin(async { Ok(Box::new(self.clone()) as Box<dyn Reader>) })
    }
    fn write<'a>(&'a self, _: &'a Datasource, _: Option<&'a Password>) -> Answer<'a, Box<dyn Writer>> {
        Box::pin(async { Ok(Box::new(self.clone()) as Box<dyn Writer>) })
    }
    fn test<'a>(&'a self, _: &'a Datasource, _: Option<&'a Password>) -> Answer<'a, TestReport> {
        Box::pin(async { Err("not here".into()) })
    }
}

impl Reader for Fake {
    fn server(&self) -> &Server {
        &self.server
    }
    fn schema<'a>(&'a mut self, _: &'a Datasource, _: &'a [String], _: bool) -> Answer<'a, ReadSchema> {
        Box::pin(async { Ok(self.read_schema()) })
    }
    fn rows<'a>(&'a mut self, _: &'a QName, _: &'a str, _: u32) -> Answer<'a, TableRows> {
        Box::pin(async { Err("not here".into()) })
    }
    fn counts<'a>(&'a mut self, queries: &'a [String]) -> Answer<'a, Vec<Result<i64, String>>> {
        Box::pin(async { Ok(queries.iter().map(|_| Ok(0)).collect()) })
    }
}

impl Writer for Fake {
    fn server(&self) -> &Server {
        &self.server
    }
    fn schema<'a>(&'a mut self, _: &'a Datasource, _: &'a [String], _: bool) -> Answer<'a, ReadSchema> {
        Box::pin(async { Ok(self.read_schema()) })
    }
    fn begin(&mut self) -> Answer<'_, ()> {
        Box::pin(async { self.does("BEGIN") })
    }
    fn run<'a>(&'a mut self, sql: &'a str) -> Answer<'a, Ran> {
        Box::pin(async { Ok(Ran { result: self.does(sql).map(|_| None), ms: 0, notices: vec![] }) })
    }
    fn count<'a>(&'a mut self, sql: &'a str) -> Answer<'a, i64> {
        Box::pin(async move {
            self.does(sql)?;
            Ok(self.state.lock().unwrap().counts.iter().find(|(q, _)| *q == sql).map_or(0, |(_, n)| *n))
        })
    }
    fn commit(&mut self) -> Answer<'_, ()> {
        Box::pin(async { self.does("COMMIT") })
    }
    fn rollback(&mut self) -> Answer<'_, ()> {
        Box::pin(async { self.does("ROLLBACK") })
    }
    fn backup(&mut self) -> Answer<'_, String> {
        Box::pin(async { self.does("BACKUP").map(|_| "/x/shop.bak".into()) })
    }
}
