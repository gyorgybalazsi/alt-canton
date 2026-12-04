fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Vendor protoc so `cargo build` needs no system protoc (self-contained on CI).
    // SAFETY: build scripts run single-threaded; no other thread reads the env here.
    unsafe {
        std::env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path()?);
    }
    tonic_prost_build::configure()
        .compile_protos(
            &["proto/sequencer.proto", "proto/transaction.proto", "proto/participant.proto",
              "proto/confirmation.proto", "proto/relay.proto", "proto/topology.proto",
              "proto/commitment.proto"],
            &["proto"],
        )?;
    Ok(())
}
