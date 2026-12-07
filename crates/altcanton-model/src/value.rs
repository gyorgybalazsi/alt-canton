//! A payload value, its canonical encoding, its strict decoder, and the one check every
//! path a payload arrives by runs.
//!
//! The nested payload values design (`docs/superpowers/specs/2026-12-01-altcanton-nested-payload-values-design.md`)
//! fixes all four: V1 the kinds, V2 the encoding, V3 the limits, V4 the check. The kinds
//! are taken from Daml-LF's serializable values, minus `Uint256`. alt-canton has no Daml-LF;
//! Daml is only the reference the list is taken from.
//!
//! **The host does not know a payload's type**, so the encoding is self-describing: every
//! value starts with its kind's tag. Canton's own hash is type-directed instead, which this
//! host cannot do.

use std::collections::BTreeMap;

/// Daml's `MAXIMUM_NESTING`. A field's value is at depth 1, and every container adds one.
/// It also bounds the recursion of the encoder, the decoder and [`validate`].
pub const MAX_DEPTH: usize = 100;
/// The canonical size of one payload, in bytes. Bounds the work a peer can force before
/// any hash check.
pub const MAX_CANONICAL_BYTES: usize = 1 << 20;
/// Values in one payload, every kind counting one, a map key included. Bounds allocation
/// independently of string length.
pub const MAX_NODES: usize = 100_000;
/// A field name or a constructor.
pub const MAX_NAME_BYTES: usize = 1_000;
/// Daml's largest numeric scale.
pub const MAX_NUMERIC_SCALE: u8 = 37;
/// A mantissa's absolute value is below this, 10^38, as in Daml.
const NUMERIC_BOUND: i128 = 100_000_000_000_000_000_000_000_000_000_000_000_000;

/// Days from 0001-01-01 (day 1 of the common era, chrono's count) to 1970-01-01.
const UNIX_EPOCH_DAYS_FROM_CE: i32 = 719_163;

/// The tag each kind's encoding starts with. The first five are the flat payload's own,
/// unchanged, so a payload of only those kinds keeps its contract id.
mod tag {
    pub const INT64: u8 = 0x01;
    pub const BOOL: u8 = 0x02;
    pub const TEXT: u8 = 0x03;
    pub const LIST: u8 = 0x04;
    pub const TIMESTAMP: u8 = 0x05;
    pub const UNIT: u8 = 0x06;
    pub const NUMERIC: u8 = 0x07;
    pub const DATE: u8 = 0x08;
    pub const PARTY: u8 = 0x09;
    pub const CONTRACT_ID: u8 = 0x0A;
    pub const OPTIONAL: u8 = 0x0B;
    pub const TEXT_MAP: u8 = 0x0C;
    pub const GEN_MAP: u8 = 0x0D;
    pub const RECORD: u8 = 0x0E;
    pub const VARIANT: u8 = 0x0F;
    pub const ENUM: u8 = 0x10;
}

/// A fixed-point decimal: `mantissa × 10^-scale`, with `scale` at most 37 and
/// `|mantissa| < 10^38`, as Daml's `Numeric`. The scale is part of the value, so `1.0` at
/// scale 10 and `1.0` at scale 2 differ. The fields are private so that no `Numeric`
/// outside those bounds exists.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Numeric { mantissa: i128, scale: u8 }

impl Numeric {
    pub fn new(mantissa: i128, scale: u8) -> Result<Self, ValueError> {
        if scale > MAX_NUMERIC_SCALE {
            return Err(ValueError::NumericScale(scale));
        }
        // `unsigned_abs` because `i128::MIN.abs()` overflows.
        if mantissa.unsigned_abs() >= NUMERIC_BOUND as u128 {
            return Err(ValueError::NumericRange);
        }
        Ok(Numeric { mantissa, scale })
    }
    pub fn mantissa(&self) -> i128 { self.mantissa }
    pub fn scale(&self) -> u8 { self.scale }
}

/// The decimal text: the mantissa's digits with `scale` of them after the point, as
/// Daml's ledger API writes a Numeric, for example `-123.45` at scale 2 and `7` at scale 0.
impl std::fmt::Display for Numeric {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let digits = self.mantissa.unsigned_abs().to_string();
        let scale = self.scale as usize;
        let sign = if self.mantissa < 0 { "-" } else { "" };
        if scale == 0 {
            return write!(f, "{sign}{digits}");
        }
        let padded = format!("{digits:0>width$}", width = scale + 1);
        let (int, frac) = padded.split_at(padded.len() - scale);
        write!(f, "{sign}{int}.{frac}")
    }
}

/// One payload value.
///
/// A record's fields and a text map's keys are sorted by their bytes, because both are
/// `BTreeMap`s. A gen map's entries are sorted by their keys' canonical encoding with no
/// key twice, which [`validate`] checks and [`Value::gen_map`] establishes.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Value {
    Unit,
    Bool(bool),
    Int64(i64),
    Numeric(Numeric),
    Text(String),
    /// Microseconds since the Unix epoch, UTC.
    Timestamp(i64),
    /// Days since the Unix epoch.
    Date(i32),
    Party(String),
    ContractId(String),
    List(Vec<Value>),
    Optional(Option<Box<Value>>),
    TextMap(BTreeMap<String, Value>),
    GenMap(Vec<(Value, Value)>),
    Record(BTreeMap<String, Value>),
    Variant(String, Box<Value>),
    Enum(String),
}

impl Value {
    /// A gen map from entries in any order: sorted by the keys' canonical encoding, and
    /// refused when two keys are equal.
    pub fn gen_map(entries: Vec<(Value, Value)>) -> Result<Value, ValueError> {
        Self::gen_map_by(entries, encode)
    }

    /// [`Value::gen_map`] for keys whose own gen maps are already canonical, as every gen map
    /// [`crate::arena`] builds is. Each key is encoded in one pass, without sorting its nested
    /// gen maps again, so a chain of gen maps nested as keys costs its size once per level
    /// rather than once per level per level (the review of N4+N5 measured 15.7 s on a 10 MB
    /// text under 99 such maps).
    pub(crate) fn gen_map_of_canonical(entries: Vec<(Value, Value)>) -> Result<Value, ValueError> {
        Self::gen_map_by(entries, |k| {
            let mut out = Vec::new();
            put_value_as_held(&mut out, k);
            out
        })
    }

