//! Issue #315, stage P3: a client for a participant's package management service, on its
//! `--admin-listen` address.
//!
//! ```text
//! altcanton-packages upload <admin-url> <bundle-dir> [--domain <id>] [--no-vet]
//! altcanton-packages upload <admin-url> <component.wasm> <source-hex> [--domain <id>] [--no-vet]
//! altcanton-packages validate <admin-url> <bundle-dir|component.wasm>
//! altcanton-packages list <admin-url>
//! altcanton-packages vet|unvet <admin-url> <package-hex>... [--domain <id>]
//! altcanton-packages remove <admin-url> <package-hex> [--force]
//! ```
//!
//! `just packages` runs it. **`upload` rebuilds a source bundle here, not on the participant**
//! (the design's Q4): it rebuilds the bundle under the pinned recipe (`altcanton_bundle::rebuild`),
//! as `just topology vet` does, and sends the rebuilt bytes with the bundle's source id. A
//! component file and a source id is the bypass `just topology vet` accepts too. An upload vets
//! the package on the domain unless `--no-vet` says not to.
//!
//! **`--token-file <path>`**, anywhere after the verb, sends the token in that file on every
//! call, for a participant started with `--auth` (issue #415), where every call needs a user
//! holding `ParticipantAdmin`. The admin address is plaintext, so there is no TLS flag.

use altcanton_proto::admin::package_management_service_client::PackageManagementServiceClient;
use altcanton_proto::admin::{upload_package_request::VettingChange, vetted_packages_change, ListKnownPackagesRequest,
    PackageDetails, RemovePackageRequest, UpdateVettedPackagesRequest, UploadPackageRequest, ValidatePackageRequest, VettedPackagesChange,
    VettedPackagesRef};
use altcanton_auth::layer::Bearer;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

type BoxError = Box<dyn std::error::Error>;

const USAGE: &str = "usage: altcanton-packages upload <admin-url> <bundle-dir> [--domain <id>] [--no-vet]\n\
    \x20      altcanton-packages upload <admin-url> <component.wasm> <source-hex> [--domain <id>] [--no-vet]\n\
    \x20      altcanton-packages validate <admin-url> <bundle-dir|component.wasm>\n\
    \x20      altcanton-packages list <admin-url>\n\
    \x20      altcanton-packages vet|unvet <admin-url> <package-hex>... [--domain <id>]\n\
    \x20      altcanton-packages remove <admin-url> <package-hex> [--force]";

/// What to send: a bundle to rebuild, or a component and the source id it names.
#[derive(Debug, PartialEq, Eq)]
enum Source {
    Bundle(PathBuf),
    Component(PathBuf, String),
}

/// One parsed command line.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Upload { url: String, source: Source, domain: String, vet: bool },
    Validate { url: String, path: PathBuf },
    List { url: String },
    Vet { url: String, packages: Vec<String>, domain: String, vet: bool },
    Remove { url: String, package: String, force: bool },
}

fn parse(args: &[String]) -> Result<Command, String> {
    let (verb, rest) = args.split_first().ok_or(USAGE)?;
    let (url, rest) = rest.split_first().ok_or(USAGE)?;
    let url = url.clone();
    let mut rest = rest.to_vec();
    // `--domain` and `--no-vet` may stand anywhere after the URL.
    let domain = match rest.iter().position(|a| a == "--domain") {
        None => String::new(),
        Some(i) if i + 1 < rest.len() => { let v = rest.remove(i + 1); rest.remove(i); v }
        Some(_) => return Err("--domain needs a value".into()),
    };
    let no_vet = match rest.iter().position(|a| a == "--no-vet") {
        Some(i) => { rest.remove(i); true }
        None => false,
    };
    let force = match rest.iter().position(|a| a == "--force") {
        Some(i) => { rest.remove(i); true }
        None => false,
    };
    if force && verb != "remove" { return Err(format!("--force applies to remove only\n{USAGE}")); }
    let only_upload = |ok: bool| if ok { Ok(()) } else { Err(format!("--no-vet applies to upload only\n{USAGE}")) };
    match verb.as_str() {
        "upload" => {
            let source = match rest.as_slice() {
                [dir] => Source::Bundle(dir.into()),
                [file, hex] => Source::Component(file.into(), hex.clone()),
                _ => return Err(USAGE.into()),
            };
            Ok(Command::Upload { url, source, domain, vet: !no_vet })
        }
        "validate" if rest.len() == 1 && domain.is_empty() => {
            only_upload(!no_vet)?;
            Ok(Command::Validate { url, path: rest.remove(0).into() })
        }
        "list" if rest.is_empty() && domain.is_empty() => { only_upload(!no_vet)?; Ok(Command::List { url }) }
        "vet" | "unvet" if !rest.is_empty() => {
            only_upload(!no_vet)?;
            Ok(Command::Vet { url, packages: rest, domain, vet: verb == "vet" })
        }
        "remove" if rest.len() == 1 && domain.is_empty() && !no_vet => {
            Ok(Command::Remove { url, package: rest.remove(0), force })
        }
        _ => Err(USAGE.into()),
    }
}

