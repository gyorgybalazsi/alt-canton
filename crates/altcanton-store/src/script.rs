//! The typed query layer's two halves: [`Script`], which builds one SurrealQL script out of
//! statements and bound parameters, and the conversions between the model's values and
//! SurrealDB's.
//!
//! **No value is ever written into a query's text.** [`Script::bind`] names a parameter
//! and returns its `$name`, so a contract id or a payload string cannot change what a
//! statement does, whatever it holds.

use crate::backend;
use altcanton_model::value::Value as PayloadValue;
use altcanton_model::FieldMap;
use altcanton_validation::StoreError;
use surrealdb::types::{Array, Bytes, Datetime, Number, Object, Value};

/// One SurrealQL script: its statements, in order, and the parameters they read.
pub struct Script {
    text: String,
    vars: Vec<(String, Value)>,
    statements: usize,
    transaction: bool,
}

impl Default for Script {
    fn default() -> Self { Self::new() }
}

impl Script {
    /// A script whose statements each run on their own.
    pub fn new() -> Self {
        Script { text: String::new(), vars: Vec::new(), statements: 0, transaction: false }
    }

    /// A script that runs as one transaction: it commits whole, or rolls back whole on its
    /// first failing statement, a `THROW` included.
    pub fn transaction() -> Self {
        let mut s = Self::new();
        s.transaction = true;
        s.stmt("BEGIN");
        s
    }

    /// Binds `v` and returns the `$name` a statement reads it by.
    pub fn bind(&mut self, v: impl Into<Value>) -> String {
        let name = format!("p{}", self.vars.len());
        self.vars.push((name.clone(), v.into()));
        format!("${name}")
    }

    /// Appends one statement and returns its index in the response, which is what
    /// [`surrealdb::IndexedResults::take`] reads it by. `BEGIN` is statement 0 of a
    /// transaction, and a `LET` counts as one.
    pub fn stmt(&mut self, s: impl AsRef<str>) -> usize {
        self.text.push_str(s.as_ref());
        self.text.push_str(";\n");
        self.statements += 1;
        self.statements - 1
    }

    /// `LET`s a script variable to `expr` and returns its `$name`, so later statements can
    /// read a value the script itself computed.
    pub fn let_var(&mut self, expr: impl AsRef<str>) -> String {
        let name = format!("$v{}", self.statements);
        self.stmt(format!("LET {name} = {}", expr.as_ref()));
        name
    }

    /// `THROW`s `message` when `condition` holds, which rolls the transaction back.
    pub fn throw_if(&mut self, condition: impl AsRef<str>, message: impl Into<String>) {
        let m = self.bind(Value::String(message.into()));
        self.stmt(format!("IF {} {{ THROW {m} }}", condition.as_ref()));
    }

    /// Writes the edge `from -[table]-> to`, whose id is `[from, to]`, with `fields` set
    /// on it. Idempotent: a second write of the same edge is ignored. **Never use it for
    /// `consumes`**, for the reason `schema` gives; [`Script::relate_once`] is that one.
    pub fn relate(&mut self, table: &str, from: &str, to: &str, fields: &[(&str, Value)]) {
        let content = self.edge_content(table, from, to, fields);
        self.stmt(format!("INSERT RELATION IGNORE INTO {table} {content} RETURN NONE"));
    }

    /// As [`Script::relate`], but a second write fails, whether it repeats the id or
    /// violates one of the table's unique indexes.
    pub fn relate_once(&mut self, table: &str, from: &str, to: &str) {
        let content = self.edge_content(table, from, to, &[]);
        self.stmt(format!("INSERT RELATION INTO {table} {content} RETURN NONE"));
    }

    fn edge_content(&mut self, table: &str, from: &str, to: &str, fields: &[(&str, Value)]) -> String {
        let mut content = format!(
            "{{ id: type::record('{table}', [{from}, {to}]), in: {from}, out: {to}");
        for (k, v) in fields {
            let p = self.bind(v.clone());
            content.push_str(&format!(", {k}: {p}"));
        }
        content.push_str(" }");
        content
    }

    /// Ensures `party:<id>` exists, and returns the script variable naming it.
    pub fn party(&mut self, party_id: &str) -> String {
        let pid = self.bind(Value::String(party_id.to_string()));
        let p = self.let_var(format!("type::record('party', {pid})"));
        self.stmt(format!(
            "INSERT IGNORE INTO party {{ id: {p}, party_id: {pid} }} RETURN NONE"));
        p
    }

    pub(crate) fn finish(mut self) -> (String, Vec<(String, Value)>) {
        if self.transaction {
            self.stmt("COMMIT");
        }
        (self.text, self.vars)
    }
}

