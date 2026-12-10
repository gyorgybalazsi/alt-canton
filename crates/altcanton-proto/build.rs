fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Vendor protoc so `cargo build` needs no system protoc (self-contained on CI).
    // SAFETY: build scripts run single-threaded; no other thread reads the env here.
    unsafe {
        std::env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path()?);
    }
    // crypto.proto's types are shared by three packages, and live in one
    // module here, `crypto_proto`: generated once on their own, then named by
    // path from the rest.
    tonic_prost_build::configure().compile_protos(&["proto/crypto.proto"], &["proto"])?;
    tonic_prost_build::configure()
        .extern_path(".altcanton.crypto", "crate::crypto_proto")
        .compile_protos(
            &["proto/sequencer.proto", "proto/transaction.proto", "proto/participant.proto",
              "proto/confirmation.proto", "proto/relay.proto", "proto/topology.proto",
              "proto/commitment.proto", "proto/user_management.proto", "proto/admin.proto", "proto/pruning.proto"],
            &["proto"],
        )?;
    // ledger.proto names confirmation.proto's InputContract (#316's ContractBlob). Generated
    // with the rest, it would reach it as `super::confirmation`, which is the codec module
    // here, not the wire types; so it is generated on its own and names both by path. The
    // crypto mapping is needed too: confirmation.proto imports crypto.proto, and without it
    // prost would generate the crypto types a second time.
    tonic_prost_build::configure()
        .extern_path(".altcanton.crypto", "crate::crypto_proto")
        .extern_path(".altcanton.transaction", "crate::transaction")
        .extern_path(".altcanton.confirmation", "crate::confirmation_proto")
        .compile_protos(&["proto/ledger.proto"], &["proto"])?;
    Ok(())
}
