//! Minimal CLI config for the synchronizer binary (spec §5): `--listen <addr>`,
//! where `<addr>` is a bare `host:port` (parsed as a `SocketAddr` by the binary).
//! Note the asymmetry with the participant's `--synchronizer`, which is an
//! `http://host:port` URI (a tonic client endpoint).

#[derive(Debug)]
pub struct SyncConfig {
    pub listen: String,
}

impl SyncConfig {
    /// Parse args (excluding argv[0]). Returns a human-readable error string.
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<SyncConfig, String> {
        let mut listen = None;
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--listen" => listen = Some(it.next().ok_or("--listen needs a value")?),
                other => return Err(format!("unexpected arg: {other}")),
            }
        }
        Ok(SyncConfig { listen: listen.ok_or("--listen is required")? })
    }
}
