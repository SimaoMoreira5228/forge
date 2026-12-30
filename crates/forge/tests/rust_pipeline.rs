use std::path::Path;
use std::process::Command;

use forge_engine::Engine;

mod forge_cli;
mod rust_toolchain;

use forge_cli::run_forge;
use rust_toolchain::{have_rustc, link_rust_toolchain};

#[test]
fn dependency_lock_resolves_rhai_candidates_through_engine() {
	let dir = std::env::temp_dir().join(format!("forge-ideps-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	std::fs::write(
		dir.join("FORGE_ROOT"),
		"[project]\nname = \"deps_itest\"\n\n[discovery]\ninclude = [\".\"]\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("FORGE.rhai"),
		"dependency_require(\"top\", \"1.0.0\", \"2.0.0\");\n\
		 dependency_candidate(\"top\", \"1.0.0\", \"https://example.invalid/top.tar\", \"top-sha\", [#{ name: \"leaf\", min: \"1.0.0\", max: \"2.0.0\" }]);\n\
		 dependency_candidate(\"leaf\", \"1.0.0\", \"https://example.invalid/leaf.tar\", \"leaf-sha\", []);\n",
	)
	.unwrap();

	let lock = Engine::open(&dir).dependency_lock(false).unwrap();
	assert_eq!(lock.get("top").unwrap().dependencies, vec!["leaf 1.0.0"]);
	assert_eq!(
		lock.get("top").unwrap().source.as_deref(),
		Some("https://example.invalid/top.tar")
	);
	assert_eq!(lock.get("leaf").unwrap().checksum.as_deref(), Some("leaf-sha"));
	assert_eq!(
		lock.dependency_order()
			.unwrap()
			.into_iter()
			.map(|package| package.name.as_str())
			.collect::<Vec<_>>(),
		vec!["leaf", "top"]
	);

	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rust_build_compiles_resolved_source_dependencies_with_rustc() {
	if !have_rustc() {
		eprintln!("skipping: no rustc");
		return;
	}
	let dir = std::env::temp_dir().join(format!("forge-ideps-rust-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(dir.join("src")).unwrap();
	std::fs::create_dir_all(dir.join(".forge/sources/dep/1.0.0/src")).unwrap();
	std::fs::write(
		dir.join("FORGE_ROOT"),
		"[project]\nname = \"deps_rust_itest\"\n\n[discovery]\ninclude = [\".\"]\n\n[toolchains.rust]\nfrom = \"version\"\nversion = \"1.101.0\"\n",
	)
	.unwrap();
	std::fs::write(dir.join(".forge/sources/dep/1.0.0/.forge-source"), b"1").unwrap();
	std::fs::write(
		dir.join(".forge/sources/dep/1.0.0/src/lib.rs"),
		"pub fn hello() -> &'static str { \"hello from dependency\" }\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("FORGE.toml"),
		"[binary.app]\nsrcs = [\"src/main.rs\"]\n\n[binary.app.metadata.rust.dependencies.dep]\nrange = { min = \"1.0.0\", max = \"2.0.0\" }\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("forge.lock"),
		"version = 1\n\n[[packages]]\nname = \"dep\"\nversion = \"1.0.0\"\nsource = \"https://example.invalid/dep.tar\"\nchecksum = \"dep-sha\"\n",
	)
	.unwrap();
	std::fs::write(dir.join("src/main.rs"), "fn main() { println!(\"{}\", dep::hello()); }\n").unwrap();

	let ws_root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
	let ws_toolchain = ws_root.join(".forge/toolchains/rust/1.101.0");
	let forge_dir = dir.join(".forge/toolchains/rust/1.101.0");
	if ws_toolchain.exists() {
		std::fs::create_dir_all(forge_dir.parent().unwrap()).unwrap();
		#[cfg(unix)]
		std::os::unix::fs::symlink(&ws_toolchain, &forge_dir).unwrap();
		#[cfg(not(unix))]
		panic!("Rust integration test requires a workspace toolchain symlink");
	} else if !link_rust_toolchain(&dir) {
		eprintln!("skipping: Rust 1.101.0 toolchain is not installed");
		return;
	}

	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(ok, "rust dependency build failed: {log}");
	assert!(log.contains("2 executed"), "dependency and app must compile: {log}");
	let binary = dir.join("forge-out/bin/debug/app");
	let output = Command::new(&binary).output().expect("run built binary");
	assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "hello from dependency");

	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rust_cell_builds_transitive_dependencies_and_caches() {
	if !have_rustc() {
		eprintln!("skipping: no rustc");
		return;
	}
	let dir = std::env::temp_dir().join(format!("forge-irust-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(dir.join("src")).unwrap();

	let ws_root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
	let ws_toolchain = ws_root.join(".forge/toolchains/rust/1.101.0");
	let forge_dir = dir.join(".forge/toolchains/rust/1.101.0");
	if ws_toolchain.exists() {
		std::fs::create_dir_all(forge_dir.parent().unwrap()).unwrap();
		#[cfg(unix)]
		std::os::unix::fs::symlink(&ws_toolchain, &forge_dir).unwrap();
		#[cfg(not(unix))]
		panic!("Rust integration test requires a workspace toolchain symlink");
	} else if !link_rust_toolchain(&dir) {
		eprintln!("skipping: Rust 1.101.0 toolchain is not installed");
		return;
	}

	std::fs::write(
		dir.join("FORGE_ROOT"),
		"[project]\nname = \"rust_itest\"\n\n[discovery]\ninclude = [\".\", \"modules.a\"]\n\n[toolchains.rust]\nfrom = \"version\"\nversion = \"1.101.0\"\n",
	)
	.unwrap();
	std::fs::create_dir_all(dir.join("modules.a")).unwrap();
	std::fs::write(
		dir.join("FORGE.toml"),
		"[binary.app]\ndeps = [\"//modules.a:message\"]\nsrcs = [\"src/main.rs\"]\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("modules.a/FORGE.toml"),
		"[library.greet]\nvisibility = \"public\"\nsrcs = [\"modules.a/greet.rs\"]\n\n[library.message]\ndeps = [\"greet\"]\nvisibility = \"public\"\nsrcs = [\"modules.a/message.rs\"]\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("modules.a/greet.rs"),
		"pub fn greet() -> &'static str { \"hello from forge\" }\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("modules.a/message.rs"),
		"pub fn message() -> &'static str { greet::greet() }\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("src/main.rs"),
		"fn main() { println!(\"{}\", message::message()); }\n",
	)
	.unwrap();

	let (ok, log) = run_forge(&dir, &["build"]);
	if !ok {
		eprintln!("build log: {log}");
	}
	assert!(ok, "rust build failed: {log}");
	assert!(dir.join("forge-out/lib/debug/modules.a/libgreet.rlib").is_file());
	assert!(dir.join("forge-out/lib/debug/modules.a/libmessage.rlib").is_file());
	assert!(!dir.join("forge-out/lib/debug/modules.rlib").exists());

	let binary = dir.join("forge-out/bin/debug/app");
	assert!(binary.exists(), "rust binary not produced");
	let output = Command::new(&binary).output().expect("run rust binary");
	assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "hello from forge");

	let (_, log2) = run_forge(&dir, &["build"]);
	assert!(log2.contains("cache hit"), "rust build should hit cache, got: {log2}");

	let _ = std::fs::remove_dir_all(&dir);
}
