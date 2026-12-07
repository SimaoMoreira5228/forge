use std::path::{Path, PathBuf};

use forge_cmake::{Environment, TargetKind, evaluate};

struct Tree {
	root: PathBuf,
}

impl Tree {
	fn new(name: &str) -> Self {
		let root = std::env::temp_dir().join(format!("forge-cmake-{name}-{}", std::process::id()));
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

	fn environment(&self) -> Environment {
		Environment::new(&self.root)
	}
}

impl Drop for Tree {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(Path::new(&self.root));
	}
}

#[test]
fn targets_sources_and_link_requirements_are_recorded() {
	let tree = Tree::new("targets");
	tree.file(
		"CMakeLists.txt",
		"cmake_minimum_required(VERSION 3.25)\nproject(demo LANGUAGES CXX)\nadd_subdirectory(src)\n",
	)
	.file(
		"src/CMakeLists.txt",
		"add_library(core STATIC a.cpp b.cpp)\n\
		 target_include_directories(core PUBLIC include PRIVATE internal)\n\
		 target_compile_definitions(core PUBLIC -DCORE=1 PRIVATE HIDDEN)\n\
		 add_executable(app main.cpp)\n\
		 target_link_libraries(app PRIVATE core)\n",
	);

	let project = evaluate(&tree.environment()).unwrap();
	let core = project.target("core").unwrap();
	assert_eq!(core.kind, TargetKind::Static);
	assert_eq!(core.sources, vec!["src/a.cpp", "src/b.cpp"]);
	let build: Vec<_> = core.build.include_dirs.iter().map(|dir| dir.path.as_str()).collect();
	let interface: Vec<_> = core.interface.include_dirs.iter().map(|dir| dir.path.as_str()).collect();
	assert_eq!(build, vec!["src/include", "src/internal"]);
	assert_eq!(interface, vec!["src/include"]);
	assert_eq!(core.build.definitions, vec!["CORE=1", "HIDDEN"]);
	assert_eq!(core.interface.definitions, vec!["CORE=1"]);

	let app = project.target("app").unwrap();
	assert_eq!(app.build.link_items, vec!["core"]);
	assert!(app.interface.link_items.is_empty());
}

#[test]
fn variables_conditions_loops_functions_and_macros_evaluate() {
	let tree = Tree::new("language");
	tree.file(
		"CMakeLists.txt",
		r#"
project(lang LANGUAGES C)
set(SOURCES a.c b.c)
list(APPEND SOURCES c.c)
set(PICKED "")
foreach(name IN LISTS SOURCES)
    if(name STREQUAL "b.c")
        continue()
    endif()
    list(APPEND PICKED ${name})
endforeach()

function(make_lib NAME)
    add_library(${NAME} STATIC ${ARGN})
    set(LAST_LIB ${NAME} PARENT_SCOPE)
endfunction()

macro(note_value VALUE)
    set(NOTED_${VALUE} yes)
endmacro()

make_lib(picked ${PICKED})
note_value(alpha)

if(NOT DEFINED NOTED_alpha)
    message(FATAL_ERROR "macro did not run")
endif()
if(UNIX AND CMAKE_SYSTEM_NAME STREQUAL "Linux")
    set(PLATFORM linux)
else()
    set(PLATFORM other)
endif()
math(EXPR TOTAL "1 + 2 * 3")
string(REPLACE "a" "b" REPLACED "banana")
add_library(${LAST_LIB}_extra STATIC extra.c)
set_target_properties(${LAST_LIB}_extra PROPERTIES OUTPUT_NAME "${PLATFORM}_${TOTAL}_${REPLACED}")
"#,
	);

	let project = evaluate(&tree.environment()).unwrap();
	assert_eq!(project.target("picked").unwrap().sources, vec!["a.c", "c.c"]);
	let extra = project.target("picked_extra").unwrap();
	let platform = if cfg!(target_os = "linux") { "linux" } else { "other" };
	assert_eq!(extra.properties["OUTPUT_NAME"], format!("{platform}_7_bbnbnb"));
}

#[test]
fn options_come_from_the_cache_and_environment_presets() {
	let tree = Tree::new("options");
	tree.file(
		"CMakeLists.txt",
		"project(opts)\noption(WITH_EXTRA \"extra\" OFF)\nadd_library(base STATIC a.c)\nif(WITH_EXTRA)\n add_library(extra STATIC b.c)\nendif()\n",
	);

	let project = evaluate(&tree.environment()).unwrap();
	assert!(project.target("extra").is_none());

	let mut environment = tree.environment();
	environment.cache.insert("WITH_EXTRA".to_string(), "ON".to_string());
	let project = evaluate(&environment).unwrap();
	assert!(project.target("extra").is_some());
}