/// The component's bytes and its source id: a bundle rebuilt here, or a file and the id named.
fn component(source: &Source) -> Result<(Vec<u8>, Vec<u8>), BoxError> {
    match source {
        Source::Bundle(dir) => {
            let (vetting, bytes) = altcanton_bundle::rebuild(dir, None, &std::env::temp_dir())
                .map_err(|e| format!("{}: {e:#}", dir.display()))?;
            eprintln!("rebuilt {} as package {} from source {}", dir.display(), vetting.package.to_hex(),
                vetting.source.to_hex());
            Ok((bytes, vetting.source.0.to_vec()))
        }
        Source::Component(file, hex) => {
            let source = altcanton_model::SourceId::from_hex(hex)
                .ok_or_else(|| format!("{hex}: a source id is 64 hex digits"))?;
            Ok((read(file)?, source.0.to_vec()))
        }
    }
}

fn read(path: &Path) -> Result<Vec<u8>, BoxError> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()).into())
}

fn line(d: &PackageDetails) -> String {
    let source = if d.source.is_empty() { "-".to_string() }
        else { d.source.iter().map(|b| format!("{b:02x}")).collect() };
    format!("{}\t{}\t{}\t{} bytes\tsource {}\tvetted on {}", d.package_id, d.name, d.version, d.package_size, source,
        if d.vetted_on.is_empty() { "-".to_string() } else { d.vetted_on.join(",") })
}

/// Takes `--token-file <path>` out of the arguments after the verb, wherever it stands.
fn token_file(args: &[String]) -> Result<(Vec<String>, Option<String>), String> {
    let mut rest = args.to_vec();
    let Some(i) = rest.iter().skip(1).position(|a| a == "--token-file").map(|i| i + 1) else {
        return Ok((rest, None));
    };
    if i + 1 >= rest.len() { return Err("--token-file needs a value".into()); }
    let path = rest.remove(i + 1);
    rest.remove(i);
    if rest.iter().skip(1).any(|a| a == "--token-file") { return Err("--token-file given twice".into()); }
    Ok((rest, Some(path)))
}

