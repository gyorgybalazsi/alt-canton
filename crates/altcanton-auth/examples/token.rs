//! Mint a bearer token for a node started with `--auth unsafe-hmac256=<secret file>` (issue #317's
//! design, section 6): `just token <secret file> <user> [<audience>]`.
//!
//! ```text
//! cargo run -p altcanton-auth --example token -- <secret file> <user> [<audience>] [--ttl <seconds>]
//! ```
//!
//! The audience is the node's: `https://daml.com/jwt/aud/participant/<participant id>` for a
//! participant, `https://daml.com/jwt/aud/synchronizer/<domain>` for a synchronizer's admin
//! service. Left out, it is the participant `participant1`'s. The token expires after `--ttl`
//! seconds, an hour by default: a node refuses a token without `exp`, or one that lives longer
//! than its `--auth-max-token-lifetime` (24 h by default). The secret file is read as the node
//! reads it, with one trailing newline dropped.
//!
//! **For demos and tests only.** Whoever holds the secret can mint any user's token.

use altcanton_auth::jwt::{mint_unsafe_hmac256, now_secs, participant_audience};

const USAGE: &str = "usage: token <secret file> <user> [<audience>] [--ttl <seconds>]";

fn main() -> Result<(), String> {
    let mut ttl: i64 = 3600;
    let mut positional = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--ttl" {
            let v = args.next().ok_or("--ttl needs a value")?;
            ttl = v.parse().map_err(|_| format!("--ttl: not a number of seconds: {v}"))?;
            if ttl <= 0 { return Err("--ttl must be above 0".into()); }
        } else {
            positional.push(a);
        }
    }
    let (secret, user, audience) = match positional.as_slice() {
        [s, u] => (s, u, participant_audience("participant1")),
        [s, u, a] => (s, u, a.clone()),
        _ => return Err(USAGE.into()),
    };
    altcanton_auth::rights::check_user_id(user)?;
    let raw = std::fs::read(secret).map_err(|e| format!("{secret}: {e}"))?;
    // The same trimming as the verifier's `--auth unsafe-hmac256` load.
    let raw = raw.strip_suffix(b"\n").unwrap_or(&raw);
    let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
    println!("{}", mint_unsafe_hmac256(raw, user, &audience, Some(now_secs() + ttl))?);
    Ok(())
}
