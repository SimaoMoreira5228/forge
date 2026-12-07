use std::path::{Path, PathBuf};

mod c_workspace;
mod forge_cli;

use c_workspace::have_compiler;
use forge_cli::{action_keys, run_forge};

fn workspace(name: &str) -> PathBuf {
	let dir = std::env::temp_dir().join(format!("forge-cache-{name}-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(dir.join("src")).unwrap();
	std::fs::write(
		dir.join("FORGE_ROOT"),
		"[project]\nname = \"cache\"\n\n[discovery]\ninclude = [\".\"]\n\n[toolchains.gcc]\nfrom = \"path\"\npath = \"/usr\"\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("FORGE.toml"),
		"[binary.app]\nsrcs = [\"src/main.c\"]\ncompiler = \"gcc\"\n",
	)
	.unwrap();
	std::fs::write(dir.join("src/main.c"), "int main(void) { return 0; }\n").unwrap();
	dir
}

#[test]
fn cache_verify_reports_and_removes_nothing_but_fails_on_corruption() {
	if !have_compiler() {
		eprintln!("skipping: no system compiler");
		return;
	}

	let dir = workspace("verify");
	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(ok, "{log}");

	let (ok, log) = run_forge(&dir, &["cache", "verify"]);
	assert!(ok, "{log}");
	assert!(log.contains("cache ok"), "{log}");

	let store = dir.join(".forge/actions");
	let entry = first_store_entry(&store).expect("a stored action");
	let manifest: serde_json::Value =
		serde_json::from_slice(&std::fs::read(entry.join("manifest.json")).expect("read manifest")).expect("parse manifest");
	let output = entry.join(manifest["outputs"][0]["path"].as_str().expect("output path"));
	std::fs::write(&output, b"tampered").unwrap();

	let (ok, log) = run_forge(&dir, &["cache", "verify"]);
	assert!(!ok, "{log}");
	assert!(log.contains("corrupted cache entries"), "{log}");

	std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_rebuild_without_changes_is_fully_cached() {
	if !have_compiler() {
		eprintln!("skipping: no system compiler");
		return;
	}

	let dir = workspace("reuse");
	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(ok, "{log}");

	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(ok, "{log}");
	assert!(log.contains("0 executed"), "{log}");

	std::fs::write(dir.join("src/main.c"), "int main(void) { return 1; }\n").unwrap();
	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(ok, "{log}");
	assert!(!log.contains("0 executed"), "{log}");

	std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn keys_are_independent_of_the_workspace_location_and_follow_content() {
	if !have_compiler() {
		eprintln!("skipping: no system compiler");
		return;
	}

	let first = workspace("keys-one");
	let second = workspace("keys-two");
	let (ok, log) = run_forge(&first, &["build"]);
	assert!(ok, "{log}");
	let (ok, log) = run_forge(&second, &["build"]);
	assert!(ok, "{log}");

	let first_keys = action_keys(&first);
	let second_keys = action_keys(&second);
	assert!(!first_keys.is_empty());
	assert_eq!(first_keys, second_keys, "keys must not depend on the workspace path");

	std::fs::write(second.join("src/main.c"), "int main(void) { return 1; }\n").unwrap();
	let (ok, log) = run_forge(&second, &["build"]);
	assert!(ok, "{log}");
	let changed_keys = action_keys(&second);
	assert_ne!(first_keys, changed_keys, "changing a source must change its key");

	std::fs::remove_dir_all(first).unwrap();
	std::fs::remove_dir_all(second).unwrap();
}

fn first_store_entry(root: &Path) -> Option<PathBuf> {
	std::fs::read_dir(root)
		.ok()?
		.flatten()
		.map(|entry| entry.path())
		.find(|path| path.join("manifest.json").is_file())
}
