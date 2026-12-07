use std::path::PathBuf;

use forge_cmake::{Environment, evaluate};

struct Tree {
	root: PathBuf,
}

impl Tree {
	fn new(name: &str) -> Self {
		let root = std::env::temp_dir().join(format!("forge-cmake-generate-{name}-{}", std::process::id()));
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
		let _ = std::fs::remove_dir_all(&self.root);
	}
}

#[test]
fn configure_file_substitutes_variables_and_cmakedefines() {
	let tree = Tree::new("configure");
	tree.file(
		"CMakeLists.txt",
		"project(g)\nset(NAME demo)\nset(HAVE_THING ON)\nset(MISSING OFF)\nset(LEVEL 3)\nconfigure_file(config.h.in ${CMAKE_CURRENT_BINARY_DIR}/config.h)\n",
	)
	.file(
		"config.h.in",
		"#define NAME \"${NAME}\"\n#define AT \"@NAME@\"\n#cmakedefine HAVE_THING\n#cmakedefine MISSING\n#cmakedefine LEVEL @LEVEL@\n#cmakedefine01 HAVE_THING\n#cmakedefine01 MISSING\n",
	);

	evaluate(&Environment::new(&tree.root)).unwrap();
	assert_eq!(
		tree.read("forge-out/cmake/config.h"),
		"#define NAME \"demo\"\n#define AT \"demo\"\n#define HAVE_THING\n/* #undef MISSING */\n#define LEVEL 3\n#define HAVE_THING 1\n#define MISSING 0\n"
	);
}

#[test]
fn at_only_leaves_brace_references_alone() {
	let tree = Tree::new("at-only");
	tree.file(
		"CMakeLists.txt",
		"project(g)\nset(X 1)\nconfigure_file(in.txt ${CMAKE_BINARY_DIR}/out.txt @ONLY)\n",
	)
	.file("in.txt", "${X} @X@\n");

	evaluate(&Environment::new(&tree.root)).unwrap();
	assert_eq!(tree.read("forge-out/cmake/out.txt"), "${X} 1\n");
}

#[test]
fn file_write_and_append_build_generated_files() {
	let tree = Tree::new("write");
	tree.file(
		"CMakeLists.txt",
		"project(g)\nfile(WRITE ${CMAKE_CURRENT_BINARY_DIR}/gen.h \"#define A 1\\n\")\nfile(APPEND ${CMAKE_CURRENT_BINARY_DIR}/gen.h \"#define B 2\\n\")\n",
	);

	evaluate(&Environment::new(&tree.root)).unwrap();
	assert_eq!(tree.read("forge-out/cmake/gen.h"), "#define A 1\n#define B 2\n");
}

#[test]
fn writing_into_the_source_tree_is_refused() {
	let tree = Tree::new("refuse");
	tree.file(
		"CMakeLists.txt",
		"project(g)\nfile(WRITE ${CMAKE_CURRENT_SOURCE_DIR}/oops.h \"x\")\n",
	);

	let error = evaluate(&Environment::new(&tree.root)).unwrap_err();
	assert!(error.message.contains("outside the build directory"), "{}", error.message);
	assert!(!tree.root.join("oops.h").exists());
}
