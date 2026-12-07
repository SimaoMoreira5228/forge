use std::path::{Path, PathBuf};
use std::process::Command;

mod c_workspace;
mod forge_cli;

use c_workspace::have_compiler;
use forge_cli::{diagnostic_text, run_forge};

fn copy_tree(source: &Path, destination: &Path) {
	std::fs::create_dir_all(destination).unwrap();
	for entry in std::fs::read_dir(source).unwrap() {
		let entry = entry.unwrap();
		let name = entry.file_name();
		if name == "forge-out" || name == ".forge" {
			continue;
		}
		let target = destination.join(&name);
		if entry.file_type().unwrap().is_dir() {
			copy_tree(&entry.path(), &target);
		} else {
			std::fs::copy(entry.path(), target).unwrap();
		}
	}
}

fn example(variant: &str) -> PathBuf {
	let source = Path::new(env!("CARGO_MANIFEST_DIR"))
		.parent()
		.unwrap()
		.parent()
		.unwrap()
		.join("examples/cmake-hello");
	let dir = std::env::temp_dir().join(format!("forge-cmake-{variant}-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	copy_tree(&source, &dir);
	dir
}

fn workspace(variant: &str, root_extra: &str, cmake: &str) -> PathBuf {
	let dir = std::env::temp_dir().join(format!("forge-cmake-ws-{variant}-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	std::fs::write(
		dir.join("FORGE_ROOT"),
		format!(
			"[project]\nname = \"t\"\n\n[discovery]\ninclude = [\".\"]\nfrontends = [\"cmake\"]\n\n[toolchains.gcc]\nfrom = \"path\"\npath = \"/usr\"\n{root_extra}"
		),
	)
	.unwrap();
	std::fs::write(dir.join("CMakeLists.txt"), cmake).unwrap();
	std::fs::write(dir.join("a.c"), "int main(void) { return 0; }\n").unwrap();
	dir
}

#[test]
fn cmake_example_builds_runs_and_caches() {
	if !have_compiler() {
		eprintln!("skipping: no system compiler");
		return;
	}
	let dir = example("hello");

	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(ok, "first build failed: {log}");
	let output = Command::new(dir.join("forge-out/bin/debug/hello"))
		.output()
		.expect("run hello");
	assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "Hello, cmake!");

	let (_, log) = run_forge(&dir, &["build"]);
	assert!(log.contains("4 cache hits"), "expected a warm build, got: {log}");

	std::fs::write(
		dir.join("lib/greeter.cpp"),
		"#include \"greeter/greeter.hpp\"\n#ifndef GREETER_INTERNAL\n#error \"x\"\n#endif\nnamespace greeter {\nstd::string greet(const std::string& name) { return std::string(GREETING_PREFIX) + \" there, \" + name + \"!\"; }\n}\n",
	)
	.unwrap();
	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(ok, "rebuild failed: {log}");
	assert!(log.contains("3 executed") && log.contains("1 cache hits"), "got: {log}");
	std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn unsupported_commands_fail_with_the_command_and_its_location() {
	let dir = workspace("unsupported", "", "project(t LANGUAGES C)\nexecute_process(COMMAND true)\n");

	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(!ok, "{log}");
	let text = diagnostic_text(&log);
	assert!(text.contains("execute_process runs programs at configure time"), "{text}");
	assert!(text.contains("CMakeLists.txt"), "{text}");
	std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn missing_packages_explain_how_to_declare_them() {
	let dir = workspace("package", "", "project(t LANGUAGES C)\nfind_package(ZLIB REQUIRED)\n");

	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(!ok, "{log}");
	let text = diagnostic_text(&log);
	assert!(text.contains("[frontend.cmake.packages.ZLIB]"), "{text}");
	std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn declared_cache_values_and_packages_reach_the_evaluator() {
	if !have_compiler() {
		eprintln!("skipping: no system compiler");
		return;
	}
	let cmake = "project(t LANGUAGES C)\noption(WITH_APP \"build the app\" OFF)\nfind_package(Math REQUIRED)\nif(WITH_APP)\n  add_executable(app a.c)\n  target_link_libraries(app PRIVATE Math::Math)\nendif()\n";
	let extra = "\n[frontend.cmake.cache]\nWITH_APP = true\n\n[frontend.cmake.packages.Math.targets.\"Math::Math\"]\nlink_items = [\"m\"]\n";
	let dir = workspace("config", extra, cmake);

	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(ok, "build failed: {log}");
	assert!(dir.join("forge-out/bin/debug/app").is_file());
	std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn subrepos_feed_fetchcontent_without_frontend_specific_configuration() {
	if !have_compiler() {
		eprintln!("skipping: no system compiler");
		return;
	}

	let dir = std::env::temp_dir().join(format!("forge-cmake-subrepo-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(dir.join("vendor/dep")).unwrap();
	std::fs::write(
		dir.join("FORGE_ROOT"),
		"[project]\nname = \"t\"\n\n[discovery]\ninclude = [\".\"]\nfrontends = [\"cmake\"]\n\n[toolchains.gcc]\nfrom = \"path\"\npath = \"/usr\"\n\n[frontend.cmake]\nprobe_mode = \"host\"\n\n[subrepos.dep]\npath = \"vendor/dep\"\ndiscover = false\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("CMakeLists.txt"),
		"project(t LANGUAGES C)\ninclude(FetchContent)\nFetchContent_Declare(dep URL https://example.invalid/dep.tar.gz)\nFetchContent_MakeAvailable(dep)\nadd_executable(app main.c)\ntarget_link_libraries(app PRIVATE dep)\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("main.c"),
		"int dep(void);\nint main(void) { return dep() == 7 ? 0 : 1; }\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("vendor/dep/CMakeLists.txt"),
		"add_library(dep STATIC dep.c)\ntarget_include_directories(dep PUBLIC .)\n",
	)
	.unwrap();
	std::fs::write(dir.join("vendor/dep/dep.c"), "int dep(void) { return 7; }\n").unwrap();

	let (ok, log) = run_forge(&dir, &["build"]);
	assert!(ok, "{log}");
	let status = Command::new(dir.join("forge-out/bin/debug/app")).status().unwrap();
	assert!(status.success());

	std::fs::remove_dir_all(dir).unwrap();
}
