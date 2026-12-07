use std::path::{Path, PathBuf};

use forge_cmake::{Environment, Runner, evaluate, resolve_custom, run_script};

struct Tree {
	root: PathBuf,
}

impl Tree {
	fn new(name: &str) -> Self {
		let root = std::env::temp_dir().join(format!("forge-cmake-script-{name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&root);
		std::fs::create_dir_all(&root).unwrap();
		Self { root }
	}

	fn file(&self, path: &str, text: &str) -> &Self {
		let full = self.root.join(path);
		std::fs::create_dir_all(full.parent().unwrap()).unwrap();
		std::fs::write(full, text).unwrap();
		self
	}

	fn read(&self, path: &str) -> String {
		std::fs::read_to_string(self.root.join(path)).unwrap()
	}
}

impl Drop for Tree {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(Path::new(&self.root));
	}
}

fn script_environment(tree: &Tree) -> Environment {
	let mut environment = Environment::new(&tree.root);
	environment.script_mode = true;
	environment
}

#[test]
fn scripts_write_files_run_programs_and_use_definitions() {
	let tree = Tree::new("run");
	tree.file(
		"merge.cmake",
		"file(WRITE out/list.txt \"a\\nb\\n\")\nfile(STRINGS out/list.txt items)\nstring(REPLACE \";\" \"-\" joined \"${items}\")\n\
		 file(WRITE out/joined.txt \"${joined}:${WORD}\")\nexecute_process(COMMAND sh -c \"echo hi > out/ran.txt\" COMMAND_ERROR_IS_FATAL ANY)\n\
		 file(RENAME out/ran.txt out/moved.txt)\nfile(REMOVE out/list.txt)\n",
	);
	let mut environment = script_environment(&tree);
	environment.cache.insert("WORD".to_string(), "x".to_string());

	run_script(&environment, "merge.cmake").unwrap();

	assert_eq!(tree.read("out/joined.txt"), "a-b:x");
	assert_eq!(tree.read("out/moved.txt"), "hi\n");
	assert!(!tree.root.join("out/list.txt").exists());
}

#[test]
fn failing_programs_are_fatal_only_when_requested() {
	let tree = Tree::new("fatal");
	tree.file(
		"quiet.cmake",
		"execute_process(COMMAND false RESULT_VARIABLE code)\nfile(WRITE code.txt \"${code}\")\n",
	);
	tree.file("loud.cmake", "execute_process(COMMAND false COMMAND_ERROR_IS_FATAL ANY)\n");
	let environment = script_environment(&tree);

	run_script(&environment, "quiet.cmake").unwrap();
	assert_eq!(tree.read("code.txt"), "1");
	assert!(run_script(&environment, "loud.cmake").is_err());
}

#[test]
fn custom_commands_depending_on_archives_become_rules_with_artifact_references() {
	let tree = Tree::new("custom");
	tree.file(
		"CMakeLists.txt",
		"project(demo LANGUAGES CXX)\nadd_library(core STATIC core.cpp)\n\
		 set(list ${PROJECT_BINARY_DIR}/bundle/archives.txt)\nset(out ${PROJECT_BINARY_DIR}/bundle/libdemo.a)\n\
		 file(GENERATE OUTPUT ${list} CONTENT \"$<TARGET_FILE:core>\\n\")\n\
		 add_custom_command(OUTPUT ${out} COMMAND ${CMAKE_COMMAND} -DARCHIVES=${list} -DOUTPUT=${out} -P ${CMAKE_CURRENT_LIST_DIR}/merge.cmake\n\
		 DEPENDS core $<TARGET_FILE:core> ${CMAKE_CURRENT_LIST_DIR}/merge.cmake VERBATIM)\n\
		 add_custom_target(bundle ALL DEPENDS ${out})\n",
	);
	tree.file("core.cpp", "int core() { return 1; }\n");
	tree.file("merge.cmake", "\n");

	let environment = Environment::new(&tree.root);
	let project = evaluate(&environment).unwrap();
	let rules = resolve_custom(&project, &environment).unwrap();

	assert_eq!(rules.len(), 1);
	let rule = &rules[0];
	assert_eq!(rule.runner, Runner::CmakeScript);
	assert_eq!(rule.outputs, vec!["forge-out/cmake/bundle/libdemo.a"]);
	assert_eq!(rule.deps, vec!["core"]);
	assert!(rule.inputs.contains(&"merge.cmake".to_string()));
	assert_eq!(rule.writes["forge-out/cmake/bundle/archives.txt"], "{artifact:core}\n");
	assert!(
		rule.args
			.contains(&"-DARCHIVES=forge-out/cmake/bundle/archives.txt".to_string())
	);
}

#[test]
fn custom_commands_not_reachable_from_an_all_target_are_skipped() {
	let tree = Tree::new("unreachable");
	tree.file(
		"CMakeLists.txt",
		"project(demo LANGUAGES CXX)\nadd_custom_command(OUTPUT ${PROJECT_BINARY_DIR}/x.txt COMMAND ${CMAKE_COMMAND} -P ${CMAKE_CURRENT_LIST_DIR}/s.cmake)\n",
	);
	tree.file("s.cmake", "\n");

	let environment = Environment::new(&tree.root);
	let project = evaluate(&environment).unwrap();
	assert!(resolve_custom(&project, &environment).unwrap().is_empty());
}
