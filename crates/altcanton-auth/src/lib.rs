//! Issue #317's design (`docs/design/317-api-auth.md`): authentication for every gRPC API.
//!
//! Stage A1 holds the TLS half, [`tls`]. Stage A2 adds the bearer token ([`jwt`]), the layer
//! that verifies it in front of a node's services ([`layer`]), and users' rights with the one
//! pure check every call runs ([`rights`]). Stage A3 adds the synchronizer's admin token
//! ([`admin`]). Plaintext and `--auth none` stay the default
//! everywhere: a node without these flags serves and dials exactly as it did before.

pub mod admin;
pub mod jwt;
pub mod layer;
pub mod rights;
pub mod tls;