/// The failure a response reports, or `Ok` when every statement succeeded.
///
/// **One root cause, not the list.** A failed transaction marks every other statement
/// "not executed" or "cancelled", and those say nothing about why. The first error that
/// is not one of them is the cause.
pub(crate) fn check_errors(response: &mut surrealdb::IndexedResults) -> Result<(), StoreError> {
    let errors = response.take_errors();
    if errors.is_empty() {
        return Ok(());
    }
    let mut list: Vec<_> = errors.into_iter().collect();
    list.sort_by_key(|(i, _)| *i);
    let consequential = |m: &str| {
        m.contains("not executed due to") || m.starts_with("Cannot COMMIT")
    };
    let (i, e) = list.iter()
        .find(|(_, e)| !consequential(e.message()))
        .unwrap_or(&list[0]);
    Err(backend(format!("statement {i}: {}", e.message())))
}

/// Takes statement `index`'s value out of a response.
pub fn take(response: &mut surrealdb::IndexedResults, index: usize) -> Result<Value, StoreError> {
    response.take::<Value>(index).map_err(backend)
}

/// Whether a timestamp has a SurrealDB datetime representation.
///
/// chrono spans about plus or minus 262,000 years, and an i64 of microseconds spans
/// about 292,000, so the extremes have no datetime: SurrealDB's datetime is chrono's.
/// [`scalar_to_value`] fails on one of them, and a store error stops the node. Every
/// writer upstream rejects first, and each calls this so the three cannot disagree about
/// the range.
pub fn timestamp_is_storable(micros: i64) -> bool {
    altcanton_model::value::timestamp_is_storable(micros)
}

/// Convert one payload scalar to the value SurrealDB stores. `altcanton-view` writes the
/// same record shapes, so it calls this rather than keeping a copy.
pub fn scalar_to_value(s: &PayloadValue) -> Result<Value, StoreError> {
    Ok(match s {
        PayloadValue::Int64(i) => Value::Number(Number::Int(*i)),
        PayloadValue::Bool(b) => Value::Bool(*b),
        PayloadValue::Text(s) => Value::String(s.clone()),
        PayloadValue::List(items) => {
            // SurrealDB would store a list inside a list, but the payload has no such
            // value: the wire refuses one (`altcanton-execution::wire`) and the apply
            // pipeline rejects one a peer sends. Refusing it here too keeps the three in
            // step, and reports it rather than storing what no reader expects.
            let vals: Vec<Value> = items.iter()
                .map(|it| match it {
                    PayloadValue::List(_) => Err(backend(
                        "a nested list is not a payload value")),
                    other => scalar_to_value(other),
                })
                .collect::<Result<_, _>>()?;
            Value::Array(Array::from(vals))
        }
        // A datetime, not an integer, so a SurrealQL reader sees a datetime.
        //
        // **Fallible on purpose.** chrono represents about plus or minus 262,000 years and
        // an i64 of micros spans about 292,000, so `i64::MAX` and `i64::MIN` have no
        // datetime. Substituting one would store the Unix epoch for a value the contract
        // id was hashed from, and the store's copy would disagree with its own id in
        // silence. Report it instead.
        PayloadValue::Timestamp(t) => {
            let dt = chrono::DateTime::from_timestamp_micros(*t).ok_or_else(|| {
                backend(format!(
                    "timestamp {t} is outside the range a SurrealDB datetime can hold"
                ))
            })?;
            Value::Datetime(Datetime::from(dt))
        }
        // Stage N3 of the nested payload values design stores these, as canonical bytes
        // beside a projection. Until then the guest's leaves are flat, and a peer's canonical
        // bytes, which can hold any kind, are stopped first by `altcanton-view`'s
        // `check_payloads` (`storable_yet`). Reaching here is a bug, and reporting it beats
        // storing what no reader can read back.
        other => return Err(backend(format!(
            "{other:?} is not a payload value this store holds yet"))),
    })
}

/// A payload as one object, its leaves as fields. **The payload is a field of its own**,
/// `create_arguments` on a contract and `choice_argument` on an exercise, the names
/// canton-event-graph-syncer gives them, rather than being mixed into
/// the record's structural fields.
pub fn fieldmap_to_value(fm: &FieldMap) -> Result<Value, StoreError> {
    let mut o = Object::new();
    for (k, v) in &fm.0 {
        o.insert(k.clone(), scalar_to_value(v)?);
    }
    Ok(Value::Object(o))
}

/// Reconstruct a payload leaf from a stored value, or an error naming the field when the
/// stored value is not one a payload holds. **A value no writer produced is an error, not
/// an absent leaf**: dropping it would rebuild a payload that disagrees with the contract
/// id hashed from it.
pub fn value_to_scalar(field: &str, v: &Value) -> Result<PayloadValue, StoreError> {
    Ok(match v {
        Value::Number(Number::Int(i)) => PayloadValue::Int64(*i),
        Value::Bool(b) => PayloadValue::Bool(*b),
        Value::String(s) => PayloadValue::Text(s.clone()),
        Value::Array(a) => PayloadValue::List(a.iter()
            .map(|x| value_to_scalar(field, x))
            .collect::<Result<_, _>>()?),
        Value::Datetime(dt) => {
            let utc: chrono::DateTime<chrono::Utc> = (*dt).into();
            PayloadValue::Timestamp(utc.timestamp_micros())
        }
        other => return Err(backend(format!(
            "payload field `{field}` holds {other:?}, which no payload writes"))),
    })
}