#[test]
fn directory_level_options_reach_earlier_targets_but_variables_do_not() {
	let tree = Tree::new("directory");
	tree.file(
		"CMakeLists.txt",
		"project(dirs)\nadd_library(before STATIC a.c)\nadd_compile_options(-Wall)\nadd_compile_definitions(-DGLOBAL)\nset(CMAKE_CXX_STANDARD 23)\nadd_library(after STATIC b.cpp)\n",
	);

	let project = evaluate(&tree.environment()).unwrap();
	let before = project.target("before").unwrap();
	assert_eq!(before.build.options, vec!["-Wall"]);
	assert_eq!(before.build.definitions, vec!["GLOBAL"]);
	assert!(!before.properties.contains_key("CXX_STANDARD"));
	let after = project.target("after").unwrap();
	assert_eq!(after.build.options, vec!["-Wall"]);
	assert_eq!(after.build.definitions, vec!["GLOBAL"]);
	assert_eq!(after.properties["CXX_STANDARD"], "23");
}

#[test]
fn unsupported_commands_fail_with_a_source_location() {
	let tree = Tree::new("unsupported");
	tree.file("CMakeLists.txt", "project(x)\nexecute_process(COMMAND true)\n");

	let error = evaluate(&tree.environment()).unwrap_err();
	assert!(error.located().contains("CMakeLists.txt:2:1"), "{}", error.located());
	assert!(error.message.contains("execute_process runs programs at configure time"));
	assert!(error.help.is_some());
}

#[test]
fn fatal_messages_stop_evaluation_with_their_text() {
	let tree = Tree::new("fatal");
	tree.file("CMakeLists.txt", "project(x)\nmessage(FATAL_ERROR \"nope: \" \"reason\")\n");

	let error = evaluate(&tree.environment()).unwrap_err();
	assert_eq!(error.message, "nope: reason");
	assert!(error.located().starts_with("CMakeLists.txt:2:1"));
}

#[test]
fn file_glob_returns_sorted_workspace_relative_matches() {
	let tree = Tree::new("glob");
	tree.file("CMakeLists.txt", "project(g)\nfile(GLOB SRC src/*.c)\nfile(GLOB_RECURSE ALL src/*.h)\nadd_library(l STATIC ${SRC})\nset_target_properties(l PROPERTIES HEADERS \"${ALL}\")\n")
		.file("src/b.c", "")
		.file("src/a.c", "")
		.file("src/inner/x.h", "")
		.file("src/y.h", "");

	let project = evaluate(&tree.environment()).unwrap();
	let target = project.target("l").unwrap();
	assert_eq!(target.sources, vec!["src/a.c", "src/b.c"]);
	let root = tree.root.to_string_lossy().replace('\\', "/");
	let expected = format!("{root}/src/inner/x.h;{root}/src/y.h");
	assert_eq!(target.properties["HEADERS"], expected);
}

#[test]
fn missing_required_packages_explain_how_to_declare_them() {
	let tree = Tree::new("package");
	tree.file("CMakeLists.txt", "project(p)\nfind_package(ZLIB REQUIRED)\n");

	let error = evaluate(&tree.environment()).unwrap_err();
	assert!(error.message.contains("`ZLIB`"));
	assert!(error.help.unwrap().contains("[frontend.cmake.packages.ZLIB]"));
}

#[test]
fn errors_render_with_a_labelled_source_snippet() {
	let tree = Tree::new("diagnostic");
	tree.file("CMakeLists.txt", "project(x)\nbogus_command(1 2)\n");

	let error = evaluate(&tree.environment()).unwrap_err();
	let report = format!("{:?}", miette::Report::new(error));
	assert!(report.contains("bogus_command"), "{report}");
	assert!(report.contains("cmake::unsupported"), "{report}");
}

