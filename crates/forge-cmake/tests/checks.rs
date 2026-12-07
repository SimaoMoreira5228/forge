use std::path::PathBuf;
use std::sync::Arc;

use forge_cmake::{Environment, ProbeOutcome, ProbeRequest, ProbeRunner, evaluate};

#[derive(Debug)]
struct FakeRunner;

impl ProbeRunner for FakeRunner {
	fn probe(&self, request: &ProbeRequest) -> std::io::Result<ProbeOutcome> {
		let compiled = !request.source.contains("missing");
		let output = if request.source.contains("sizeof(long)") {
			"8".to_string()
		} else {
			String::new()
		};
		Ok(ProbeOutcome {
			compiled,
			ran: compiled && request.run,
			output,
			compile_output: request
				.source
				.lines()
				.find(|line| line.starts_with("#error"))
				.unwrap_or_default()
				.to_string(),
		})
	}
}

struct Tree {
	root: PathBuf,
}

impl Tree {
	fn new(name: &str, cmake: &str) -> Self {
		let root = std::env::temp_dir().join(format!("forge-cmake-checks-{name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&root);
		std::fs::create_dir_all(&root).unwrap();
		std::fs::write(root.join("CMakeLists.txt"), cmake).unwrap();
		Self { root }
	}

	fn environment(&self) -> Environment {
		Environment::new(&self.root)
	}
}

impl Drop for Tree {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.root);
	}
}

fn marker(project: &forge_cmake::Project, name: &str) -> String {
	project
		.target(name)
		.map(|target| target.sources.join(";"))
		.unwrap_or_default()
}

const PROBING: &str = "project(p LANGUAGES C)\n\
	include(CheckIncludeFile)\n\
	include(CheckTypeSize)\n\
	check_include_file(stdio.h HAVE_STDIO_H)\n\
	check_include_file(missing.h HAVE_MISSING_H)\n\
	check_type_size(\"long\" SIZEOF_LONG)\n\
	if(HAVE_STDIO_H)\n  add_library(has_stdio STATIC a.c)\nendif()\n\
	if(HAVE_MISSING_H)\n  add_library(has_missing STATIC a.c)\nendif()\n\
	if(HAVE_SIZEOF_LONG)\n  add_library(size_${SIZEOF_LONG} STATIC a.c)\nendif()\n";

#[test]
fn probes_run_through_the_provided_runner() {
	let tree = Tree::new("runner", PROBING);
	let mut environment = tree.environment();
	environment.probe_runner = Some(Arc::new(FakeRunner));

	let project = evaluate(&environment).unwrap();
	assert!(project.target("has_stdio").is_some());
	assert!(project.target("has_missing").is_none());
	assert_eq!(marker(&project, "size_8"), "a.c");
}

#[test]
fn declared_results_take_the_place_of_running_anything() {
	let tree = Tree::new("declared", PROBING);
	let mut environment = tree.environment();
	environment.probes.insert("HAVE_STDIO_H".into(), "OFF".into());
	environment.probes.insert("HAVE_MISSING_H".into(), "ON".into());
	environment.probes.insert("SIZEOF_LONG".into(), "4".into());

	let project = evaluate(&environment).unwrap();
	assert!(project.target("has_stdio").is_none());
	assert!(project.target("has_missing").is_some());
	assert!(project.target("size_4").is_some());
}

#[test]
fn an_undeclared_probe_without_a_runner_names_the_variable_and_both_remedies() {
	let tree = Tree::new("undeclared", PROBING);

	let error = evaluate(&tree.environment()).unwrap_err();
	assert!(error.message.contains("`HAVE_STDIO_H`"), "{}", error.message);
	let help = error.help.unwrap();
	assert!(
		help.contains("[frontend.cmake.probes]") && help.contains("probe_mode"),
		"{help}"
	);
}