async fn run(command: Command, token: Option<Bearer>) -> Result<(), BoxError> {
    let token = token.as_ref();
    let connect = |url: String| PackageManagementServiceClient::connect(url);
    match command {
        Command::Upload { url, source, domain, vet } => {
            let (component, source) = component(&source)?;
            let vetting_change = if vet { VettingChange::VetAllPackages } else { VettingChange::DontVetAnyPackages };
            let r = connect(url).await?.upload_package(Bearer::request(token, UploadPackageRequest { component, source, domain,
                vetting_change: vetting_change as i32 })).await?.into_inner();
            let details = r.package_details.ok_or("the answer names no package")?;
            println!("{}", line(&details));
            eprintln!("{}{}", if r.stored { "stored and loaded" } else { "already known" },
                match r.vetting_sequence { Some(s) => format!("; vetted at sequence {s}"), None => String::new() });
        }
        Command::Validate { url, path } => {
            let component = if path.is_dir() {
                altcanton_bundle::rebuild(&path, None, &std::env::temp_dir())
                    .map_err(|e| format!("{}: {e:#}", path.display()))?.1
            } else {
                read(&path)?
            };
            let r = connect(url).await?.validate_package(Bearer::request(token, ValidatePackageRequest { component, domain: String::new() }))
                .await?.into_inner();
            println!("{}\t{}\t{}", r.package_id, r.name, r.version);
        }
        Command::List { url } => {
            let r = connect(url).await?.list_known_packages(Bearer::request(token, ListKnownPackagesRequest {})).await?.into_inner();
            for d in &r.package_details { println!("{}", line(d)); }
        }
        Command::Remove { url, package, force } => {
            let r = connect(url).await?.remove_package(Bearer::request(token,
                RemovePackageRequest { package_id: package.clone(), force })).await?.into_inner();
            println!("{package}\tremoved");
            if !r.vetted_on.is_empty() { eprintln!("still vetted on {}", r.vetted_on.join(",")); }
            if r.in_use { eprintln!("contracts of this package are not archived"); }
        }
        Command::Vet { url, packages, domain, vet } => {
            let packages = packages.into_iter().map(|package_id| VettedPackagesRef { package_id }).collect();
            let operation = if vet { vetted_packages_change::Operation::Vet(vetted_packages_change::Vet { packages }) }
                else { vetted_packages_change::Operation::Unvet(vetted_packages_change::Unvet { packages }) };
            let r = connect(url).await?.update_vetted_packages(Bearer::request(token, UpdateVettedPackagesRequest { domain,
                changes: vec![VettedPackagesChange { operation: Some(operation) }] })).await?.into_inner();
            for v in &r.results {
                println!("{}\t{}\t{}", v.package_id, if v.vetted { "vetted" } else { "unvetted" },
                    v.sequence.map_or("unchanged".to_string(), |s| format!("at sequence {s}")));
            }
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = token_file(&args).and_then(|(args, path)| Ok((parse(&args)?, path)));
    let (command, path) = match parsed {
        Ok(c) => c,
        Err(e) => { eprintln!("{e}"); return ExitCode::from(2); }
    };
    let token = match path.map(|p| Bearer::from_file(Path::new(&p))).transpose() {
        Ok(t) => t,
        Err(e) => { eprintln!("{e}"); return ExitCode::from(2); }
    };
    match run(command, token).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            match e.downcast_ref::<tonic::Status>() {
                Some(s) => eprintln!("{:?}: {}", s.code(), s.message()),
                None => eprintln!("{e}"),
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> { s.split_whitespace().map(String::from).collect() }

    #[test]
    fn each_command_parses_with_its_flags_anywhere() {
        assert_eq!(parse(&args("upload http://x b")), Ok(Command::Upload { url: "http://x".into(),
            source: Source::Bundle("b".into()), domain: String::new(), vet: true }));
        assert_eq!(parse(&args("upload http://x --no-vet c.wasm ab --domain d")), Ok(Command::Upload {
            url: "http://x".into(), source: Source::Component("c.wasm".into(), "ab".into()), domain: "d".into(),
            vet: false }));
        assert_eq!(parse(&args("validate http://x b")), Ok(Command::Validate { url: "http://x".into(), path: "b".into() }));
        assert_eq!(parse(&args("list http://x")), Ok(Command::List { url: "http://x".into() }));
        assert_eq!(parse(&args("remove http://x p")), Ok(Command::Remove { url: "http://x".into(), package: "p".into(),
            force: false }));
        assert_eq!(parse(&args("remove http://x --force p")), Ok(Command::Remove { url: "http://x".into(),
            package: "p".into(), force: true }));
        assert_eq!(parse(&args("unvet http://x p q --domain d")), Ok(Command::Vet { url: "http://x".into(),
            packages: vec!["p".into(), "q".into()], domain: "d".into(), vet: false }));
    }

    #[test]
    fn the_token_file_is_taken_from_anywhere_after_the_verb() {
        assert_eq!(token_file(&args("list http://x --token-file t")), Ok((args("list http://x"), Some("t".into()))));
        assert_eq!(token_file(&args("vet --token-file t http://x p")), Ok((args("vet http://x p"), Some("t".into()))));
        assert_eq!(token_file(&args("list http://x")), Ok((args("list http://x"), None)));
        assert_eq!(token_file(&args("list http://x --token-file")), Err("--token-file needs a value".into()));
        assert!(token_file(&args("list http://x --token-file a --token-file b")).is_err());
    }

    #[test]
    fn a_malformed_line_is_refused() {
        for bad in ["", "upload", "upload http://x", "upload http://x a b c", "list http://x extra",
            "list http://x --no-vet", "vet http://x", "vet http://x p --no-vet", "remove http://x", "remove http://x p q", "remove http://x p --domain d",
            "remove http://x p --no-vet", "vet http://x p --force", "validate http://x",
            "frobnicate http://x"] {
            assert!(parse(&args(bad)).is_err(), "{bad}");
        }
        assert_eq!(parse(&args("upload http://x b --domain")), Err("--domain needs a value".into()));
    }
}
