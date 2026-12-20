//! Compile generated adapters in an independent no_std consumer.

use super::{
    alias_descriptors, alias_manifest, descriptors, keyword_manifest, manifest, primitive_manifest,
    ALIASES, FIXTURE, ROOT,
};
use buffa_codegen::adapters::generate_adapters;
use buffa_codegen::{CodeGenConfig, GeneratedFileKind};
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn downstream_crate(directory: &Path) -> PathBuf {
    let source_dir = directory.join("src");
    std::fs::create_dir_all(source_dir.join("gen")).unwrap();
    let mut config = CodeGenConfig::default();
    config.generate_adapters = true;
    config.generate_views = false;
    config.generate_json = true;
    config.preserve_unknown_fields = false;
    config.zeroize_messages = vec![".nativecompat.GuardedRecord".into()];
    let mut files =
        buffa_codegen::generate(&descriptors().file, &[FIXTURE.into()], &config).unwrap();
    files.extend(
        generate_adapters(&descriptors().file, &[FIXTURE.into()], &keyword_manifest()).unwrap(),
    );
    files.extend(
        generate_adapters(
            &descriptors().file,
            &[FIXTURE.into()],
            &primitive_manifest(),
        )
        .unwrap(),
    );
    config.generate_adapters = false;
    config.zeroize_messages.clear();
    config.adapters = Some(alias_manifest());
    files.extend(
        buffa_codegen::generate(&alias_descriptors().file, &[ALIASES.into()], &config).unwrap(),
    );
    let mut native = String::new();
    for file in files {
        std::fs::write(source_dir.join("gen").join(&file.name), &file.content).unwrap();
        if file.kind == GeneratedFileKind::Adapter {
            let stem = file.name.strip_suffix(".rs").unwrap();
            if matches!(stem, "primitive_i64" | "primitive_u8") {
                // These legal names deliberately violate naming style to check
                // type resolution. Keep the allowance local to those modules.
                native.push_str(&format!(
                    "#[allow(non_camel_case_types)] pub mod {stem} {{ include!(\"gen/{}\"); }}\n",
                    file.name
                ));
                continue;
            }
            native.push_str(&format!(
                "mod {stem} {{ include!(\"gen/{}\"); }}\npub use {stem}::*;\n",
                file.name
            ));
        }
    }
    // Portable enums on this upstream base still emit manual Default impls.
    // Keep that existing allowance scoped to portable code; the adapters and
    // their Error variants compile with strict downstream diagnostics.
    let mut code = String::from("#![no_std]\nextern crate alloc;\n#[cfg(test)] extern crate std;\n#[allow(clippy::derivable_impls, clippy::match_single_binding)] pub mod wire { include!(\"gen/nativecompat.mod.rs\"); }\n#[allow(clippy::derivable_impls)] pub mod alias_wire { include!(\"gen/aliascompat.mod.rs\"); }\npub mod native {\n");
    code.push_str(&native);
    code.push_str("#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)] pub struct SignatureSuite { pub registration: CoseSignatureAlgorithm, pub curve: CoseCurve }\n}\n");
    let mut coverage = String::from("#[test] fn every_closed_selector_round_trips() {\n");
    for selector in manifest().selectors {
        let wire = selector.wire.source.rsplit('.').next().unwrap();
        coverage.push_str(&format!(
            "round_trip::<{}, wire::{}>({}::ALL);\n",
            selector.name, wire, selector.name
        ));
        if selector.identifier_error.is_some() {
            coverage.push_str(&format!("for &value in {}::ALL {{ assert_eq!({}::from_identifier(value.identifier()), Ok(value)); }}\n", selector.name, selector.name));
        }
    }
    coverage.push_str("}\n");
    code.push_str(
        &include_str!("../fixtures/native_adapters_consumer.rs").replace(
            "// Canonical selector coverage is appended by the compatibility harness.",
            &coverage,
        ),
    );
    code.push_str(include_str!(
        "../fixtures/native_adapter_aliases_consumer.rs"
    ));
    std::fs::write(source_dir.join("lib.rs"), code).unwrap();
    let root = Path::new(ROOT).canonicalize().unwrap();
    let manifest = directory.join("Cargo.toml");
    std::fs::write(
        &manifest,
        format!(
            r#"[package]
name = "native-adapter-compatibility"
version = "0.0.0"
edition = "2021"
publish = false
[workspace]
[dependencies]
buffa = {{ package = "reallyme-buffa", path = {runtime:?}, default-features = false, features = ["json", "zeroize"] }}
serde = {{ version = "1", default-features = false, features = ["derive", "alloc"] }}
serde_json = {{ version = "1", default-features = false, features = ["alloc"] }}
zeroize = {{ version = "1.8.2", default-features = false, features = ["alloc"] }}
secrecy = {{ version = "0.10", default-features = false }}
"#,
            runtime = root.join("buffa")
        ),
    )
    .unwrap();
    manifest
}

