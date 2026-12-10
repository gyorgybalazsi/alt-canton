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
use surrealdb::types::{Array, Bytes, Datetime, Number, Object, RecordId, Value};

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
/// The projection fails on one of them, and a store error stops the node. Every
/// writer upstream rejects first, through `altcanton_model::value::validate` or the strict
/// decoder, and both call the model's copy of this, so they cannot disagree about the range.
pub fn timestamp_is_storable(micros: i64) -> bool {
    altcanton_model::value::timestamp_is_storable(micros)
}

/// How many levels of SurrealDB objects and arrays a payload's projection may nest, the
/// payload's own object included.
///
/// **SurrealDB does not answer a write of a bound parameter nested about 99 levels deep or
/// more**: the call hangs until `CALL_TIMEOUT`, and a store error stops the node. Measured
/// on 4.0.1 on 2026-12-03 with one record, list, variant or gen map wrapped around another:
/// 96 levels stored, 98 did not. Measured again on 4.1.0 on 2026-12-10, with objects and
/// arrays in turn: 98 levels stored, 99 did not. The same value written as a literal over
/// HTTP stores at 100 levels on 4.1.0, so probe the limit through a bound parameter, as
/// `Script` writes. A value may nest 100 deep (`value::MAX_DEPTH`), and a gen map entry or a
/// variant projects as two levels or one, so the projection needs a bound of its own. 64 leaves a
/// third of the measured limit as margin.
pub const PROJECTION_LEVELS: usize = 64;

/// What the projection holds in place of a value nested past [`PROJECTION_LEVELS`]. The
/// value itself is in the canonical bytes beside it, which every read decodes.
pub const PROJECTED_TOO_DEEP: &str = "<nested deeper than the projection holds: read the _canon bytes>";

/// One payload value as the natural SurrealDB value a query reads: the **projection**.
///
/// It is canton-event-graph-syncer's `daml_to_value` (`syncer/src/daml_value.rs`, read at
/// f9fc322 on 2026-12-02), row for row, so one SurrealQL query or explorer view reads both
/// sources. It loses detail (a party and text are both strings, `Some(None)` and `None` both
/// `null`), which is why it is never read back: the canonical bytes beside it are the truth.
/// Both writers, this crate's `commit` and `altcanton-view`, reach it through
/// [`fieldmap_to_value`] rather than keeping a copy.
///
/// **Fallible on purpose.** A timestamp or date chrono cannot represent has no datetime.
/// Substituting one would store a value that disagrees with the bytes in silence. Every
/// writer upstream refuses one first, so reaching the error is a bug, reported.
///
/// `room` is how many levels of objects and arrays `v` may still nest in.
fn project(v: &PayloadValue, room: usize) -> Result<Value, StoreError> {
    let levels = match v {
        PayloadValue::Record(_) | PayloadValue::TextMap(_) | PayloadValue::List(_)
            | PayloadValue::Variant(..) | PayloadValue::Unit => 1,
        PayloadValue::GenMap(_) => 2,
        _ => 0,
    };
    if levels > room {
        return Ok(Value::String(PROJECTED_TOO_DEEP.to_string()));
    }
    let inner = room - levels;
    Ok(match v {
        PayloadValue::Unit => Value::Object(Object::new()),
        PayloadValue::Bool(b) => Value::Bool(*b),
        PayloadValue::Int64(i) => Value::Number(Number::Int(*i)),
        // As the syncer: a decimal where `rust_decimal` holds it, which is about 28 digits,
        // and otherwise the decimal text. Daml's Numeric holds 38.
        //
        // **Built from the parts, never parsed from the text.** `rust_decimal` parses a
        // number with more digits than it holds by rounding, without an error: a 38-digit
        // numeric came back as 10^28 (measured 2026-12-03). The syncer parses the text, so
        // its own projection rounds the same way; this one does not.
        PayloadValue::Numeric(n) => {
            match surrealdb::types::Decimal::try_from_i128_with_scale(n.mantissa(), n.scale().into()) {
                Ok(d) => Value::Number(Number::Decimal(d)),
                Err(_) => Value::String(n.to_string()),
            }
        }
        PayloadValue::Text(s) | PayloadValue::Party(s) | PayloadValue::ContractId(s) => {
            Value::String(s.clone())
        }
        PayloadValue::Timestamp(t) => {
            let dt = chrono::DateTime::from_timestamp_micros(*t).ok_or_else(|| {
                backend(format!(
                    "timestamp {t} is outside the range a SurrealDB datetime can hold"
                ))
            })?;
            Value::Datetime(Datetime::from(dt))
        }
        // Midnight UTC of the day, as the syncer writes a Daml date.
        PayloadValue::Date(d) => {
            let dt = chrono::DateTime::from_timestamp(i64::from(*d) * 86_400, 0).ok_or_else(|| {
                backend(format!("date {d} is outside the range a SurrealDB datetime can hold"))
            })?;
            Value::Datetime(Datetime::from(dt))
        }
        PayloadValue::Record(m) | PayloadValue::TextMap(m) => {
            let mut o = Object::new();
            for (k, x) in m {
                o.insert(k.clone(), project(x, inner)?);
            }
            Value::Object(o)
        }
        PayloadValue::Optional(x) => match x {
            Some(x) => project(x, room)?,
            None => Value::Null,
        },
        PayloadValue::List(items) => Value::Array(Array::from(
            items.iter().map(|x| project(x, inner)).collect::<Result<Vec<_>, _>>()?)),
        PayloadValue::GenMap(entries) => {
            let mut out = Vec::with_capacity(entries.len());
            for (k, x) in entries {
                let mut o = Object::new();
                o.insert("key".to_string(), project(k, inner)?);
                o.insert("value".to_string(), project(x, inner)?);
                out.push(Value::Object(o));
            }
            Value::Array(Array::from(out))
        }
        PayloadValue::Variant(c, x) => {
            let mut o = Object::new();
            o.insert("constructor".to_string(), Value::String(c.clone()));
            o.insert("value".to_string(), project(x, inner)?);
            Value::Object(o)
        }
        PayloadValue::Enum(c) => Value::String(c.clone()),
    })
}