#[test]
fn dependent_options_require_every_listed_condition() {
	let tree = Tree::new("dependent");
	tree.file(
		"CMakeLists.txt",
		"project(d)\nset(A ON)\nset(B OFF)\ncmake_dependent_option(BOTH \"both\" ON \"A;B\" OFF)\ncmake_dependent_option(EITHER \"either\" ON \"A;NOT B\" OFF)\nif(BOTH)\n add_library(both STATIC a.c)\nendif()\nif(EITHER)\n add_library(either STATIC a.c)\nendif()\n",
	);

	let project = evaluate(&tree.environment()).unwrap();
	assert!(project.target("both").is_none());
	assert!(project.target("either").is_some());
}

#[test]
fn file_strings_reads_filtered_lines_into_a_list() {
	let tree = Tree::new("strings");
	tree.file(
		"CMakeLists.txt",
		"project(s)\nfile(STRINGS version.txt LINES REGEX \"^v\" LIMIT_COUNT 2)\nlist(LENGTH LINES COUNT)\nadd_library(count_${COUNT} STATIC a.c)\n",
	)
	.file("version.txt", "v1\nignored\nv2\nv3\n");

	let project = evaluate(&tree.environment()).unwrap();
	assert!(project.target("count_2").is_some());
}

#[test]
fn separate_arguments_splits_unix_command_lines() {
	let tree = Tree::new("separate");
	tree.file(
		"CMakeLists.txt",
		"project(s)\nseparate_arguments(PARTS UNIX_COMMAND \"-DA=1 '-DB=two words' plain\")\nlist(LENGTH PARTS COUNT)\nlist(GET PARTS 1 SECOND)\nadd_library(lib${COUNT} STATIC a.c)\nset_target_properties(lib${COUNT} PROPERTIES SECOND \"${SECOND}\")\n",
	);

	let project = evaluate(&tree.environment()).unwrap();
	assert_eq!(project.target("lib3").unwrap().properties["SECOND"], "-DB=two words");
}

#[test]
fn errors_from_functions_defined_in_other_files_still_show_source() {
	let tree = Tree::new("cross-file");
	tree.file("CMakeLists.txt", "project(x)\ninclude(helper.cmake)\nrun_it()\n")
		.file("helper.cmake", "function(run_it)\n  not_a_command(1)\nendfunction()\n");

	let error = evaluate(&tree.environment()).unwrap_err();
	let report = format!("{:?}", miette::Report::new(error));
	assert!(report.contains("not_a_command(1)"), "{report}");
}

#[test]
fn custom_targets_are_inert_unless_built_by_default() {
	let tree = Tree::new("custom");
	tree.file(
		"CMakeLists.txt",
		"project(c)\nadd_custom_target(uninstall COMMAND true)\nadd_library(l STATIC a.c)\nadd_dependencies(uninstall l)\n",
	);
	let project = evaluate(&tree.environment()).unwrap();
	assert_eq!(project.target("uninstall").unwrap().properties["CUSTOM_TARGET"], "1");

	let tree = Tree::new("custom-all");
	tree.file("CMakeLists.txt", "project(c)\nadd_custom_target(gen ALL COMMAND true)\n");
	let error = evaluate(&tree.environment()).unwrap_err();
	assert!(error.message.contains("`gen` ALL"), "{}", error.message);
}

#[test]
fn string_hashes_and_discovered_tests_are_recorded() {
	let tree = Tree::new("hashes");
	tree.file(
		"CMakeLists.txt",
		"cmake_minimum_required(VERSION 3.25)\nproject(demo LANGUAGES CXX)\n\
		 string(SHA1 digest abc)\nstring(MD5 sum abc)\n\
		 add_executable(suite main.cpp)\ndoctest_discover_tests(suite)\n\
		 add_subdirectory(sub)\nadd_executable(after main.cpp)\n\
		 target_compile_definitions(after PRIVATE DIGEST=${digest} SUM=${sum} SUB=${SUB_DIR})\n",
	);
	tree.file("sub/CMakeLists.txt", "set(SUB_DIR inner)\n");
	tree.file("main.cpp", "int main() {}\n");

	let project = evaluate(&tree.environment()).unwrap();
	let after = project.target("after").unwrap();
	assert!(
		after
			.build
			.definitions
			.contains(&"DIGEST=a9993e364706816aba3e25717850c26c9cd0d89d".to_string())
	);
	assert!(
		after
			.build
			.definitions
			.contains(&"SUM=900150983cd24fb0d6963f7d28e17f72".to_string())
	);
	assert!(after.build.definitions.contains(&"SUB=".to_string()));
	assert_eq!(project.tests.len(), 1);
	assert_eq!(project.tests[0].command, vec!["suite".to_string()]);
}
