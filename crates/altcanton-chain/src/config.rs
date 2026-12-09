//! The Solana ordering design's flags, in one place because both binaries take them.
//!
//! **One parser, two callers.** `altcanton-participant` and `altcanton-sync` each keep their own
//! argument loop and their own error strings, and hand an unrecognised flag to
//! [`ChainOptions::parse_arg`]. A second copy of these eight flags would let the two binaries
//! disagree about a default, and a node whose poll interval differs from its synchronizer's is a
//! configuration fault nothing reports.

use crate::relay::{MemberKeys, MemberView};
use altcanton_auth::tls::{ClientTls, ClientTlsFlags, RELAY_FLAGS};
use solana_address::Address;
use solana_keypair::Keypair;
use std::path::PathBuf;
use std::time::Duration;

/// Which ordering path a node runs. `grpc` is the default, so every command line that worked
/// before the Solana ordering design still works.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ordering {
    #[default]
    Grpc,
    Solana,
}

/// The eight flags both binaries take, as parsed. Every one except `--ordering` is unused under
/// `--ordering grpc`, and [`ChainOptions::resolve`] is what refuses a missing one under `solana`.
#[derive(Debug)]
pub struct ChainOptions {
    pub ordering: Ordering,
    pub rpc_url: Option<String>,
    pub relay: Option<String>,
    /// The relay's public key. **The counter's address derives from it**, so a node with the
    /// wrong one reads another counter, or none. The design's flag list missed it: a participant
    /// takes no `--relay-keypair`, and the topology ledger names members rather than the relay.
    pub relay_key: Option<Address>,
    pub keypair: Option<PathBuf>,
    pub fetch_timeout: Duration,
    pub finality_timeout: Duration,
    pub poll_interval: Duration,
    /// `--relay-ca` (issue #317's design, D1): the CA the relay's certificate is checked by, for
    /// an `https://` `--relay`.
    pub relay_tls: ClientTlsFlags,
}

impl Default for ChainOptions {
    fn default() -> ChainOptions {
        ChainOptions {
            ordering: Ordering::Grpc,
            rpc_url: None,
            relay: None,
            relay_key: None,
            keypair: None,
            fetch_timeout: crate::reader::DEFAULT_FETCH_TIMEOUT,
            finality_timeout: DEFAULT_FINALITY_TIMEOUT,
            poll_interval: crate::reader::DEFAULT_POLL_INTERVAL,
            relay_tls: ClientTlsFlags::new(RELAY_FLAGS),
        }
    }
}

/// How long a submitter waits for its order to resolve, when `--finality-timeout-ms` is not given.
/// One submit measured 2.39 s to 2.73 s from call to finalized sequence, and a send that never
/// reached the cluster expired after 11.1 s to 12.4 s, so this is about twice the slowest case.
pub const DEFAULT_FINALITY_TIMEOUT: Duration = Duration::from_millis(30_000);

impl ChainOptions {
    /// Read one flag. `Ok(false)` means the flag is not one of these, and the caller reports it.
    pub fn parse_arg(
        &mut self,
        flag: &str,
        it: &mut impl Iterator<Item = String>,
    ) -> Result<bool, String> {
        let mut value = |flag: &str| it.next().ok_or(format!("{flag} needs a value"));
        match flag {
            "--ordering" => {
                self.ordering = match value(flag)?.as_str() {
                    "grpc" => Ordering::Grpc,
                    "solana" => Ordering::Solana,
                    other => return Err(format!("--ordering: not grpc or solana: {other}")),
                }
            }
            "--rpc-url" => self.rpc_url = Some(value(flag)?),
            "--relay" => self.relay = Some(value(flag)?),
            "--relay-key" => {
                let raw = value(flag)?;
                self.relay_key =
                    Some(raw.parse().map_err(|e| format!("--relay-key: not an address: {e}"))?);
            }
            "--keypair" => self.keypair = Some(PathBuf::from(value(flag)?)),
            "--fetch-timeout-ms" => self.fetch_timeout = millis(flag, &value(flag)?)?,
            "--finality-timeout-ms" => self.finality_timeout = millis(flag, &value(flag)?)?,
            "--poll-interval-ms" => self.poll_interval = millis(flag, &value(flag)?)?,
            _ => return self.relay_tls.parse_arg(flag, it),
        }
        Ok(true)
    }

    /// The first of these flags that was given, or `None` if none was.
    ///
    /// **`--ordering grpc` ignores every one of them**, so a command line carrying the whole
    /// chain configuration and no `--ordering solana` would start an in-memory sequencer and
    /// drop the rest in silence. Each binary asks this and refuses. `--relay-key` is checked
    /// before `--keypair` only so that the message is stable.
    pub fn given(&self) -> Option<&'static str> {
        [
            ("--rpc-url", self.rpc_url.is_some()),
            ("--relay", self.relay.is_some()),
            ("--relay-key", self.relay_key.is_some()),
            ("--keypair", self.keypair.is_some()),
            ("--relay-ca", self.relay_tls.given().is_some()),
        ]
        .into_iter()
        .find_map(|(flag, given)| given.then_some(flag))
    }

    /// Everything `--ordering solana` needs, or `None` under `--ordering grpc`.
    ///
    /// **It reads the keypair file here**, so a node with an unreadable key fails at start-up
    /// rather than at its first submit, where the failure would read as a chain fault.
    pub fn resolve(self) -> Result<Option<ChainConfig>, String> {
        if self.ordering == Ordering::Grpc {
            return Ok(None);
        }
        let path = self.keypair.ok_or("--ordering solana requires --keypair")?;
        let keypair = solana_keypair::read_keypair_file(&path)
            .map_err(|e| format!("--keypair {}: {e}", path.display()))?;
        let rpc_url = self.rpc_url.ok_or("--ordering solana requires --rpc-url")?;
        let relay = self.relay.ok_or("--ordering solana requires --relay")?;
        let relay_tls = self.relay_tls.resolve()?;
        // Checked here rather than at the first fetch, where a scheme mismatch would read as a
        // relay fault.
        altcanton_auth::tls::endpoint(&relay, relay_tls.as_ref()).map_err(|e| format!("--relay {e}"))?;
        Ok(Some(ChainConfig {
            rpc_url,
            relay,
            relay_tls,
            relay_key: self.relay_key.ok_or("--ordering solana requires --relay-key")?,
            keypair,
            fetch_timeout: self.fetch_timeout,
            finality_timeout: self.finality_timeout,
            poll_interval: self.poll_interval,
        }))
    }
}