/// A payload's projection: one object, its fields as fields. **The payload is a field of
/// its own**, `create_arguments` on a contract and `choice_argument` on an exercise, the
/// names canton-event-graph-syncer gives them, rather than being mixed into the record's
/// structural fields.
pub fn fieldmap_to_value(fm: &FieldMap) -> Result<Value, StoreError> {
    let mut o = Object::new();
    for (k, v) in &fm.0 {
        o.insert(k.clone(), project(v, PROJECTION_LEVELS - 1)?);
    }
    Ok(Value::Object(o))
}

/// A payload's canonical bytes, stored beside its projection as `create_arguments_canon` or
/// `choice_argument_canon`. These are what a read rebuilds the payload from.
///
/// It refuses a payload `validate` refuses. The read decodes strictly, so bytes written past
/// that check would leave a contract no read can resolve. Every writer upstream validates
/// first; this keeps a direct Layer 1 `commit` from writing what it cannot read back.
pub fn fieldmap_canon(fm: &FieldMap) -> Result<Value, StoreError> {
    fm.validate().map_err(|e| StoreError::Backend(format!("payload refused before the write: {e}")))?;
    Ok(bytes(altcanton_model::fieldmap::canonical_bytes(fm)))
}

/// The payload a record stores at `field`, from its canonical bytes, by the strict decoder.
///
/// **An absent or undecodable field is an error, not an empty payload**: a participant
/// re-hashes what it reads, and a payload that disagrees with the contract id hashed from
/// it would be accepted in silence.
pub fn fieldmap_from_canon(field: &str, v: Option<&Value>) -> Result<FieldMap, StoreError> {
    match v {
        Some(Value::Bytes(b)) => FieldMap::decode(b)
            .map_err(|e| backend(format!("{field}: stored bytes are no payload: {e}"))),
        None | Some(Value::None) => Err(backend(format!("{field}: absent"))),
        Some(other) => Err(backend(format!("{field}: expected bytes, found {other:?}"))),
    }
}

/// One value's projection, such as an exercise's result (#260, R3): what
/// [`fieldmap_to_value`] writes for one field's value, under the same level bound.
pub fn value_to_projection(v: &PayloadValue) -> Result<Value, StoreError> {
    project(v, PROJECTION_LEVELS - 1)
}

/// One value's canonical bytes, stored beside its projection as `exercise_result_canon`.
/// Refused unless `value::validate_value` accepts it, for the reason [`fieldmap_canon`] gives.
pub fn value_canon(v: &PayloadValue) -> Result<Value, StoreError> {
    altcanton_model::value::validate_value(v)
        .map_err(|e| StoreError::Backend(format!("value refused before the write: {e}")))?;
    Ok(bytes(altcanton_model::value::encode(v)))
}

