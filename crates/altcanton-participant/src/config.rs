//! Minimal CLI config for the participant binary (spec §5):
//! `--id <node-id> --parties <p1,p2,...> --synchronizer <addr> [--submit <payload>]`,
//! where `<addr>` is an `http://host:port` URI (a tonic client endpoint — note
//! this differs from the synchronizer's bare-`host:port` `--listen`).
//! `--parties` names the parties this node hosts. From 3b it is load-bearing:
//! it is the set the view projects to. It stays **optional** (defaults to
//! empty), which leaves the 3a transport-only behaviour available.
//! `--store-uri`/`--store-user`/`--store-pass` address the participant's own
//! Neo4j store (3b). Without `--store-uri` the node keeps the 3a behaviour and
//! only logs the ordered stream.
//! `--submit <payload>` is optional: if given, the node submits that payload
//! (as UTF-8 bytes) once after subscribing (spec §5 — the participant `Submit`s).

#[derive(Debug)]
pub struct ParticipantConfig {
    pub id: String,
    pub parties: Vec<String>,
    pub synchronizer: String,
    pub submit: Option<String>,
    pub store_uri: Option<String>,
    pub store_user: Option<String>,
    pub store_pass: Option<String>,
}

impl ParticipantConfig {
    /// Parse args (excluding argv[0]). Returns a human-readable error string.
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<ParticipantConfig, String> {
        let mut id = None;
        let mut parties: Option<Vec<String>> = None;
        let mut synchronizer = None;
        let mut submit = None;
        let mut store_uri = None;
        let mut store_user = None;
        let mut store_pass = None;
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--id" => id = Some(it.next().ok_or("--id needs a value")?),
                "--parties" => {
                    let raw = it.next().ok_or("--parties needs a value")?;
                    parties = Some(
                        raw.split(',')
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                            .collect(),
                    );
                }
                "--synchronizer" => synchronizer = Some(it.next().ok_or("--synchronizer needs a value")?),
                "--submit" => submit = Some(it.next().ok_or("--submit needs a value")?),
                "--store-uri" => store_uri = Some(it.next().ok_or("--store-uri needs a value")?),
                "--store-user" => store_user = Some(it.next().ok_or("--store-user needs a value")?),
                "--store-pass" => store_pass = Some(it.next().ok_or("--store-pass needs a value")?),
                other => return Err(format!("unexpected arg: {other}")),
            }
        }
        Ok(ParticipantConfig {
            id: id.ok_or("--id is required")?,
            parties: parties.unwrap_or_default(),
            synchronizer: synchronizer.ok_or("--synchronizer is required")?,
            submit,
            store_uri,
            store_user,
            store_pass,
        })
    }
}