/// A node's chain configuration, with every flag `--ordering solana` needs present.
///
/// **It names no member.** Piece 3 reads the member list from the domain's topology ledger, so
/// the submitter and the reader each take the node's [`MemberView`] of it, and a node that is not
/// a member at a batch's topology sequence finds out there (T8).
#[derive(Debug)]
pub struct ChainConfig {
    pub rpc_url: String,
    pub relay: String,
    /// The relay's TLS, for an `https://` `relay` (issue #317's design, D1). `None` dials plaintext.
    pub relay_tls: Option<ClientTls>,
    pub relay_key: Address,
    pub keypair: Keypair,
    pub fetch_timeout: Duration,
    pub finality_timeout: Duration,
    pub poll_interval: Duration,
}

impl ChainConfig {
    /// This node's submitter: a lazy relay channel and an RPC client at finalized.
    ///
    /// **Built here, not in each binary.** Both would otherwise name `solana-client`,
    /// `solana-commitment-config` and `tonic::Endpoint` directly, and the two copies could
    /// disagree about the commitment level, which is the one setting this design does not make
    /// configurable.
    pub fn orderer(&self, id: &str, members: &MemberView) -> Result<crate::solana::SolanaOrderer, String> {
        crate::solana::SolanaOrderer::new(
            id.to_string(),
            self.keypair.insecure_clone(),
            self.relay_key,
            members.clone(),
            self.relay_client()?,
            self.rpc(),
            crate::solana::Timing {
                finality_timeout: self.finality_timeout,
                poll_interval: self.poll_interval,
            },
        )
    }

    /// A client of this domain's relay, over a lazy channel: nothing connects until the first call.
    pub fn relay_client(&self)
        -> Result<altcanton_proto::relay_proto::relay_client::RelayClient<tonic::transport::Channel>, String>
    {
        let channel = altcanton_auth::tls::endpoint(&self.relay, self.relay_tls.as_ref())
            .map_err(|e| format!("--relay {e}"))?
            .connect_lazy();
        Ok(altcanton_proto::relay_proto::relay_client::RelayClient::new(channel))
    }

    /// An RPC client at finalized, the only commitment this design uses.
    pub fn rpc(&self) -> solana_client::nonblocking::rpc_client::RpcClient {
        solana_client::nonblocking::rpc_client::RpcClient::new_with_commitment(
            self.rpc_url.clone(),
            solana_commitment_config::CommitmentConfig::finalized(),
        )
    }

    /// This node's reader configuration, for the domain this counter orders.
    pub fn reader(&self, id: &str, domain: &str, members: &MemberView) -> crate::reader::ReaderConfig {
        crate::reader::ReaderConfig {
            id: id.to_string(),
            keypair: self.keypair.insecure_clone(),
            relay_key: self.relay_key,
            members: members.clone(),
            relay_uri: self.relay.clone(),
            relay_tls: self.relay_tls.clone(),
            rpc_url: self.rpc_url.clone(),
            poll_interval: self.poll_interval,
            fetch_timeout: self.fetch_timeout,
            domain: domain.to_string(),
            own_leaves_from: 0,
        }
    }
}

fn millis(flag: &str, raw: &str) -> Result<Duration, String> {
    raw.parse().map(Duration::from_millis).map_err(|_| format!("{flag}: not a number: {raw}"))
}

/// `id=pubkey,id=pubkey,...`: a fixed member map, for a test or a tool that builds one by hand.
/// No binary takes it as a flag since piece 3.
pub fn parse_member_keys(spec: &str) -> Result<MemberKeys, String> {
    let mut pairs = Vec::new();
    for entry in spec.split(',').filter(|s| !s.is_empty()) {
        let (id, key) = entry.split_once('=').ok_or(format!("not <id>=<pubkey>: {entry}"))?;
        let key = key.parse().map_err(|e| format!("{id}'s key is not an address: {e}"))?;
        pairs.push((id.to_string(), key));
    }
    MemberKeys::new(pairs).map_err(|e| e.to_string())
}

/// The relay's key must be the one every reader derives its counter from. A synchronizer whose
/// `--relay-key` names another key would point every reader at a counter it never writes.
///
/// **It lives here rather than in `altcanton-sync`**, because this module already names
/// [`Address`], and because a free function can be tested without running a binary.
pub fn check_relay_key(configured: &Address, held: &Address) -> Result<(), String> {
    if configured == held {
        return Ok(());
    }
    Err(format!("--relay-key names {configured}, and --relay-keypair holds {held}"))
}