/// The value a record stores at `field`, from its canonical bytes, by the strict decoder.
/// An absent field is `None`; anything else that is not decodable bytes is an error.
pub fn value_from_canon(field: &str, v: Option<&Value>) -> Result<Option<PayloadValue>, StoreError> {
    match v {
        None | Some(Value::None) | Some(Value::Null) => Ok(None),
        Some(Value::Bytes(b)) => altcanton_model::value::decode_value(b).map(Some)
            .map_err(|e| backend(format!("{field}: stored bytes are no value: {e}"))),
        Some(other) => Err(backend(format!("{field}: expected bytes, found {other:?}"))),
    }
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

/// A record id as a value: `table:key`.
pub fn record(table: &str, key: impl Into<surrealdb::types::RecordIdKey>) -> RecordId {
    RecordId::new(table, key)
}

/// An object of `fields`, as one row of a bulk write. A `NONE` field is left out, as it
/// would be from a written `CONTENT`.
pub fn object(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Object {
    let mut o = Object::new();
    for (k, v) in fields {
        if !matches!(v, Value::None) {
            o.insert(k, v);
        }
    }
    o
}

/// The rows of one write, grouped by table, so a script writes each table in one statement
/// (issue #292). Every row is a bound value, built in Rust, so a write of `n` nodes costs a
/// handful of statements rather than several per node: SurrealDB's per-statement work, not
/// the rows, was what an apply spent its time on.
///
/// [`Bulk::write`] appends, in order: one `INSERT IGNORE INTO party` for every party any edge
/// names; one `INSERT INTO <table>` per record table, in the order the tables first appeared;
/// and one `INSERT RELATION` per edge table. **The guarantees the per-row statements gave are
/// kept.** A record `INSERT` without `IGNORE` fails on an id the store already holds, as
/// `CREATE` did. An edge table written with [`Bulk::edge`] is `INSERT RELATION IGNORE`, as
/// [`Script::relate`] was. One written with [`Bulk::edge_once`] carries no `IGNORE`, so a
/// second edge of that id, or one its unique index refuses, fails the whole statement, and
/// with it the transaction: `consumes` written twice for one contract, in this write or across
/// two, still fails at the store.
#[derive(Default)]
pub struct Bulk {
    parties: std::collections::BTreeSet<String>,
    records: Vec<(&'static str, Vec<Value>)>,
    edges: Vec<(&'static str, bool, Vec<Value>)>,
}

impl Bulk {
    pub fn new() -> Self { Self::default() }

    /// Adds `row`, whose `id` names its record, to `table`'s insert.
    pub fn record(&mut self, table: &'static str, row: Object) {
        match self.records.iter_mut().find(|(t, _)| *t == table) {
            Some((_, rows)) => rows.push(Value::Object(row)),
            None => self.records.push((table, vec![Value::Object(row)])),
        }
    }

    /// The `party` record of `party_id`, which the write ensures exists.
    pub fn party(&mut self, party_id: &str) -> RecordId {
        self.parties.insert(party_id.to_string());
        record("party", party_id)
    }

    /// An edge `from -> table -> to`, whose id is `[from, to]`, as [`Script::relate`] writes.
    /// A repeated edge is ignored.
    pub fn edge(&mut self, table: &'static str, from: &RecordId, to: &RecordId,
        fields: impl IntoIterator<Item = (&'static str, Value)>) {
        self.push_edge(table, false, from, to, fields);
    }

    /// As [`Bulk::edge`], but a repeated edge, or one a unique index refuses, fails the write,
    /// as [`Script::relate_once`] does.
    pub fn edge_once(&mut self, table: &'static str, from: &RecordId, to: &RecordId) {
        self.push_edge(table, true, from, to, []);
    }

    fn push_edge(&mut self, table: &'static str, once: bool, from: &RecordId, to: &RecordId,
        fields: impl IntoIterator<Item = (&'static str, Value)>) {
        let id = record(table, Array::from(vec![Value::RecordId(from.clone()), Value::RecordId(to.clone())]));
        let mut row = object([("id", Value::RecordId(id)), ("in", Value::RecordId(from.clone())),
            ("out", Value::RecordId(to.clone()))]);
        for (k, v) in fields {
            if !matches!(v, Value::None) { row.insert(k, v); }
        }
        match self.edges.iter_mut().find(|(t, o, _)| *t == table && *o == once) {
            Some((_, _, rows)) => rows.push(Value::Object(row)),
            None => self.edges.push((table, once, vec![Value::Object(row)])),
        }
    }

    /// Appends the write's statements to `s`. `extend` gives, for a record table, fields
    /// whose values the script itself computes, such as a counter it took: each is an
    /// expression that may read the row as `$r`, merged into every row of that table.
    pub fn write(mut self, s: &mut Script, extend: &[(&str, &str)]) {
        self.write_records(s, extend);
        self.write_edges(s);
    }

    /// The parties' and the records' statements alone, for a writer that checks something
    /// against the records before it writes the edges. A check placed there sees every
    /// record of the write at once, those of actions later in preorder included.
    pub fn write_records(&mut self, s: &mut Script, extend: &[(&str, &str)]) {
        let parties = std::mem::take(&mut self.parties);
        if !parties.is_empty() {
            let rows = s.bind(Value::Array(parties.into_iter().map(|p| Value::Object(object([
                ("id", Value::RecordId(record("party", p.as_str()))), ("party_id", Value::String(p)),
            ]))).collect::<Vec<_>>().into()));
            s.stmt(format!("INSERT IGNORE INTO party {rows} RETURN NONE"));
        }
        for (table, rows) in std::mem::take(&mut self.records) {
            let rows = s.bind(Value::Array(rows.into()));
            match extend.iter().find(|(t, _)| *t == table) {
                Some((_, fields)) => s.stmt(format!(
                    "INSERT INTO {table} {rows}.map(|$r| object::extend($r, {fields})) RETURN NONE")),
                None => s.stmt(format!("INSERT INTO {table} {rows} RETURN NONE")),
            };
        }
    }

    /// The edges' statements, after [`Bulk::write_records`].
    pub fn write_edges(self, s: &mut Script) {
        for (table, once, rows) in self.edges {
            let rows = s.bind(Value::Array(rows.into()));
            let ignore = if once { "" } else { "IGNORE " };
            s.stmt(format!("INSERT RELATION {ignore}INTO {table} {rows} RETURN NONE"));
        }
    }
}

/// A contract's creation time as the three values every `created` writer stores (the
/// ledger time design, L3): the salt as bytes, `created_at_micros`, the authoritative
/// integer every read takes, and `created_at`, a datetime projection in the shape
/// canton-event-graph-syncer writes (`syncer/src/model.rs`, read 2026-12-04), for
/// queries and the explorer. Nothing reads the projection back.
///
/// Fallible as `project` is: a time chrono cannot hold has no datetime, and every
/// writer upstream refuses one first, so reaching the error is a bug, reported.
pub fn creation_values(salt: &altcanton_model::Salt, micros: i64) -> Result<[Value; 3], StoreError> {
    let dt = chrono::DateTime::from_timestamp_micros(micros).ok_or_else(|| {
        backend(format!("creation time {micros} is outside the range a SurrealDB datetime can hold"))
    })?;
    Ok([bytes(salt.0.to_vec()), int(micros), Value::Datetime(Datetime::from(dt))])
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

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::fm;

    /// How many levels of objects and arrays a projected value nests, itself included.
    fn levels(v: &Value) -> usize {
        match v {
            Value::Object(o) => 1 + o.values().map(levels).max().unwrap_or(0),
            Value::Array(a) => 1 + a.iter().map(levels).max().unwrap_or(0),
            _ => 0,
        }
    }

    fn lists(n: usize) -> PayloadValue {
        let mut v = PayloadValue::Int64(1);
        for _ in 0..n { v = PayloadValue::List(vec![v]); }
        v
    }

    /// The boundary: a projection that fills exactly `PROJECTION_LEVELS`, the payload's own
    /// object included, is whole, and one level more is cut.
    #[test]
    fn the_projection_is_cut_past_exactly_its_level_bound() {
        let whole = fieldmap_to_value(&fm!{"v" => lists(PROJECTION_LEVELS - 1)}).unwrap();
        assert_eq!(levels(&whole), PROJECTION_LEVELS);
        assert!(!format!("{whole:?}").contains(PROJECTED_TOO_DEEP));
        let cut = fieldmap_to_value(&fm!{"v" => lists(PROJECTION_LEVELS)}).unwrap();
        assert_eq!(levels(&cut), PROJECTION_LEVELS);
        assert!(format!("{cut:?}").contains(PROJECTED_TOO_DEEP));
    }

    /// A gen map entry projects as two levels, an array and an object, and the bound counts
    /// both.
    #[test]
    fn a_gen_map_counts_two_levels() {
        let mut v = PayloadValue::Int64(1);
        for _ in 0..altcanton_model::value::MAX_DEPTH - 1 { v = PayloadValue::GenMap(vec![(PayloadValue::Unit, v)]); }
        let p = fieldmap_to_value(&fm!{"v" => v}).unwrap();
        assert!(levels(&p) <= PROJECTION_LEVELS, "{}", levels(&p));
    }
}
