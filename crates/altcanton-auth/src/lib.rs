//! Issue #317's design (`docs/design/317-api-auth.md`): authentication for every gRPC API.
//!
//! Stage A1 holds the TLS half only, [`tls`]. Plaintext stays the default everywhere: a node
//! without TLS flags serves and dials exactly as it did before.

pub mod tls;
