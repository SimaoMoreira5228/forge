use std::path::{Path, PathBuf};
use std::process::Command;

mod c_workspace;
mod forge_cli;

use c_workspace::have_compiler;
use forge_cli::run_forge;

fn workspace(name: &str) -> PathBuf {
	let dir = std::env::temp_dir().join(format!("forge-subrepo-{name}-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(dir.join("src")).unwrap();
	std::fs::create_dir_all(dir.join("vendor/codec/lib")).unwrap();
	std::fs::write(
		dir.join("FORGE_ROOT"),
		"[project]\nname = \"demo\"\n\n[discovery]\ninclude = [\".\"]\nfrontends = [\"toml\"]\n\n[toolchains.gcc]\nfrom = \"path\"\npath = \"/usr\"\n\n[subrepos.codec]\npath = \"vendor/codec\"\nfrontends = [\"toml\"]\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("FORGE.toml"),
		"[binary.app]\nsrcs = [\"src/main.c\"]\ndeps = [\"@codec//lib:codec\"]\ncompiler = \"gcc\"\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("src/main.c"),
		"int codec(void);\nint main(void) { return codec() == 1 ? 0 : 1; }\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("vendor/codec/lib/FORGE.toml"),
		"[library.codec]\nsrcs = [\"codec.c\"]\n",
	)
	.unwrap();
	std::fs::write(dir.join("vendor/codec/lib/codec.c"), "int codec(void) { return 1; }\n").unwrap();
	dir
}

#[test]
fn path_subrepos_are_namespaced_built_and_report_affected_targets() {
	if !have_compiler() {
		eprintln!("skipping: no system compiler");
		return;
	}

	let dir = workspace("build");
	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(ok, "{log}");

	let binary = dir.join("forge-out/bin/debug/app");
	assert!(binary.is_file());
	let status = Command::new(&binary).status().unwrap();
	assert!(status.success());

	let (ok, log) = run_forge(&dir, &["projects"]);
	assert!(ok, "{log}");
	assert!(log.contains("// (workspace): @codec"), "{log}");
	assert!(log.contains("@codec\n"), "{log}");

	let (ok, log) = run_forge(&dir, &["affected", "--files", "vendor/codec/lib/codec.c"]);
	assert!(ok, "{log}");
	assert!(log.contains("//:app"), "{log}");
	assert!(log.contains("@codec//lib:codec"), "{log}");

	std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn affected_uses_git_diff_since_a_revision() {
	if !have_compiler() {
		eprintln!("skipping: no system compiler");
		return;
	}

	let dir = workspace("since");
	std::process::Command::new("git")
		.arg("-C")
		.arg(&dir)
		.args(["init", "-q"])
		.status()
		.unwrap();
	for (key, value) in [("user.email", "forge@example.invalid"), ("user.name", "forge")] {
		std::process::Command::new("git")
			.arg("-C")
			.arg(&dir)
			.args(["config", key, value])
			.status()
			.unwrap();
	}
	std::process::Command::new("git")
		.arg("-C")
		.arg(&dir)
		.args(["add", "."])
		.status()
		.unwrap();
	std::process::Command::new("git")
		.arg("-C")
		.arg(&dir)
		.args(["commit", "-q", "-m", "fixture"])
		.status()
		.unwrap();

	std::fs::write(dir.join("src/main.c"), "int codec(void);\nint main(void) { return 0; }\n").unwrap();
	let (ok, log) = run_forge(&dir, &["affected", "--since", "HEAD"]);
	assert!(ok, "{log}");
	assert!(log.contains("//:app"), "{log}");

	std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn workspace_build_definitions_define_reusable_rules() {
	if !have_compiler() {
		eprintln!("skipping: no system compiler");
		return;
	}

	let dir = std::env::temp_dir().join(format!("forge-build-defs-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	std::fs::write(
		dir.join("FORGE_ROOT"),
		"[project]\nname = \"defs\"\n\n[discovery]\ninclude = [\".\"]\nfrontends = [\"rhai\"]\n\n[toolchains.gcc]\nfrom = \"path\"\npath = \"/usr\"\n\n[build_defs]\nfiles = [\"rules.rhai\"]\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("rules.rhai"),
		"fn cc_binary(name, source) { binary(name, #{ srcs: [source], compiler: \"gcc\" }); }\n",
	)
	.unwrap();
	std::fs::write(dir.join("FORGE.rhai"), "cc_binary(\"hello\", \"main.c\");\n").unwrap();
	std::fs::write(dir.join("main.c"), "int main(void) { return 0; }\n").unwrap();

	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(ok, "{log}");
	assert!(dir.join("forge-out/bin/debug/hello").is_file());

	std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn subrepo_archives_must_be_pinned() {
	let dir = Path::new("/tmp").join(format!("forge-subrepo-unpinned-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	std::fs::write(
		dir.join("FORGE_ROOT"),
		"[project]\nname = \"bad\"\n\n[subrepos.codec]\nurl = \"https://example.invalid/codec.tar.gz\"\n",
	)
	.unwrap();

	let (ok, log) = run_forge(&dir, &["projects"]);
	assert!(!ok, "{log}");
	assert!(log.contains("sha256"), "{log}");

	std::fs::remove_dir_all(dir).unwrap();
}
