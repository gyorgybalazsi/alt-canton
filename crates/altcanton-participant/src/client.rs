//! gRPC client helpers. A submit goes through `altcanton_chain::Orderer`, which
//! `SequencerClient<Channel>` implements, so the one helper left is the connect.

use altcanton_auth::tls::ClientTls;
use altcanton_proto::SequencerClient;
use tonic::transport::Channel;

/// Connect to the synchronizer at `addr` (e.g. "http://127.0.0.1:50051"), plaintext.
pub async fn connect(addr: String) -> Result<SequencerClient<Channel>, tonic::transport::Error> {
    SequencerClient::connect(addr).await
}

/// Connect to the synchronizer at `addr`, over TLS for an `https://` address (issue #317's
/// design, D1). `tls` must be given exactly when the address is `https://`.
pub async fn connect_with(addr: &str, tls: Option<&ClientTls>)
    -> Result<SequencerClient<Channel>, Box<dyn std::error::Error + Send + Sync>>
{
    let channel = altcanton_auth::tls::endpoint(addr, tls)?.connect().await?;
    Ok(SequencerClient::new(channel))
}

/// Issue #387: a member's session with one synchronizer's sequencer. It answers the
/// sequencer's challenge with this node's member key, keeps the token, and authenticates again
/// when the token nears its expiry or the sequencer refuses it.
///
/// **A name the topology does not hold yet authenticates as a candidate** with the key it will
/// be admitted under, so a participant can subscribe before the transaction that admits it is
/// ordered, which live-only delivery requires (`altcanton_sync::member_auth`).
pub struct MemberSession {
    channel: Channel,
    member: String,
    domain: altcanton_model::DomainId,
    signer: std::sync::Arc<altcanton_validation::signature::SigningKey>,
    token: tokio::sync::Mutex<Option<(String, std::time::Instant)>>,
}

/// How long before its expiry a token is replaced. A submit then never races the expiry.
const TOKEN_MARGIN: std::time::Duration = std::time::Duration::from_secs(60);

impl MemberSession {
    pub fn new(channel: Channel, member: String, domain: altcanton_model::DomainId,
        signer: std::sync::Arc<altcanton_validation::signature::SigningKey>) -> MemberSession
    {
        MemberSession { channel, member, domain, signer, token: tokio::sync::Mutex::new(None) }
    }

    pub fn member(&self) -> &str { &self.member }

    /// A live token, as its header value: the one held, or a fresh one.
    pub async fn token(&self) -> Result<String, tonic::Status> {
        let mut held = self.token.lock().await;
        if let Some((token, expires)) = held.as_ref()
            && std::time::Instant::now() + TOKEN_MARGIN < *expires
        {
            return Ok(token.clone());
        }
        let fresh = self.authenticate().await?;
        *held = Some(fresh.clone());
        Ok(fresh.0)
    }

    /// Forget the token held, so the next [`MemberSession::token`] authenticates again.
    pub async fn forget(&self) {
        *self.token.lock().await = None;
    }

    async fn authenticate(&self) -> Result<(String, std::time::Instant), tonic::Status> {
        use altcanton_proto::{AuthenticateRequest, ChallengeRequest, SequencerAuthenticationClient};
        let mut client = SequencerAuthenticationClient::new(self.channel.clone());
        let key = altcanton_proto::crypto::encode_key(self.signer.public_key());
        let challenge = client.challenge(ChallengeRequest { member: self.member.clone(), key: Some(key.clone()) })
            .await?.into_inner();
        let nonce: [u8; 32] = challenge.nonce.as_slice().try_into()
            .map_err(|_| tonic::Status::internal("the sequencer's nonce is not 32 bytes"))?;
        let signature = self.signer.sign(&altcanton_validation::signature::member_auth_hash(&self.domain, &nonce));
        // The lifetime reads the sequencer's expiry against this host's wall clock, so a skew
        // between the two clocks shifts it; a token the sequencer expires first is refused, and
        // both calls then authenticate again once. Counted from before the call, so the call's
        // own duration never lengthens it.
        let asked = std::time::Instant::now();
        let reply = client.authenticate(AuthenticateRequest { member: self.member.clone(), nonce: nonce.to_vec(),
            key: Some(key), signature: Some(altcanton_proto::crypto::encode_signature(&signature)) })
            .await?.into_inner();
        let lifetime_micros = reply.expires_at.saturating_sub(altcanton_chain::wall_clock_micros()).max(0);
        let expires = asked + std::time::Duration::from_micros(lifetime_micros as u64);
        tracing::info!(node = %self.member, domain = %self.domain, candidate = reply.candidate,
            "authenticated to the sequencer");
        Ok((reply.token.iter().map(|b| format!("{b:02x}")).collect(), expires))
    }

