mod c_workspace;
mod forge_cli;

use std::path::Path;

use c_workspace::have_compiler;
use forge_cli::run_forge;

fn write_chain(dir: &Path) {
	std::fs::create_dir_all(dir.join("a_base")).unwrap();
	std::fs::create_dir_all(dir.join("m_mid")).unwrap();
	std::fs::create_dir_all(dir.join("z_top")).unwrap();
	std::fs::create_dir_all(dir.join("app")).unwrap();
	std::fs::write(
		dir.join("FORGE_ROOT"),
		"[project]\nname = \"chain\"\n\n[discovery]\ninclude = [\".\"]\n\n[toolchains.gcc]\nfrom = \"path\"\npath = \"/usr\"\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("FORGE.toml"),
		concat!(
			"[library.a_base]\nsrcs = [\"a_base/base.c\"]\nhdrs = [\"a_base/base.h\"]\nincludes = [\".\"]\n\n",
			"[library.m_mid]\nsrcs = [\"m_mid/mid.c\"]\nhdrs = [\"m_mid/mid.h\"]\nincludes = [\".\"]\ndeps = [\"a_base\"]\n\n",
			"[library.z_top]\nsrcs = [\"z_top/top.c\"]\nhdrs = [\"z_top/top.h\"]\nincludes = [\".\"]\ndeps = [\"m_mid\"]\n\n",
			"[binary.app]\nsrcs = [\"app/main.c\"]\ndeps = [\"z_top\"]\n",
		),
	)
	.unwrap();
	std::fs::write(dir.join("a_base/base.h"), "int base(int x);\n").unwrap();
	std::fs::write(
		dir.join("a_base/base.c"),
		"#include \"a_base/base.h\"\nint base(int x) { return x + 1; }\n",
	)
	.unwrap();
	std::fs::write(dir.join("m_mid/mid.h"), "int mid(int x);\n").unwrap();
	std::fs::write(
		dir.join("m_mid/mid.c"),
		"#include \"m_mid/mid.h\"\n#include \"a_base/base.h\"\nint mid(int x) { return base(x) * 2; }\n",
	)
	.unwrap();
	std::fs::write(dir.join("z_top/top.h"), "int top(int x);\n").unwrap();
	std::fs::write(
		dir.join("z_top/top.c"),
		"#include \"z_top/top.h\"\n#include \"m_mid/mid.h\"\nint top(int x) { return mid(x) + 3; }\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("app/main.c"),
		"#include \"z_top/top.h\"\nint main(void) { return top(1) == 7 ? 0 : 1; }\n",
	)
	.unwrap();
}

fn executed_actions(log: &str) -> usize {
	let tail = log.split("(").nth(1).unwrap_or_default();
	tail.split_whitespace().next().and_then(|count| count.parse().ok()).unwrap()
}

#[test]
fn static_archives_link_dependents_before_dependencies() {
	if !have_compiler() {
		eprintln!("skipping: no system compiler");
		return;
	}
	let dir = std::env::temp_dir().join(format!("forge-chain-link-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	write_chain(&dir);

	let (ok, log) = run_forge(&dir, &["build"]);

	assert!(ok, "chained static libraries must link: {log}");
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn editing_a_header_rebuilds_only_the_compiles_that_read_it() {
	if !have_compiler() {
		eprintln!("skipping: no system compiler");
		return;
	}
	let dir = std::env::temp_dir().join(format!("forge-chain-header-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	write_chain(&dir);
	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(ok, "first build failed: {log}");
	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(ok, "no-op build failed: {log}");
	assert_eq!(executed_actions(&log), 0, "{log}");

	let header = dir.join("z_top/top.h");
	let mut text = std::fs::read_to_string(&header).unwrap();
	text.push_str("int top_unused(int x);\n");
	std::fs::write(&header, text).unwrap();
	let (ok, log) = run_forge(&dir, &["build"]);

	assert!(ok, "build after header edit failed: {log}");
	let executed = executed_actions(&log);
	assert!(executed <= 3, "only top.c and app main.c read top.h, got {executed}: {log}");
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn system_headers_read_by_the_compiler_are_hashed_inputs() {
	if !have_compiler() || !Path::new("/usr/include/stdio.h").is_file() {
		eprintln!("skipping: no system compiler or libc headers");
		return;
	}
	let dir = std::env::temp_dir().join(format!("forge-system-header-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(dir.join("src")).unwrap();
	std::fs::write(
		dir.join("FORGE_ROOT"),
		"[project]\nname = \"host\"\n\n[discovery]\ninclude = [\".\"]\n\n[toolchains.gcc]\nfrom = \"path\"\npath = \"/usr\"\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("FORGE.toml"),
		"[binary.app]\nsrcs = [\"src/main.c\"]\ncompiler = \"gcc\"\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("src/main.c"),
		"#include <stdio.h>\nint main(void) { return puts(\"\") < 0; }\n",
	)
	.unwrap();

	let (ok, log) = run_forge(&dir, &["build"]);

	assert!(ok, "build failed: {log}");
	let proof = std::fs::read_to_string(dir.join("forge-out/forge.proof")).unwrap();
	assert!(
		proof.contains("/usr/include/stdio.h"),
		"system headers must be keyed: {proof}"
	);
	let proof: serde_json::Value = serde_json::from_str(&proof).unwrap();
	assert_eq!(proof["unpinned_toolchains"], serde_json::json!(["gcc"]));
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_build_after_the_first_executes_nothing() {
	if !have_compiler() {
		eprintln!("skipping: no system compiler");
		return;
	}
	let dir = std::env::temp_dir().join(format!("forge-chain-second-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	write_chain(&dir);
	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(ok, "first build failed: {log}");

	let (ok, log) = run_forge(&dir, &["build"]);

	assert!(ok, "second build failed: {log}");
	assert_eq!(executed_actions(&log), 0, "{log}");
	let _ = std::fs::remove_dir_all(&dir);
}
