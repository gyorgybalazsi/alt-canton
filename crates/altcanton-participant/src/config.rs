//! Minimal CLI config for the participant binary (spec §5):
//! `--id <node-id> --parties <p1,p2,...> --synchronizer <addr>`, where `<addr>`
//! is an `http://host:port` URI (a tonic client endpoint — note this differs
//! from the synchronizer's bare-`host:port` `--listen`).
//! `--parties` is carried for node identity/wiring but unused by 3a logic, so
//! it is treated as **optional** here (defaults to empty); it becomes
//! load-bearing in 3b/3d.

#[derive(Debug)]
pub struct ParticipantConfig {
    pub id: String,
    pub parties: Vec<String>,
    pub synchronizer: String,
}

impl ParticipantConfig {
    /// Parse args (excluding argv[0]). Returns a human-readable error string.
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<ParticipantConfig, String> {
        let mut id = None;
        let mut parties: Option<Vec<String>> = None;
        let mut synchronizer = None;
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
                other => return Err(format!("unexpected arg: {other}")),
            }
        }
        Ok(ParticipantConfig {
            id: id.ok_or("--id is required")?,
            parties: parties.unwrap_or_default(),
            synchronizer: synchronizer.ok_or("--synchronizer is required")?,
        })
    }
}