    /// `request` with the token attached.
    pub async fn attach<T>(&self, mut request: tonic::Request<T>) -> Result<tonic::Request<T>, tonic::Status> {
        let token = self.token().await?;
        let value = token.parse().map_err(|_| tonic::Status::internal("a token that is not a header value"))?;
        request.metadata_mut().insert(altcanton_proto::MEMBER_TOKEN_METADATA, value);
        Ok(request)
    }

    /// Subscribe as this member, authenticated, with the same single retry a submit makes when
    /// the sequencer no longer knows the token.
    pub async fn subscribe(&self, client: &mut SequencerClient<Channel>)
        -> Result<tonic::Streaming<altcanton_proto::SequencedMessage>, tonic::Status>
    {
        let mut retried = false;
        loop {
            let request = self.attach(tonic::Request::new(
                altcanton_proto::SubscribeRequest { subscriber: self.member.clone() })).await?;
            match client.subscribe(request).await {
                Ok(r) => return Ok(r.into_inner()),
                Err(status) if status.code() == tonic::Code::Unauthenticated && !retried => {
                    retried = true;
                    self.forget().await;
                }
                Err(status) => return Err(status),
            }
        }
    }
}

/// A sequencer client whose every submit carries its member's token (issue #387). It orders
/// as `SequencerClient<Channel>` does, and is what a participant orders through on a gRPC domain.
#[derive(Clone)]
pub struct MemberClient {
    pub client: SequencerClient<Channel>,
    pub session: std::sync::Arc<MemberSession>,
}

impl MemberClient {
    /// Connect to `addr` and prepare `member`'s session. Nothing is authenticated until the first
    /// call needs a token.
    pub async fn connect(addr: &str, tls: Option<&ClientTls>, member: String, domain: altcanton_model::DomainId,
        signer: std::sync::Arc<altcanton_validation::signature::SigningKey>)
        -> Result<MemberClient, Box<dyn std::error::Error + Send + Sync>>
    {
        let channel = altcanton_auth::tls::endpoint(addr, tls)?.connect().await?;
        Ok(MemberClient { client: SequencerClient::new(channel.clone()),
            session: std::sync::Arc::new(MemberSession::new(channel, member, domain, signer)) })
    }

    /// Subscribe as this member, authenticated.
    pub async fn subscribe(&mut self)
        -> Result<tonic::Streaming<altcanton_proto::SequencedMessage>, tonic::Status>
    {
        self.session.subscribe(&mut self.client).await
    }
}

impl altcanton_chain::Orderer for MemberClient {
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, altcanton_chain::OrderError>> + Send {
        std::future::ready(Ok(altcanton_chain::wall_clock_micros()))
    }

    fn order(&self, item: altcanton_chain::OrderItem)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        let this = self.clone();
        async move {
            let altcanton_chain::OrderItem { sender, envelopes, nullifiers, release, max_record_time } = item;
            let request = altcanton_proto::SubmitRequest { sender: sender.clone(), envelopes,
                nullifiers: altcanton_proto::order::nullifiers_to_wire(&nullifiers),
                release: release.map(|r| r.holder), max_record_time };
            // **One retry, after authenticating again**, when the sequencer no longer knows the
            // token: it restarted, or it revoked the token, or the token expired early. A refused
            // submit took no sequence, so sending it again cannot order it twice.
            let mut retried = false;
            loop {
                let mut client = this.client.clone();
                let attached = this.session.attach(tonic::Request::new(request.clone())).await
                    .map_err(|status| altcanton_chain::refusal_of(status, &sender))?;
                match SequencerClient::submit(&mut client, attached).await {
                    Ok(r) => return Ok(r.into_inner().sequence),
                    Err(status) if status.code() == tonic::Code::Unauthenticated && !retried => {
                        retried = true;
                        this.session.forget().await;
                    }
                    Err(status) => return Err(altcanton_chain::refusal_of(status, &sender)),
                }
            }
        }
    }
}