/// `(name, version)` of every package (registry or path) in a `Cargo.lock`.
fn locked_packages(lockfile: &Path) -> std::collections::BTreeSet<(String, String)> {
    let text = std::fs::read_to_string(lockfile).unwrap();
    let mut packages = std::collections::BTreeSet::new();
    let mut name = None;
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("name = ") {
            name = Some(value.trim_matches('"').to_owned());
        } else if let Some(value) = line.strip_prefix("version = ") {
            if let Some(name) = name.take() {
                packages.insert((name, value.trim_matches('"').to_owned()));
            }
        }
    }
    packages
}

/// `cargo <args>` on the downstream crate, without incremental compilation.
fn downstream_cargo(manifest: &Path, target: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("cargo");
    command
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_TARGET_DIR", target)
        .args(args)
        .arg("--manifest-path")
        .arg(manifest);
    command
}

#[test]
fn generated_native_api_compiles_and_runs_without_std() {
    let temp = tempfile::tempdir().unwrap();
    let manifest = downstream_crate(temp.path());
    // Build inside the configured target directory, not beside the sources.
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("native-adapter-compatibility");
    // Pin dependencies to the workspace lockfile. Resolving once trims it to
    // this crate's graph without changing any locked version; later builds
    // then run with `--locked`.
    let workspace_lock = Path::new(ROOT).join("Cargo.lock");
    let lockfile = temp.path().join("Cargo.lock");
    std::fs::copy(&workspace_lock, &lockfile).unwrap();
    run(&mut downstream_cargo(
        &manifest,
        &target,
        &["metadata", "--offline", "--format-version", "1"],
    ));
    let pinned = locked_packages(&workspace_lock);
    for package in locked_packages(&lockfile) {
        assert!(
            package.0 == "native-adapter-compatibility" || pinned.contains(&package),
            "{package:?} is not pinned by the workspace lockfile"
        );
    }
    run(&mut downstream_cargo(
        &manifest,
        &target,
        &["test", "--offline", "--locked"],
    ));
    run(downstream_cargo(
        &manifest,
        &target,
        &["clippy", "--offline", "--locked", "--all-targets"],
    )
    .args(["--", "-D", "warnings"]));
    let installed = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .unwrap();
    if String::from_utf8_lossy(&installed.stdout)
        .lines()
        .any(|t| t == "wasm32-unknown-unknown")
    {
        run(&mut downstream_cargo(
            &manifest,
            &target,
            &[
                "check",
                "--offline",
                "--locked",
                "--target",
                "wasm32-unknown-unknown",
            ],
        ));
    }
    let compiler = Command::new("rustc").arg("--version").output().unwrap();
    assert!(compiler.status.success());
    let version = String::from_utf8(compiler.stdout).unwrap();
    let mut version = version.split_whitespace().nth(1).unwrap().split('.');
    let major = version.next().unwrap().parse::<u32>().unwrap();
    let minor = version.next().unwrap().parse::<u32>().unwrap();
    if (major, minor) >= (1, 85) {
        let source = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(
            &manifest,
            source.replace("edition = \"2021\"", "edition = \"2024\""),
        )
        .unwrap();
        run(&mut downstream_cargo(
            &manifest,
            &target,
            &["check", "--offline", "--locked", "--all-targets"],
        ));
    }
}