/// The payload object stored at `field`, or an empty one when the record has none.
pub fn value_to_fieldmap(v: Option<&Value>) -> Result<FieldMap, StoreError> {
    let mut fm = std::collections::BTreeMap::new();
    match v {
        None | Some(Value::None) | Some(Value::Null) => {}
        Some(Value::Object(o)) => {
            for (k, x) in o.iter() {
                fm.insert(k.clone(), value_to_scalar(k, x)?);
            }
        }
        Some(other) => return Err(backend(format!("a stored payload is {other:?}, not an object"))),
    }
    Ok(FieldMap(fm))
}

/// Field accessors over one returned object, each naming the field in its error.
pub struct Row<'a>(pub &'a Object);

impl<'a> Row<'a> {
    pub fn of(v: &'a Value) -> Result<Row<'a>, StoreError> {
        match v {
            Value::Object(o) => Ok(Row(o)),
            other => Err(backend(format!("expected a row, found {other:?}"))),
        }
    }

    /// The field's value, `None` when it is absent or null.
    pub fn get(&self, field: &str) -> Option<&'a Value> {
        match self.0.get(field) {
            None | Some(Value::None) | Some(Value::Null) => None,
            Some(v) => Some(v),
        }
    }

    pub fn opt_str(&self, field: &str) -> Result<Option<String>, StoreError> {
        match self.get(field) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(other) => Err(backend(format!("{field}: expected a string, found {other:?}"))),
        }
    }

    pub fn str(&self, field: &str) -> Result<String, StoreError> {
        self.opt_str(field)?.ok_or_else(|| backend(format!("{field}: absent")))
    }

    pub fn opt_i64(&self, field: &str) -> Result<Option<i64>, StoreError> {
        match self.get(field) {
            None => Ok(None),
            Some(Value::Number(Number::Int(i))) => Ok(Some(*i)),
            Some(other) => Err(backend(format!("{field}: expected an int, found {other:?}"))),
        }
    }

    pub fn i64(&self, field: &str) -> Result<i64, StoreError> {
        self.opt_i64(field)?.ok_or_else(|| backend(format!("{field}: absent")))
    }

    pub fn bool(&self, field: &str) -> Result<bool, StoreError> {
        match self.get(field) {
            Some(Value::Bool(b)) => Ok(*b),
            other => Err(backend(format!("{field}: expected a bool, found {other:?}"))),
        }
    }

    pub fn opt_bytes(&self, field: &str) -> Result<Option<Vec<u8>>, StoreError> {
        match self.get(field) {
            None => Ok(None),
            Some(Value::Bytes(b)) => Ok(Some(b.to_vec())),
            Some(other) => Err(backend(format!("{field}: expected bytes, found {other:?}"))),
        }
    }

    pub fn bytes(&self, field: &str) -> Result<Vec<u8>, StoreError> {
        self.opt_bytes(field)?.ok_or_else(|| backend(format!("{field}: absent")))
    }

    /// An array of strings; absent reads as empty.
    pub fn strs(&self, field: &str) -> Result<Vec<String>, StoreError> {
        match self.get(field) {
            None => Ok(Vec::new()),
            Some(Value::Array(a)) => a.iter().map(|x| match x {
                Value::String(s) => Ok(s.clone()),
                other => Err(backend(format!("{field}: expected strings, found {other:?}"))),
            }).collect(),
            Some(other) => Err(backend(format!("{field}: expected an array, found {other:?}"))),
        }
    }
}

/// A byte string as a SurrealDB bytes value.
pub fn bytes(b: impl Into<Vec<u8>>) -> Value {
    Value::Bytes(Bytes::from(b.into()))
}

/// A string as a SurrealDB value.
pub fn string(s: impl Into<String>) -> Value {
    Value::String(s.into())
}

/// An int as a SurrealDB value.
pub fn int(i: i64) -> Value {
    Value::Number(Number::Int(i))
}

/// `Some` as the value, `None` as NONE, which leaves a field unset.
pub fn opt(v: Option<Value>) -> Value {
    v.unwrap_or(Value::None)
}

/// Strings as a SurrealDB array.
pub fn strings(items: impl IntoIterator<Item = String>) -> Value {
    Value::Array(items.into_iter().map(Value::String).collect::<Vec<_>>().into())
}

/// A list of rows, as one statement's result.
pub fn rows(v: &Value) -> Result<Vec<Row<'_>>, StoreError> {
    match v {
        Value::Array(a) => a.iter().map(Row::of).collect(),
        Value::None | Value::Null => Ok(Vec::new()),
        other => Err(backend(format!("expected rows, found {other:?}"))),
    }
}