    fn gen_map_by(entries: Vec<(Value, Value)>, key: impl Fn(&Value) -> Vec<u8>) -> Result<Value, ValueError> {
        let mut keyed: Vec<(Vec<u8>, (Value, Value))> = entries.into_iter()
            .map(|e| (key(&e.0), e))
            .collect();
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        if keyed.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(ValueError::Duplicate("gen map"));
        }
        Ok(Value::GenMap(keyed.into_iter().map(|(_, e)| e).collect()))
    }
}

/// Why a value, or the bytes said to encode one, is refused.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ValueError {
    /// The bytes ended inside a value.
    Truncated,
    /// Bytes followed the payload. Carries how many.
    TrailingBytes(usize),
    UnknownTag(u8),
    /// A bool byte other than 0 or 1.
    BadBool(u8),
    /// An optional's presence byte other than 0 or 1.
    BadOptional(u8),
    /// Text, a name or a key that is not UTF-8.
    BadUtf8,
    /// Keys out of order. Carries the kind: `payload`, `record`, `text map` or `gen map`.
    Unsorted(&'static str),
    /// A key twice. Carries the kind, as `Unsorted` does.
    Duplicate(&'static str),
    /// A field name or constructor that is not an identifier `[A-Za-z_][A-Za-z0-9_]*` of at
    /// most 1,000 bytes.
    BadName(String),
    NumericScale(u8),
    /// A mantissa of 10^38 or more, in absolute value.
    NumericRange,
    /// Nested deeper than [`MAX_DEPTH`].
    TooDeep,
    /// Larger than [`MAX_CANONICAL_BYTES`] once encoded.
    TooLarge,
    /// More than [`MAX_NODES`] values.
    TooManyNodes,
    /// A timestamp a SurrealDB datetime cannot hold.
    UnstorableTimestamp(i64),
    /// A date a SurrealDB datetime cannot hold.
    UnstorableDate(i32),
}

impl std::fmt::Display for ValueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ValueError::Truncated => write!(f, "the bytes end inside a value"),
            ValueError::TrailingBytes(n) => write!(f, "{n} bytes follow the payload"),
            ValueError::UnknownTag(t) => write!(f, "tag {t:#04x} names no value kind"),
            ValueError::BadBool(b) => write!(f, "bool byte {b} is neither 0 nor 1"),
            ValueError::BadOptional(b) => write!(f, "optional byte {b} is neither 0 nor 1"),
            ValueError::BadUtf8 => write!(f, "text that is not UTF-8"),
            ValueError::Unsorted(k) => write!(f, "a {k}'s keys are out of order"),
            ValueError::Duplicate(k) => write!(f, "a {k} holds one key twice"),
            ValueError::BadName(n) => write!(
                f, "`{n}` is not a name: an identifier [A-Za-z_][A-Za-z0-9_]* of at most \
                    {MAX_NAME_BYTES} bytes"),
            ValueError::NumericScale(s) => write!(f, "numeric scale {s} is above {MAX_NUMERIC_SCALE}"),
            ValueError::NumericRange => write!(f, "a numeric's mantissa is 10^38 or more"),
            ValueError::TooDeep => write!(f, "a value nests deeper than {MAX_DEPTH}"),
            ValueError::TooLarge => write!(f, "a payload encodes to more than {MAX_CANONICAL_BYTES} bytes"),
            ValueError::TooManyNodes => write!(f, "a payload holds more than {MAX_NODES} values"),
            ValueError::UnstorableTimestamp(t) => write!(
                f, "timestamp {t} is outside the range a SurrealDB datetime can hold"),
            ValueError::UnstorableDate(d) => write!(
                f, "date {d} is outside the range a SurrealDB datetime can hold"),
        }
    }
}

impl std::error::Error for ValueError {}

