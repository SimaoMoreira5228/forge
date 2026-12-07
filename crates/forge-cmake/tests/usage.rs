use std::path::PathBuf;

use forge_cmake::{Environment, Resolved, evaluate, resolve_all};

struct Tree {
	root: PathBuf,
}

impl Tree {
	fn new(name: &str, cmake: &str) -> Self {
		let root = std::env::temp_dir().join(format!("forge-cmake-usage-{name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&root);
		std::fs::create_dir_all(&root).unwrap();
		std::fs::write(root.join("CMakeLists.txt"), cmake).unwrap();
		Self { root }
	}

	fn resolve(&self) -> forge_cmake::Result<Vec<Resolved>> {
		let mut env = Environment::new(&self.root);
		env.build_type = "Release".to_string();
		let project = evaluate(&env)?;
		resolve_all(&project, &env)
	}
}

impl Drop for Tree {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.root);
	}
}

fn find<'a>(resolved: &'a [Resolved], name: &str) -> &'a Resolved {
	resolved
		.iter()
		.find(|target| target.name == name)
		.unwrap_or_else(|| panic!("`{name}` was not resolved"))
}

#[test]
fn public_requirements_reach_dependents_and_private_ones_do_not() {
	let tree = Tree::new(
		"scopes",
		"project(p)\n\
		 add_library(core STATIC core.cpp)\n\
		 target_include_directories(core PUBLIC pub PRIVATE priv)\n\
		 target_compile_definitions(core PUBLIC PUBLIC_DEF PRIVATE PRIVATE_DEF INTERFACE ONLY_CONSUMERS)\n\
		 add_executable(app main.cpp)\n\
		 target_link_libraries(app PRIVATE core)\n",
	);

	let resolved = tree.resolve().unwrap();
	let core = find(&resolved, "core");
	assert_eq!(core.definitions, vec!["PUBLIC_DEF", "PRIVATE_DEF"]);

	let app = find(&resolved, "app");
	assert_eq!(app.definitions, vec!["PUBLIC_DEF", "ONLY_CONSUMERS"]);
	let includes: Vec<_> = app.include_dirs.iter().map(|dir| dir.path.as_str()).collect();
	assert_eq!(includes, vec!["pub"]);
	assert_eq!(app.dependencies, vec!["core"]);
}

#[test]
fn requirements_follow_public_chains_but_stop_at_private_links() {
	let tree = Tree::new(
		"chains",
		"project(p)\n\
		 add_library(base STATIC b.cpp)\n\
		 target_compile_definitions(base PUBLIC FROM_BASE)\n\
		 add_library(hidden STATIC h.cpp)\n\
		 target_compile_definitions(hidden PUBLIC FROM_HIDDEN)\n\
		 add_library(mid STATIC m.cpp)\n\
		 target_link_libraries(mid PUBLIC base PRIVATE hidden)\n\
		 add_executable(app main.cpp)\n\
		 target_link_libraries(app PRIVATE mid)\n",
	);

	let resolved = tree.resolve().unwrap();
	let mid = find(&resolved, "mid");
	assert_eq!(mid.definitions, vec!["FROM_BASE", "FROM_HIDDEN"]);
	assert_eq!(mid.dependencies, vec!["base", "hidden"]);

	let app = find(&resolved, "app");
	assert_eq!(app.definitions, vec!["FROM_BASE"]);
	assert_eq!(app.dependencies, vec!["mid"]);
}

#[test]
fn interface_libraries_are_flattened_into_their_consumers() {
	let tree = Tree::new(
		"interface",
		"project(p)\n\
		 add_library(impl STATIC i.cpp)\n\
		 add_library(facade INTERFACE)\n\
		 target_include_directories(facade INTERFACE api)\n\
		 target_compile_features(facade INTERFACE cxx_std_23)\n\
		 target_link_libraries(facade INTERFACE impl m)\n\
		 add_executable(app main.cpp)\n\
		 target_link_libraries(app PRIVATE facade)\n",
	);

	let resolved = tree.resolve().unwrap();
	assert!(resolved.iter().all(|target| target.name != "facade"));
	let app = find(&resolved, "app");
	assert_eq!(app.dependencies, vec!["impl"]);
	assert_eq!(app.system_libs, vec!["m"]);
	assert_eq!(app.standard.as_deref(), Some("gnu++23"));
	let includes: Vec<_> = app.include_dirs.iter().map(|dir| dir.path.as_str()).collect();
	assert_eq!(includes, vec!["api"]);
}

#[test]
fn executables_collect_system_libraries_from_the_whole_static_closure() {
	let tree = Tree::new(
		"closure",
		"project(p)\n\
		 add_library(inner STATIC i.cpp)\n\
		 target_link_libraries(inner PRIVATE z)\n\
		 add_library(outer STATIC o.cpp)\n\
		 target_link_libraries(outer PRIVATE inner pthread)\n\
		 add_executable(app main.cpp)\n\
		 target_link_libraries(app PRIVATE outer)\n",
	);

	let resolved = tree.resolve().unwrap();
	let app = find(&resolved, "app");
	assert_eq!(app.dependencies, vec!["outer"]);
	assert_eq!(app.system_libs, vec!["pthread", "z"]);
	assert!(find(&resolved, "outer").system_libs.contains(&"pthread".to_string()));
}

#[test]
fn generator_expressions_in_options_use_the_environment() {
	let tree = Tree::new(
		"genex",
		"project(p)\n\
		 add_library(core STATIC a.cpp)\n\
		 target_compile_options(core PRIVATE $<$<CXX_COMPILER_ID:GNU>:-fno-rtti> $<$<CXX_COMPILER_ID:MSVC>:/GR-> $<$<CONFIG:Debug>:-O0>)\n\
		 set_target_properties(core PROPERTIES CXX_STANDARD 20 CXX_EXTENSIONS OFF)\n",
	);

	let resolved = tree.resolve().unwrap();
	let core = find(&resolved, "core");
	assert_eq!(core.options, vec!["-fno-rtti"]);
	assert_eq!(core.standard.as_deref(), Some("c++20"));
}

#[test]
fn excluded_targets_are_emitted_only_when_something_needs_them() {
	let tree = Tree::new(
		"excluded",
		"project(p)\n\
		 add_library(unused STATIC u.cpp EXCLUDE_FROM_ALL)\n\
		 add_library(needed STATIC n.cpp EXCLUDE_FROM_ALL)\n\
		 add_executable(app main.cpp)\n\
		 target_link_libraries(app PRIVATE needed)\n",
	);

	let resolved = tree.resolve().unwrap();
	let names: Vec<_> = resolved.iter().map(|target| target.name.as_str()).collect();
	assert_eq!(names, vec!["needed", "app"]);
}

#[test]
fn linking_a_shared_library_is_reported_with_both_names() {
	let tree = Tree::new(
		"shared",
		"project(p)\nadd_library(dyn SHARED d.cpp)\nadd_executable(app main.cpp)\ntarget_link_libraries(app PRIVATE dyn)\n",
	);

	let error = tree.resolve().unwrap_err();
	assert!(
		error.message.contains("`app`") && error.message.contains("`dyn`"),
		"{}",
		error.message
	);
}

#[test]
fn language_dependent_options_on_a_mixed_target_are_rejected() {
	let tree = Tree::new(
		"mixed",
		"project(p)\nadd_library(both STATIC a.c b.cpp)\ntarget_compile_options(both PRIVATE $<$<COMPILE_LANGUAGE:CXX>:-fno-rtti>)\n",
	);

	let error = tree.resolve().unwrap_err();
	assert!(error.message.contains("mixes C and C++"), "{}", error.message);
}