/// A field name or constructor: `[A-Za-z_][A-Za-z0-9_]*`, at most [`MAX_NAME_BYTES`].
pub fn is_name(s: &str) -> bool {
    let mut bytes = s.bytes();
    match bytes.next() {
        Some(b) if b.is_ascii_alphabetic() || b == b'_' => {}
        _ => return false,
    }
    s.len() <= MAX_NAME_BYTES && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Whether a timestamp has a SurrealDB datetime representation. SurrealDB's datetime is
/// chrono's, which spans about plus or minus 262,000 years, and an i64 of microseconds
/// spans about 292,000, so the extremes have none.
pub fn timestamp_is_storable(micros: i64) -> bool {
    chrono::DateTime::from_timestamp_micros(micros).is_some()
}

/// Whether a date has a SurrealDB datetime representation, at midnight UTC.
pub fn date_is_storable(days: i32) -> bool {
    days.checked_add(UNIX_EPOCH_DAYS_FROM_CE)
        .and_then(chrono::NaiveDate::from_num_days_from_ce_opt)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .is_some_and(|dt| timestamp_is_storable(dt.and_utc().timestamp_micros()))
}

// ---------------------------------------------------------------------------------------
// The encoder

fn put_u32(out: &mut Vec<u8>, n: u32) { out.extend_from_slice(&n.to_be_bytes()); }
fn put_bytes(out: &mut Vec<u8>, b: &[u8]) { put_u32(out, b.len() as u32); out.extend_from_slice(b); }

/// One value's canonical encoding.
pub fn encode(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    put_value(&mut out, v);
    out
}

/// Appends one value's canonical encoding.
///
/// A gen map's entries are written sorted by their keys' encoding even when the value
/// holds them in another order, so the bytes are canonical for any value. [`validate`]
/// still refuses that value, and a duplicate key, which no sort can repair.
pub fn put_value(out: &mut Vec<u8>, v: &Value) {
    put_value_with(out, v, true)
}

/// [`put_value`] writing every gen map's entries in the order the value holds them. It equals
/// `put_value` exactly when every gen map in `v` is already canonical.
fn put_value_as_held(out: &mut Vec<u8>, v: &Value) {
    put_value_with(out, v, false)
}

fn put_value_with(out: &mut Vec<u8>, v: &Value, sort: bool) {
    let put_value = |out: &mut Vec<u8>, v: &Value| put_value_with(out, v, sort);
    match v {
        Value::Int64(i) => { out.push(tag::INT64); out.extend_from_slice(&i.to_be_bytes()); }
        Value::Bool(b) => { out.push(tag::BOOL); out.push(*b as u8); }
        Value::Text(s) => { out.push(tag::TEXT); put_bytes(out, s.as_bytes()); }
        Value::List(items) => {
            out.push(tag::LIST);
            put_u32(out, items.len() as u32);
            for it in items { put_value(out, it); }
        }
        Value::Timestamp(t) => { out.push(tag::TIMESTAMP); out.extend_from_slice(&t.to_be_bytes()); }
        Value::Unit => out.push(tag::UNIT),
        Value::Numeric(n) => {
            out.push(tag::NUMERIC);
            out.push(n.scale);
            out.extend_from_slice(&n.mantissa.to_be_bytes());
        }
        Value::Date(d) => { out.push(tag::DATE); out.extend_from_slice(&d.to_be_bytes()); }
        Value::Party(p) => { out.push(tag::PARTY); put_bytes(out, p.as_bytes()); }
        Value::ContractId(c) => { out.push(tag::CONTRACT_ID); put_bytes(out, c.as_bytes()); }
        Value::Optional(None) => { out.push(tag::OPTIONAL); out.push(0); }
        Value::Optional(Some(x)) => { out.push(tag::OPTIONAL); out.push(1); put_value(out, x); }
        Value::TextMap(m) => { out.push(tag::TEXT_MAP); put_entries_with(out, m, sort); }
        Value::GenMap(entries) if !sort => {
            out.push(tag::GEN_MAP);
            put_u32(out, entries.len() as u32);
            for (k, x) in entries {
                put_value(out, k);
                put_value(out, x);
            }
        }
        Value::GenMap(entries) => {
            out.push(tag::GEN_MAP);
            let mut keyed: Vec<(Vec<u8>, &Value)> = entries.iter()
                .map(|(k, x)| (encode(k), x))
                .collect();
            keyed.sort_by(|a, b| a.0.cmp(&b.0));
            put_u32(out, keyed.len() as u32);
            for (k, x) in keyed {
                out.extend_from_slice(&k);
                put_value(out, x);
            }
        }
        Value::Record(fields) => { out.push(tag::RECORD); put_entries_with(out, fields, sort); }
        Value::Variant(c, x) => { out.push(tag::VARIANT); put_bytes(out, c.as_bytes()); put_value(out, x); }
        Value::Enum(c) => { out.push(tag::ENUM); put_bytes(out, c.as_bytes()); }
    }
}

/// A count, then each (length-prefixed key, value), in the map's order, which is its keys'
/// byte order. A record's body and a text map's are both this, and so is a top-level
/// payload, which is a record's body without its tag.
pub fn put_entries(out: &mut Vec<u8>, m: &BTreeMap<String, Value>) {
    put_entries_with(out, m, true)
}

fn put_entries_with(out: &mut Vec<u8>, m: &BTreeMap<String, Value>, sort: bool) {
    put_u32(out, m.len() as u32);
    for (k, x) in m {
        put_bytes(out, k.as_bytes());
        put_value_with(out, x, sort);
    }
}

// ---------------------------------------------------------------------------------------
// The check

/// Every rule a payload must meet, over a top-level payload's fields: the limits, the name
/// rule at every level, a timestamp and a date a SurrealDB datetime can hold, and a gen
/// map in canonical order. Every path a payload arrives by runs this or the decoder, which
/// enforces the same rules as it reads.
///
/// The walk stops at the first value past [`MAX_DEPTH`], so its recursion is bounded by
/// the limit rather than by the value.
pub fn validate(fields: &BTreeMap<String, Value>) -> Result<(), ValueError> {
    let mut w = Walk { nodes: 0, size: 4 };
    for (name, v) in fields {
        check_name(name)?;
        w.add_size(4 + name.len())?;
        w.value(v, 1, None)?;
    }
    Ok(())
}

/// One value, such as a choice's result, held to the rules [`validate`] holds a payload's
/// fields to. The value sits at depth 1, as a field's value does.
pub fn validate_value(v: &Value) -> Result<(), ValueError> {
    Walk { nodes: 0, size: 0 }.value(v, 1, None)
}

fn check_name(n: &str) -> Result<(), ValueError> {
    if is_name(n) { Ok(()) } else { Err(ValueError::BadName(n.to_string())) }
}

/// The running totals of one [`validate`]. `size` is the canonical encoding's length,
/// counted rather than built, so a payload far over the limit is refused without
/// allocating its bytes.
struct Walk { nodes: usize, size: usize }

impl Walk {
    fn add_size(&mut self, n: usize) -> Result<(), ValueError> {
        self.size = self.size.saturating_add(n);
        if self.size > MAX_CANONICAL_BYTES { Err(ValueError::TooLarge) } else { Ok(()) }
    }

    /// Checks `v` at `depth`. When `out` is given, also appends `v`'s canonical encoding to
    /// it, which is how a gen map's key is compared with the one before it.
    ///
    /// **The key's encoding is built by this walk, not by [`encode`].** Encoding each key
    /// separately re-encodes every gen map inside it once per enclosing gen map, so a key
    /// nested 98 gen maps deep cost 191 ms on a 1 MB payload (the review of #233). Here each
    /// value is visited once, and a nested key's bytes are copied up once per level.
    fn value(&mut self, v: &Value, depth: usize, mut out: Option<&mut Vec<u8>>) -> Result<(), ValueError> {
        if depth > MAX_DEPTH {
            return Err(ValueError::TooDeep);
        }
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(ValueError::TooManyNodes);
        }
        self.add_size(1)?;
        // A scalar's bytes are exactly the encoder's, so they come from it.
        let scalar = |w: &mut Walk, n: usize, out: Option<&mut Vec<u8>>| {
            w.add_size(n)?;
            if let Some(out) = out { put_value(out, v); }
            Ok::<(), ValueError>(())
        };
        match v {
            Value::Unit => scalar(self, 0, out)?,
            Value::Bool(_) => scalar(self, 1, out)?,
            Value::Int64(_) => scalar(self, 8, out)?,
            Value::Timestamp(t) => {
                if !timestamp_is_storable(*t) {
                    return Err(ValueError::UnstorableTimestamp(*t));
                }
                scalar(self, 8, out)?;
            }
            Value::Date(d) => {
                if !date_is_storable(*d) {
                    return Err(ValueError::UnstorableDate(*d));
                }
                scalar(self, 4, out)?;
            }
            Value::Numeric(_) => scalar(self, 17, out)?,
            Value::Text(s) | Value::Party(s) | Value::ContractId(s) => scalar(self, 4 + s.len(), out)?,
            Value::Enum(c) => {
                check_name(c)?;
                scalar(self, 4 + c.len(), out)?;
            }
            Value::List(items) => {
                self.add_size(4)?;
                if let Some(o) = out.as_deref_mut() {
                    o.push(tag::LIST);
                    put_u32(o, items.len() as u32);
                }
                for it in items { self.value(it, depth + 1, out.as_deref_mut())?; }
            }
            Value::Optional(x) => {
                self.add_size(1)?;
                if let Some(o) = out.as_deref_mut() {
                    o.push(tag::OPTIONAL);
                    o.push(x.is_some() as u8);
                }
                if let Some(x) = x { self.value(x, depth + 1, out)?; }
            }
            Value::TextMap(m) | Value::Record(m) => {
                let record = matches!(v, Value::Record(_));
                self.add_size(4)?;
                if let Some(o) = out.as_deref_mut() {
                    o.push(if record { tag::RECORD } else { tag::TEXT_MAP });
                    put_u32(o, m.len() as u32);
                }
                for (k, x) in m {
                    if record { check_name(k)?; }
                    self.add_size(4 + k.len())?;
                    if let Some(o) = out.as_deref_mut() { put_bytes(o, k.as_bytes()); }
                    self.value(x, depth + 1, out.as_deref_mut())?;
                }
            }
            Value::GenMap(entries) => {
                self.add_size(4)?;
                if let Some(o) = out.as_deref_mut() {
                    o.push(tag::GEN_MAP);
                    put_u32(o, entries.len() as u32);
                }
                let mut prev: Option<Vec<u8>> = None;
                for (k, x) in entries {
                    let mut kb = Vec::new();
                    self.value(k, depth + 1, Some(&mut kb))?;
                    if let Some(p) = &prev {
                        order(p, &kb, "gen map")?;
                    }
                    if let Some(o) = out.as_deref_mut() { o.extend_from_slice(&kb); }
                    self.value(x, depth + 1, out.as_deref_mut())?;
                    prev = Some(kb);
                }
            }
            Value::Variant(c, x) => {
                check_name(c)?;
                self.add_size(4 + c.len())?;
                if let Some(o) = out.as_deref_mut() {
                    o.push(tag::VARIANT);
                    put_bytes(o, c.as_bytes());
                }
                self.value(x, depth + 1, out)?;
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------
// The strict decoder

/// A top-level payload's fields from its canonical bytes.
///
/// **Strict**, so that `encode(decode(b)) == b` for every `b` it accepts: two byte strings
/// never decode to one value, and a hash over the bytes a peer sent is the hash of the value
/// they mean. It refuses everything [`validate`] refuses, and also an unknown tag, trailing
/// bytes, a key out of order or repeated at any level, a bool or optional byte other than
/// 0 or 1, and text that is not UTF-8.
pub fn decode_fields(bytes: &[u8]) -> Result<BTreeMap<String, Value>, ValueError> {
    if bytes.len() > MAX_CANONICAL_BYTES {
        return Err(ValueError::TooLarge);
    }
    let mut r = Reader { buf: bytes, pos: 0, nodes: 0 };
    let fields = r.entries(1, "payload", true)?;
    if r.pos != bytes.len() {
        return Err(ValueError::TrailingBytes(bytes.len() - r.pos));
    }
    Ok(fields)
}

/// One value from its canonical bytes, such as a choice's result (#260, R3), by the strict
/// decoder [`decode_fields`] uses. It sits at depth 1, as [`validate_value`] places it, and
/// it refuses what that refuses, and trailing bytes.
pub fn decode_value(bytes: &[u8]) -> Result<Value, ValueError> {
    if bytes.len() > MAX_CANONICAL_BYTES {
        return Err(ValueError::TooLarge);
    }
    let mut r = Reader { buf: bytes, pos: 0, nodes: 0 };
    let v = r.value(1)?;
    if r.pos != bytes.len() {
        return Err(ValueError::TrailingBytes(bytes.len() - r.pos));
    }
    validate_value(&v)?;
    Ok(v)
}

struct Reader<'a> { buf: &'a [u8], pos: usize, nodes: usize }

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], ValueError> {
        let end = self.pos.checked_add(n).filter(|e| *e <= self.buf.len()).ok_or(ValueError::Truncated)?;
        let s = &self.buf[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn byte(&mut self) -> Result<u8, ValueError> { Ok(self.take(1)?[0]) }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], ValueError> {
        Ok(self.take(N)?.try_into().expect("take returns N bytes"))
    }
    fn u32(&mut self) -> Result<usize, ValueError> { Ok(u32::from_be_bytes(self.array()?) as usize) }
    fn string(&mut self) -> Result<String, ValueError> {
        let n = self.u32()?;
        let b = self.take(n)?;
        String::from_utf8(b.to_vec()).map_err(|_| ValueError::BadUtf8)
    }
    fn name(&mut self) -> Result<String, ValueError> {
        let n = self.string()?;
        check_name(&n)?;
        Ok(n)
    }

    /// A count, then that many (key, value) pairs with keys strictly ascending. `names`
    /// says whether a key must be a name (a payload's or a record's) or is free text (a
    /// text map's). Values are at `depth`.
    fn entries(&mut self, depth: usize, kind: &'static str, names: bool)
        -> Result<BTreeMap<String, Value>, ValueError>
    {
        let count = self.u32()?;
        let mut m = BTreeMap::new();
        let mut prev: Option<String> = None;
        for _ in 0..count {
            let k = if names { self.name()? } else { self.string()? };
            if let Some(p) = &prev {
                order(p.as_bytes(), k.as_bytes(), kind)?;
            }
            let x = self.value(depth)?;
            prev = Some(k.clone());
            m.insert(k, x);
        }
        Ok(m)
    }

    fn value(&mut self, depth: usize) -> Result<Value, ValueError> {
        if depth > MAX_DEPTH {
            return Err(ValueError::TooDeep);
        }
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(ValueError::TooManyNodes);
        }
        Ok(match self.byte()? {
            tag::INT64 => Value::Int64(i64::from_be_bytes(self.array()?)),
            tag::BOOL => match self.byte()? {
                0 => Value::Bool(false),
                1 => Value::Bool(true),
                b => return Err(ValueError::BadBool(b)),
            },
            tag::TEXT => Value::Text(self.string()?),
            tag::LIST => {
                let count = self.u32()?;
                // No `with_capacity(count)`: the count is the sender's, and each item
                // takes at least one byte, so the bytes bound the vector instead.
                let mut items = Vec::new();
                for _ in 0..count { items.push(self.value(depth + 1)?); }
                Value::List(items)
            }
            tag::TIMESTAMP => {
                let t = i64::from_be_bytes(self.array()?);
                if !timestamp_is_storable(t) {
                    return Err(ValueError::UnstorableTimestamp(t));
                }
                Value::Timestamp(t)
            }
            tag::UNIT => Value::Unit,
            tag::NUMERIC => {
                let scale = self.byte()?;
                let mantissa = i128::from_be_bytes(self.array()?);
                Value::Numeric(Numeric::new(mantissa, scale)?)
            }
            tag::DATE => {
                let d = i32::from_be_bytes(self.array()?);
                if !date_is_storable(d) {
                    return Err(ValueError::UnstorableDate(d));
                }
                Value::Date(d)
            }
            tag::PARTY => Value::Party(self.string()?),
            tag::CONTRACT_ID => Value::ContractId(self.string()?),
            tag::OPTIONAL => match self.byte()? {
                0 => Value::Optional(None),
                1 => Value::Optional(Some(Box::new(self.value(depth + 1)?))),
                b => return Err(ValueError::BadOptional(b)),
            },
            tag::TEXT_MAP => Value::TextMap(self.entries(depth + 1, "text map", false)?),
            tag::GEN_MAP => {
                let count = self.u32()?;
                let mut entries = Vec::new();
                let mut prev: Option<&[u8]> = None;
                for _ in 0..count {
                    let start = self.pos;
                    let k = self.value(depth + 1)?;
                    let kb = &self.buf[start..self.pos];
                    if let Some(p) = prev {
                        order(p, kb, "gen map")?;
                    }
                    prev = Some(kb);
                    let x = self.value(depth + 1)?;
                    entries.push((k, x));
                }
                Value::GenMap(entries)
            }
            tag::RECORD => Value::Record(self.entries(depth + 1, "record", true)?),
            tag::VARIANT => {
                let c = self.name()?;
                Value::Variant(c, Box::new(self.value(depth + 1)?))
            }
            tag::ENUM => Value::Enum(self.name()?),
            t => return Err(ValueError::UnknownTag(t)),
        })
    }
}

/// `prev` strictly before `next`, or the error naming which way it failed.
fn order(prev: &[u8], next: &[u8], kind: &'static str) -> Result<(), ValueError> {
    match prev.cmp(next) {
        std::cmp::Ordering::Less => Ok(()),
        std::cmp::Ordering::Equal => Err(ValueError::Duplicate(kind)),
        std::cmp::Ordering::Greater => Err(ValueError::Unsorted(kind)),
    }
}

impl From<i64> for Value { fn from(v: i64) -> Self { Value::Int64(v) } }
impl From<bool> for Value { fn from(v: bool) -> Self { Value::Bool(v) } }
impl From<&str> for Value { fn from(v: &str) -> Self { Value::Text(v.to_string()) } }
impl From<String> for Value { fn from(v: String) -> Self { Value::Text(v) } }
impl From<Numeric> for Value { fn from(v: Numeric) -> Self { Value::Numeric(v) } }
// A list literal, so `fm!{"tags" => vec!["a", "b"]}` works.
impl<T: Into<Value>> From<Vec<T>> for Value {
    fn from(v: Vec<T>) -> Self { Value::List(v.into_iter().map(Into::into).collect()) }
}
// No `From<i64>` for Timestamp: i64 already means Int64. A test that wants a timestamp
// writes `Value::Timestamp(micros)` directly. Party and ContractId are written out too,
// because a `&str` already means Text.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fieldmap::{canonical_bytes, FieldMap};
    use crate::fm;

    fn text_map(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    /// One value of every kind, in tag order. A new kind goes here, and the tests below
    /// then cover it.
    fn every_kind() -> Vec<Value> {
        vec![
            Value::Int64(-3),
            Value::Bool(true),
            Value::Text("t".into()),
            Value::List(vec![Value::Int64(1)]),
            Value::Timestamp(1_700_000_000_000_000),
            Value::Unit,
            Value::Numeric(Numeric::new(-12_345, 2).unwrap()),
            Value::Date(19_000),
            Value::Party("alice::1220ab".into()),
            Value::ContractId("00ab".into()),
            Value::Optional(Some(Box::new(Value::Unit))),
            Value::TextMap(text_map(&[("k y", Value::Bool(false))])),
            Value::gen_map(vec![(Value::Int64(2), Value::Text("b".into())),
                                (Value::Int64(1), Value::Text("a".into()))]).unwrap(),
            Value::Record(text_map(&[("x", Value::Int64(1)), ("y", Value::Unit)])),
            Value::Variant("Some_thing".into(), Box::new(Value::Int64(4))),
            Value::Enum("Red".into()),
        ]
    }

    fn payload(v: Value) -> FieldMap { fm!{"v" => v} }

    fn round_trip(fm: &FieldMap) -> FieldMap {
        let bytes = canonical_bytes(fm);
        let back = FieldMap::decode(&bytes).expect("a canonical encoding decodes");
        assert_eq!(canonical_bytes(&back), bytes, "encode(decode(b)) == b");
        back
    }

    /// Every kind has its own tag, and the tags are V2's table: the first five unchanged.
    /// Two kinds sharing a tag would let two distinct payloads mint one contract id.
    #[test]
    fn a_single_value_round_trips_and_trailing_bytes_are_refused() {
        for v in every_kind() {
            let b = encode(&v);
            assert_eq!(decode_value(&b).unwrap(), v);
            let mut longer = b.clone();
            longer.push(0);
            assert!(matches!(decode_value(&longer), Err(ValueError::TrailingBytes(1))));
        }
    }

    #[test]
    fn every_kind_has_its_own_tag_in_table_order() {
        let tags: Vec<u8> = every_kind().iter().map(|v| encode(v)[0]).collect();
        assert_eq!(tags, (0x01..=0x10).collect::<Vec<u8>>());
    }

    #[test]
    fn every_kind_round_trips_and_validates() {
        for v in every_kind() {
            let fm = payload(v.clone());
            fm.validate().unwrap_or_else(|e| panic!("{v:?}: {e}"));
            assert_eq!(round_trip(&fm), fm, "{v:?}");
        }
        let all = FieldMap(every_kind().into_iter().enumerate()
            .map(|(i, v)| (format!("f{i:02}"), v)).collect());
        assert_eq!(round_trip(&all), all);
    }

    /// No encoding is a prefix of another, over every pair of kinds and a few sizes of
    /// each. Prefix-freeness is what lets a concatenation split one way only.
    #[test]
    fn no_encoding_is_a_prefix_of_another() {
        let mut values = every_kind();
        values.extend([
            Value::Int64(0), Value::Text(String::new()), Value::List(Vec::new()),
            Value::Optional(None), Value::TextMap(BTreeMap::new()), Value::GenMap(Vec::new()),
            Value::Record(BTreeMap::new()), Value::Variant("A".into(), Box::new(Value::Unit)),
            Value::Enum("A".into()), Value::Party(String::new()), Value::ContractId(String::new()),
        ]);
        let encodings: Vec<Vec<u8>> = values.iter().map(encode).collect();
        for (i, a) in encodings.iter().enumerate() {
            for (j, b) in encodings.iter().enumerate() {
                if i != j && a != b {
                    assert!(!b.starts_with(a), "{:?} is a prefix of {:?}", values[i], values[j]);
                }
            }
        }
    }

    /// The flat kinds keep their bytes, so a payload of only those keeps its contract id.
    /// The literal is the encoding the flat `Scalar` produced at 2d227cc.
    #[test]
    fn a_flat_payload_keeps_its_old_bytes() {
        let fm = fm!{"n" => 5i64, "b" => true, "s" => "x", "xs" => vec![1i64],
                     "t" => Value::Timestamp(1)};
        let mut want = vec![0, 0, 0, 5];
        want.extend([0, 0, 0, 1, b'b', 0x02, 1]);
        want.extend([0, 0, 0, 1, b'n', 0x01, 0, 0, 0, 0, 0, 0, 0, 5]);
        want.extend([0, 0, 0, 1, b's', 0x03, 0, 0, 0, 1, b'x']);
        want.extend([0, 0, 0, 1, b't', 0x05, 0, 0, 0, 0, 0, 0, 0, 1]);
        want.extend([0, 0, 0, 2, b'x', b's', 0x04, 0, 0, 0, 1, 0x01, 0, 0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(canonical_bytes(&fm), want);
    }

    /// A party was text in the flat payload. It is a kind of its own now, so the two no
    /// longer hash alike.
    #[test]
    fn a_party_and_text_of_the_same_string_do_not_alias() {
        assert_ne!(encode(&Value::Party("a".into())), encode(&Value::Text("a".into())));
        assert_ne!(encode(&Value::ContractId("a".into())), encode(&Value::Party("a".into())));
    }

    /// `Some(Unit)` and `None` differ only by the presence byte.
    #[test]
    fn some_unit_and_none_differ() {
        let some = encode(&Value::Optional(Some(Box::new(Value::Unit))));
        let none = encode(&Value::Optional(None));
        assert_ne!(some, none);
        assert_eq!(some, vec![0x0B, 1, 0x06]);
        assert_eq!(none, vec![0x0B, 0]);
    }

    #[test]
    fn a_numeric_keeps_its_scale() {
        let a = Value::Numeric(Numeric::new(10, 1).unwrap());
        let b = Value::Numeric(Numeric::new(100, 2).unwrap());
        assert_ne!(encode(&a), encode(&b));
    }

    /// The bounds of a numeric, at the boundary: 10^38 - 1 is the largest mantissa.
    #[test]
    fn a_numeric_is_bounded_at_ten_to_the_thirty_eight() {
        let max = NUMERIC_BOUND - 1;
        assert!(Numeric::new(max, 37).is_ok());
        assert!(Numeric::new(-max, 0).is_ok());
        assert_eq!(Numeric::new(NUMERIC_BOUND, 0), Err(ValueError::NumericRange));
        assert_eq!(Numeric::new(-NUMERIC_BOUND, 0), Err(ValueError::NumericRange));
        assert_eq!(Numeric::new(i128::MIN, 0), Err(ValueError::NumericRange));
        assert_eq!(Numeric::new(0, 38), Err(ValueError::NumericScale(38)));
    }

    #[test]
    fn a_numeric_prints_its_scale_digits() {
        let n = |m, s| Numeric::new(m, s).unwrap().to_string();
        assert_eq!(n(-12_345, 2), "-123.45");
        assert_eq!(n(5, 3), "0.005");
        assert_eq!(n(-5, 1), "-0.5");
        assert_eq!(n(100, 2), "1.00");
        assert_eq!(n(7, 0), "7");
        assert_eq!(n(0, 2), "0.00");
        assert_eq!(n(NUMERIC_BOUND - 1, 37), format!("9.{}", "9".repeat(37)));
    }

    #[test]
    fn a_gen_map_sorts_by_key_encoding_and_refuses_a_duplicate() {
        let a = Value::gen_map(vec![(Value::Int64(2), Value::Unit), (Value::Int64(1), Value::Unit)]).unwrap();
        assert_eq!(a, Value::GenMap(vec![(Value::Int64(1), Value::Unit), (Value::Int64(2), Value::Unit)]));
        assert_eq!(Value::gen_map(vec![(Value::Unit, Value::Int64(1)), (Value::Unit, Value::Int64(2))]),
                   Err(ValueError::Duplicate("gen map")));
    }

    #[test]
    fn validate_refuses_a_gen_map_out_of_order_or_repeated() {
        let unsorted = Value::GenMap(vec![(Value::Int64(2), Value::Unit), (Value::Int64(1), Value::Unit)]);
        assert_eq!(payload(unsorted.clone()).validate(), Err(ValueError::Unsorted("gen map")));
        let repeated = Value::GenMap(vec![(Value::Int64(1), Value::Unit), (Value::Int64(1), Value::Bool(true))]);
        assert_eq!(payload(repeated).validate(), Err(ValueError::Duplicate("gen map")));
        // The encoder sorts anyway, so even an unvalidated value hashes canonically.
        let sorted = Value::GenMap(vec![(Value::Int64(1), Value::Unit), (Value::Int64(2), Value::Unit)]);
        assert_eq!(encode(&unsorted), encode(&sorted));
    }

    #[test]
    fn names_are_identifiers() {
        for good in ["a", "_", "A_1", "snake_case", &"x".repeat(MAX_NAME_BYTES)] {
            assert!(is_name(good), "{good}");
        }
        for bad in ["", "1a", "a.b", "a-b", "a b", "é", &"x".repeat(MAX_NAME_BYTES + 1)] {
            assert!(!is_name(bad), "{bad}");
        }
    }

    /// The name rule holds at every level: a field, a nested record's field, a
    /// constructor. A text map's key is data, so it is free.
    #[test]
    fn validate_applies_the_name_rule_at_every_level() {
        let bad = || "a.b".to_string();
        assert_eq!(FieldMap(text_map(&[("a.b", Value::Unit)])).validate(), Err(ValueError::BadName(bad())));
        assert_eq!(payload(Value::Record(text_map(&[("a.b", Value::Unit)]))).validate(),
                   Err(ValueError::BadName(bad())));
        assert_eq!(payload(Value::Variant(bad(), Box::new(Value::Unit))).validate(),
                   Err(ValueError::BadName(bad())));
        assert_eq!(payload(Value::Enum(bad())).validate(), Err(ValueError::BadName(bad())));
        assert_eq!(payload(Value::TextMap(text_map(&[("a.b", Value::Unit), ("", Value::Unit)]))).validate(), Ok(()));
    }

    fn nested(depth: usize) -> Value {
        let mut v = Value::Unit;
        for _ in 1..depth { v = Value::List(vec![v]); }
        v
    }

    /// The boundary: a field's value nested exactly 100 deep is accepted, 101 is refused,
    /// by both the check and the decoder.
    #[test]
    fn depth_is_bounded_at_exactly_one_hundred() {
        let ok = payload(nested(MAX_DEPTH));
        assert_eq!(ok.validate(), Ok(()));
        assert_eq!(round_trip(&ok), ok);
        let deep = payload(nested(MAX_DEPTH + 1));
        assert_eq!(deep.validate(), Err(ValueError::TooDeep));
        assert_eq!(FieldMap::decode(&canonical_bytes(&deep)), Err(ValueError::TooDeep));
    }

    /// Each container kind adds a level, not only a list.
    #[test]
    fn every_container_adds_a_level() {
        let wraps: Vec<fn(Value) -> Value> = vec![
            |v| Value::Optional(Some(Box::new(v))),
            |v| Value::TextMap(BTreeMap::from([("k".into(), v)])),
            |v| Value::GenMap(vec![(Value::Unit, v)]),
            |v| Value::GenMap(vec![(v, Value::Unit)]),
            |v| Value::Record(BTreeMap::from([("k".into(), v)])),
            |v| Value::Variant("C".into(), Box::new(v)),
        ];
        for wrap in wraps {
            let fm = payload(wrap(nested(MAX_DEPTH)));
            assert_eq!(fm.validate(), Err(ValueError::TooDeep));
            assert_eq!(FieldMap::decode(&canonical_bytes(&fm)), Err(ValueError::TooDeep));
        }
    }

    /// The decoder stops at the depth limit while reading, so bytes claiming a far
    /// deeper value cost no more stack than the limit allows.
    #[test]
    fn the_decoder_refuses_a_deep_value_before_reading_it_all() {
        let mut bytes = vec![0, 0, 0, 1, 0, 0, 0, 1, b'v'];
        for _ in 0..100_000 { bytes.extend([0x04, 0, 0, 0, 1]); }
        assert_eq!(FieldMap::decode(&bytes), Err(ValueError::TooDeep));
    }

    #[test]
    fn nodes_are_bounded() {
        let at = payload(Value::List(vec![Value::Unit; MAX_NODES - 1]));
        assert_eq!(at.validate(), Ok(()));
        assert_eq!(round_trip(&at), at);
        let over = payload(Value::List(vec![Value::Unit; MAX_NODES]));
        assert_eq!(over.validate(), Err(ValueError::TooManyNodes));
        assert_eq!(FieldMap::decode(&canonical_bytes(&over)), Err(ValueError::TooManyNodes));
    }

    /// `validate` counts the size it would encode to, so it must agree with the encoder,
    /// byte for byte, at the limit.
    #[test]
    fn size_is_bounded_at_exactly_one_mebibyte() {
        // 4 (count) + 4 + 1 (name "v") + 1 (tag) + 4 (length) + text = the payload.
        let text = |n: usize| payload(Value::Text("x".repeat(n)));
        let at = text(MAX_CANONICAL_BYTES - 14);
        assert_eq!(canonical_bytes(&at).len(), MAX_CANONICAL_BYTES);
        assert_eq!(at.validate(), Ok(()));
        assert_eq!(round_trip(&at), at);
        let over = text(MAX_CANONICAL_BYTES - 13);
        assert_eq!(over.validate(), Err(ValueError::TooLarge));
        assert_eq!(FieldMap::decode(&canonical_bytes(&over)), Err(ValueError::TooLarge));
    }

    #[test]
    fn validate_counts_the_same_size_the_encoder_writes() {
        let all = FieldMap(every_kind().into_iter().enumerate()
            .map(|(i, v)| (format!("f{i}"), v)).collect());
        let mut w = Walk { nodes: 0, size: 4 };
        for (k, v) in &all.0 {
            w.add_size(4 + k.len()).unwrap();
            w.value(v, 1, None).unwrap();
        }
        assert_eq!(w.size, canonical_bytes(&all).len());
    }

    /// The walk builds a gen map's key encoding itself, so it must write the encoder's
    /// bytes exactly, for every kind. A difference would compare keys in an order the
    /// decoder does not, and two peers would disagree about which payloads are valid.
    #[test]
    fn the_walk_writes_the_encoders_bytes_for_every_kind() {
        let mut kinds = every_kind();
        kinds.push(Value::Optional(None));
        kinds.push(Value::gen_map(vec![
            (Value::gen_map(vec![(Value::Text("k".into()), Value::Unit)]).unwrap(), Value::Int64(1)),
            (Value::Record(text_map(&[("a", Value::Unit)])), Value::Int64(2)),
        ]).unwrap());
        for v in kinds {
            let mut w = Walk { nodes: 0, size: 0 };
            let mut out = Vec::new();
            w.value(&v, 1, Some(&mut out)).unwrap();
            assert_eq!(out, encode(&v), "{v:?}");
        }
    }

    /// A key nested in gen-map keys 98 deep, around 1 MB of text: the walk visits each
    /// value once, so it stays near the decoder's cost rather than growing with depth
    /// squared. In a debug build it took 9 ms, and 492 ms with each key encoded on its own as
    /// before (measured 2026-12-03), so the bound sits between the two.
    #[test]
    fn a_deeply_nested_gen_map_key_validates_in_linear_time() {
        let mut v = Value::Text("x".repeat(MAX_CANONICAL_BYTES - 4_096));
        for _ in 0..98 { v = Value::GenMap(vec![(v, Value::Unit)]); }
        let fm = payload(v);
        let start = std::time::Instant::now();
        assert_eq!(fm.validate(), Ok(()));
        let took = start.elapsed();
        assert!(took < std::time::Duration::from_millis(100), "validate took {took:?}");
    }

    #[test]
    fn timestamps_and_dates_must_be_storable_at_any_depth() {
        assert_eq!(payload(Value::List(vec![Value::Timestamp(i64::MAX)])).validate(),
                   Err(ValueError::UnstorableTimestamp(i64::MAX)));
        assert_eq!(payload(Value::Optional(Some(Box::new(Value::Date(i32::MAX))))).validate(),
                   Err(ValueError::UnstorableDate(i32::MAX)));
        assert!(date_is_storable(0) && date_is_storable(-719_162) && date_is_storable(2_932_896));
        assert!(!date_is_storable(i32::MIN));
    }

    /// Bytes with one field `v` holding `body`, a value's encoding.
    fn one_field(body: &[u8]) -> Vec<u8> {
        let mut b = vec![0, 0, 0, 1, 0, 0, 0, 1, b'v'];
        b.extend_from_slice(body);
        b
    }

    /// Each rejection of the strict decoder, one by one.
    #[test]
    fn the_decoder_refuses_every_malformed_input() {
        let d = |b: Vec<u8>| FieldMap::decode(&b);
        assert_eq!(d(vec![]), Err(ValueError::Truncated), "empty bytes: a dropped field");
        assert_eq!(d(vec![0, 0, 0, 0, 9]), Err(ValueError::TrailingBytes(1)));
        assert_eq!(d(one_field(&[0x11])), Err(ValueError::UnknownTag(0x11)));
        assert_eq!(d(one_field(&[0x00])), Err(ValueError::UnknownTag(0x00)));
        assert_eq!(d(one_field(&[0x02, 2])), Err(ValueError::BadBool(2)));
        assert_eq!(d(one_field(&[0x0B, 2])), Err(ValueError::BadOptional(2)));
        assert_eq!(d(one_field(&[0x03, 0, 0, 0, 1, 0xFF])), Err(ValueError::BadUtf8));
        assert_eq!(d(one_field(&[0x03, 0, 0, 0, 5, b'a'])), Err(ValueError::Truncated));
        assert_eq!(d(one_field(&[0x01, 0, 0])), Err(ValueError::Truncated));
        let mut scale = vec![0x07, 38];
        scale.extend([0; 16]);
        assert_eq!(d(one_field(&scale)), Err(ValueError::NumericScale(38)));
        let mut range = vec![0x07, 0];
        range.extend(NUMERIC_BOUND.to_be_bytes());
        assert_eq!(d(one_field(&range)), Err(ValueError::NumericRange));
        let mut ts = vec![0x05];
        ts.extend(i64::MIN.to_be_bytes());
        assert_eq!(d(one_field(&ts)), Err(ValueError::UnstorableTimestamp(i64::MIN)));
        let mut date = vec![0x08];
        date.extend(i32::MAX.to_be_bytes());
        assert_eq!(d(one_field(&date)), Err(ValueError::UnstorableDate(i32::MAX)));
        assert_eq!(d(one_field(&[0x10, 0, 0, 0, 1, b'1'])), Err(ValueError::BadName("1".into())));
        assert_eq!(d(vec![0, 0, 0, 1, 0, 0, 0, 1, b'.', 0x06]), Err(ValueError::BadName(".".into())));
        // A count far beyond the bytes fails on the bytes, not on an allocation.
        assert_eq!(d(one_field(&[0x04, 0xFF, 0xFF, 0xFF, 0xFF])), Err(ValueError::Truncated));
        let mut big = vec![0; 4];
        big.resize(MAX_CANONICAL_BYTES + 1, 0);
        assert_eq!(d(big), Err(ValueError::TooLarge));
    }

    /// Keys out of order or repeated, at every keyed level. Without this check two byte
    /// strings decode to one value, and a hash over a peer's bytes is not canonical.
    #[test]
    fn the_decoder_refuses_unsorted_or_repeated_keys_at_every_level() {
        let unit = |name: &[u8]| { let mut b = vec![0, 0, 0, name.len() as u8]; b.extend(name); b.push(0x06); b };
        let entries = |count: u8, names: &[&[u8]]| {
            let mut b = vec![0, 0, 0, count];
            for n in names { b.extend(unit(n)); }
            b
        };
        let top = |names: &[&[u8]]| FieldMap::decode(&entries(names.len() as u8, names));
        assert_eq!(top(&[b"b", b"a"]), Err(ValueError::Unsorted("payload")));
        assert_eq!(top(&[b"a", b"a"]), Err(ValueError::Duplicate("payload")));
        for (tag, kind) in [(0x0E, "record"), (0x0C, "text map")] {
            let mut b = vec![tag];
            b.extend(entries(2, &[b"b", b"a"]));
            assert_eq!(FieldMap::decode(&one_field(&b)), Err(ValueError::Unsorted(kind)));
            let mut b = vec![tag];
            b.extend(entries(2, &[b"a", b"a"]));
            assert_eq!(FieldMap::decode(&one_field(&b)), Err(ValueError::Duplicate(kind)));
        }
        let gen_map = |k1: u8, k2: u8| {
            let mut b = vec![0x0D, 0, 0, 0, 2];
            for k in [k1, k2] { b.extend([0x02, k, 0x06]); }
            FieldMap::decode(&one_field(&b))
        };
        assert!(gen_map(0, 1).is_ok());
        assert_eq!(gen_map(1, 0), Err(ValueError::Unsorted("gen map")));
        assert_eq!(gen_map(1, 1), Err(ValueError::Duplicate("gen map")));
    }

    /// The contract crate cannot depend on this one, so it writes the store's range as two
    /// constants of its own. This pins them to the range `timestamp_is_storable` reads.
    #[test]
    fn the_contract_crates_timestamp_bounds_are_the_stores() {
        use altcanton_contract::Timestamp;
        assert!(timestamp_is_storable(Timestamp::MIN.micros()));
        assert!(!timestamp_is_storable(Timestamp::MIN.micros() - 1));
        assert!(timestamp_is_storable(Timestamp::MAX.micros()));
        assert!(!timestamp_is_storable(Timestamp::MAX.micros() + 1));
    }

    /// The same for `Date`'s two constants against `date_is_storable`.
    #[test]
    fn the_contract_crates_date_bounds_are_the_stores() {
        use altcanton_contract::Date;
        assert!(date_is_storable(Date::MIN.days()));
        assert!(!date_is_storable(Date::MIN.days() - 1));
        assert!(date_is_storable(Date::MAX.days()));
        assert!(!date_is_storable(Date::MAX.days() + 1));
    }
}
