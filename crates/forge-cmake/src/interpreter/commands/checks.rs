use std::collections::HashMap;

use crate::error::{CmakeError, Result};
use crate::expand::split_list;
use crate::probe::{ProbeLanguage, ProbeOutcome, ProbeRequest};

use super::{Handler, Invocation};
use crate::interpreter::Interpreter;

pub fn register(table: &mut HashMap<&'static str, Handler>) {
	table.insert("check_include_file", check_include_file);
	table.insert("check_include_files", check_include_files);
	table.insert("check_include_file_cxx", check_include_file_cxx);
	table.insert("check_symbol_exists", check_symbol_exists);
	table.insert("check_cxx_symbol_exists", check_cxx_symbol_exists);
	table.insert("check_function_exists", check_function_exists);
	table.insert("check_type_size", check_type_size);
	table.insert("check_c_source_compiles", check_c_source_compiles);
	table.insert("check_cxx_source_compiles", check_cxx_source_compiles);
	table.insert("check_c_source_runs", check_c_source_runs);
	table.insert("check_cxx_source_runs", check_cxx_source_runs);
	table.insert("check_c_compiler_flag", check_c_compiler_flag);
	table.insert("check_cxx_compiler_flag", check_cxx_compiler_flag);
	table.insert("check_library_exists", check_library_exists);
	table.insert("check_struct_has_member", check_struct_has_member);
	table.insert("check_linker_flag", check_linker_flag);
	table.insert("test_big_endian", test_big_endian);
	table.insert("cmake_push_check_state", push_check_state);
	table.insert("cmake_pop_check_state", pop_check_state);
	table.insert("cmake_reset_check_state", reset_check_state);
	table.insert("try_compile", try_compile);
	table.insert("try_run", try_run);
}

const TRIVIAL_MAIN: &str = "int main(void) { return 0; }\n";

fn probe_request(interpreter: &Interpreter, language: ProbeLanguage, source: String, run: bool) -> ProbeRequest {
	let list = |name: &str| split_list(interpreter.vars.get(name).unwrap_or_default());
	let mut flags: Vec<String> = interpreter
		.vars
		.get("CMAKE_REQUIRED_FLAGS")
		.map(|value| value.split_whitespace().map(str::to_string).collect())
		.unwrap_or_default();
	flags.extend(list("CMAKE_REQUIRED_LINK_OPTIONS"));
	ProbeRequest {
		language,
		source,
		flags,
		definitions: list("CMAKE_REQUIRED_DEFINITIONS")
			.into_iter()
			.map(|definition| definition.trim_start_matches("-D").to_string())
			.collect(),
		include_dirs: list("CMAKE_REQUIRED_INCLUDES"),
		libraries: list("CMAKE_REQUIRED_LIBRARIES"),
		run,
	}
}

fn outcome(interpreter: &Interpreter, variable: &str, request: &ProbeRequest) -> Result<Option<ProbeOutcome>> {
	if let Some(runner) = &interpreter.env.probe_runner {
		let result = runner
			.probe(request)
			.map_err(|error| CmakeError::evaluation(format!("probe for `{variable}` could not run: {error}")))?;
		return Ok(Some(result));
	}
	Ok(None)
}

fn undeclared(variable: &str) -> CmakeError {
	CmakeError::unsupported(format!("configure check `{variable}` has no declared result"))
		.with_help(format!(
			"declare it under [frontend.cmake.probes] ({variable} = true) or set probe_mode = \"host\" in [frontend.cmake] to run it with the system compiler"
		))
}

fn declared(interpreter: &Interpreter, variable: &str) -> Option<String> {
	interpreter.env.probes.get(variable).cloned()
}

fn already_known(interpreter: &Interpreter, variable: &str) -> bool {
	interpreter.vars.get(variable).is_some()
}

fn record_flag(interpreter: &mut Interpreter, variable: &str, success: bool) {
	interpreter.vars.cache_set(variable, if success { "1" } else { "" });
}

fn boolean_check(
	interpreter: &mut Interpreter,
	variable: &str,
	language: ProbeLanguage,
	source: String,
	run: bool,
) -> Result<()> {
	if already_known(interpreter, variable) {
		return Ok(());
	}
	if let Some(value) = declared(interpreter, variable) {
		record_flag(interpreter, variable, crate::condition::is_true_constant(&value));
		return Ok(());
	}
	let request = probe_request(interpreter, language, source, run);
	let Some(result) = outcome(interpreter, variable, &request)? else {
		return Err(undeclared(variable));
	};
	let success = result.compiled && (!run || result.ran);
	record_flag(interpreter, variable, success);
	Ok(())
}

fn include_source(headers: &[String]) -> String {
	let mut source = String::new();
	for header in headers {
		source.push_str(&format!("#include <{header}>\n"));
	}
	source.push_str(TRIVIAL_MAIN);
	source
}

fn check_include_file(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(2)?;
	let source = include_source(&invocation.args[..1]);
	boolean_check(interpreter, &invocation.args[1], ProbeLanguage::C, source, false)
}

fn check_include_file_cxx(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(2)?;
	let source = include_source(&invocation.args[..1]);
	boolean_check(interpreter, &invocation.args[1], ProbeLanguage::Cxx, source, false)
}

fn check_include_files(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(2)?;
	let headers = split_list(&invocation.args[0]);
	let source = include_source(&headers);
	boolean_check(interpreter, &invocation.args[1], ProbeLanguage::C, source, false)
}

fn symbol_source(headers: &[String], symbol: &str) -> String {
	let mut source = String::new();
	for header in headers {
		source.push_str(&format!("#include <{header}>\n"));
	}
	source.push_str(&format!(
		"int main(int argc, char** argv) {{\n(void)argv;\n#ifndef {symbol}\n return ((int*)(&{symbol}))[argc];\n#else\n (void)argc;\n return 0;\n#endif\n}}\n"
	));
	source
}

fn check_symbol_exists(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let [symbol, headers, variable, ..] = invocation.args.as_slice() else {
		return Err(CmakeError::evaluation(
			"check_symbol_exists needs a symbol, headers and a variable",
		));
	};
	let source = symbol_source(&split_list(headers), symbol);
	boolean_check(interpreter, variable, ProbeLanguage::C, source, false)
}

fn check_cxx_symbol_exists(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let [symbol, headers, variable, ..] = invocation.args.as_slice() else {
		return Err(CmakeError::evaluation(
			"check_cxx_symbol_exists needs a symbol, headers and a variable",
		));
	};
	let source = symbol_source(&split_list(headers), symbol);
	boolean_check(interpreter, variable, ProbeLanguage::Cxx, source, false)
}

fn check_function_exists(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let [function, variable, ..] = invocation.args.as_slice() else {
		return Err(CmakeError::evaluation(
			"check_function_exists needs a function and a variable",
		));
	};
	let source = format!("char {function}(void);\nint main(void) {{ return {function}(); }}\n");
	boolean_check(interpreter, variable, ProbeLanguage::C, source, false)
}

fn check_library_exists(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let [library, function, _location, variable, ..] = invocation.args.as_slice() else {
		return Err(CmakeError::evaluation(
			"check_library_exists needs a library, a function, a location and a variable",
		));
	};
	let source = format!("char {function}(void);\nint main(void) {{ return {function}(); }}\n");
	let previous = interpreter.vars.get("CMAKE_REQUIRED_LIBRARIES").map(str::to_string);
	interpreter.vars.set("CMAKE_REQUIRED_LIBRARIES", library.clone());
	let result = boolean_check(interpreter, variable, ProbeLanguage::C, source, false);
	match previous {
		Some(value) => interpreter.vars.set("CMAKE_REQUIRED_LIBRARIES", value),
		None => interpreter.vars.unset("CMAKE_REQUIRED_LIBRARIES"),
	}
	result
}

fn check_struct_has_member(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let [structure, member, headers, variable, ..] = invocation.args.as_slice() else {
		return Err(CmakeError::evaluation(
			"check_struct_has_member needs a struct, a member, headers and a variable",
		));
	};
	let mut source = String::new();
	for header in split_list(headers) {
		source.push_str(&format!("#include <{header}>\n"));
	}
	source.push_str(&format!(
		"int main(void) {{\n {structure} tmp;\n (void)sizeof(tmp.{member});\n return 0;\n}}\n"
	));
	let language = match invocation.args.iter().any(|word| word == "CXX") {
		true => ProbeLanguage::Cxx,
		false => ProbeLanguage::C,
	};
	boolean_check(interpreter, variable, language, source, false)
}

fn source_check(interpreter: &mut Interpreter, invocation: &Invocation, language: ProbeLanguage, run: bool) -> Result<()> {
	let [source, variable, ..] = invocation.args.as_slice() else {
		return Err(CmakeError::evaluation(format!(
			"{} needs a source and a variable",
			invocation.name()
		)));
	};
	boolean_check(interpreter, variable, language, source.clone(), run)
}

fn check_c_source_compiles(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	source_check(interpreter, invocation, ProbeLanguage::C, false)
}

fn check_cxx_source_compiles(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	source_check(interpreter, invocation, ProbeLanguage::Cxx, false)
}

fn check_c_source_runs(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	source_check(interpreter, invocation, ProbeLanguage::C, true)
}

fn check_cxx_source_runs(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	source_check(interpreter, invocation, ProbeLanguage::Cxx, true)
}

fn flag_check(interpreter: &mut Interpreter, invocation: &Invocation, language: ProbeLanguage) -> Result<()> {
	let [flag, variable, ..] = invocation.args.as_slice() else {
		return Err(CmakeError::evaluation(format!(
			"{} needs a flag and a variable",
			invocation.name()
		)));
	};
	let previous = interpreter.vars.get("CMAKE_REQUIRED_FLAGS").map(str::to_string);
	let combined = match &previous {
		Some(existing) => format!("{existing} {flag}"),
		None => flag.clone(),
	};
	interpreter.vars.set("CMAKE_REQUIRED_FLAGS", combined);
	let result = boolean_check(interpreter, variable, language, TRIVIAL_MAIN.to_string(), false);
	match previous {
		Some(value) => interpreter.vars.set("CMAKE_REQUIRED_FLAGS", value),
		None => interpreter.vars.unset("CMAKE_REQUIRED_FLAGS"),
	}
	result
}

fn check_c_compiler_flag(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	flag_check(interpreter, invocation, ProbeLanguage::C)
}

fn check_cxx_compiler_flag(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	flag_check(interpreter, invocation, ProbeLanguage::Cxx)
}

fn check_type_size(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(2)?;
	let type_name = &invocation.args[0];
	let variable = &invocation.args[1];
	if already_known(interpreter, &format!("HAVE_{variable}")) {
		return Ok(());
	}

	let size = match declared(interpreter, variable) {
		Some(value) => Some(value),
		None => {
			let language = match invocation.args.iter().any(|word| word == "CXX") {
				true => ProbeLanguage::Cxx,
				false => ProbeLanguage::C,
			};
			let source = format!(
				"#include <stdio.h>\n#include <stddef.h>\n#include <stdint.h>\n#include <sys/types.h>\nint main(void) {{ printf(\"%zu\", sizeof({type_name})); return 0; }}\n"
			);
			let request = probe_request(interpreter, language, source, true);
			let Some(result) = outcome(interpreter, variable, &request)? else {
				return Err(undeclared(variable));
			};
			(result.compiled && result.ran).then(|| result.output.trim().to_string())
		}
	};

	match size.filter(|value| !value.is_empty()) {
		Some(value) => {
			interpreter.vars.cache_set(variable, value);
			interpreter.vars.cache_set(&format!("HAVE_{variable}"), "TRUE");
		}
		None => {
			interpreter.vars.cache_set(variable, "");
			interpreter.vars.cache_set(&format!("HAVE_{variable}"), "");
		}
	}
	Ok(())
}

struct TryOptions {
	definitions: Vec<String>,
	libraries: Vec<String>,
	compile_output: Option<String>,
	run_output: Option<String>,
}

fn try_options(arguments: &[String]) -> TryOptions {
	let mut options = TryOptions {
		definitions: Vec::new(),
		libraries: Vec::new(),
		compile_output: None,
		run_output: None,
	};
	let mut mode = "";
	let mut index = 0;
	while index < arguments.len() {
		match arguments[index].as_str() {
			"COMPILE_DEFINITIONS" | "LINK_LIBRARIES" | "CMAKE_FLAGS" | "ARGS" | "SOURCES" | "LINK_OPTIONS" => {
				mode = arguments[index].as_str();
			}
			"COMPILE_OUTPUT_VARIABLE" | "OUTPUT_VARIABLE" => {
				index += 1;
				options.compile_output = arguments.get(index).cloned();
				mode = "";
			}
			"RUN_OUTPUT_VARIABLE" => {
				index += 1;
				options.run_output = arguments.get(index).cloned();
				mode = "";
			}
			value => match mode {
				"COMPILE_DEFINITIONS" => options.definitions.push(value.trim_start_matches("-D").to_string()),
				"LINK_LIBRARIES" => options.libraries.push(value.to_string()),
				_ => {}
			},
		}
		index += 1;
	}
	options
}

fn source_language(path: &str) -> ProbeLanguage {
	match crate::paths::extension(path) {
		".c" => ProbeLanguage::C,
		_ => ProbeLanguage::Cxx,
	}
}

fn try_build(interpreter: &mut Interpreter, invocation: &Invocation, run: bool) -> Result<()> {
	let arguments = &invocation.args;
	let (result_variables, rest) = match run {
		true => {
			invocation.require(4)?;
			(&arguments[..2], &arguments[2..])
		}
		false => {
			invocation.require(2)?;
			(&arguments[..1], &arguments[1..])
		}
	};

	let source_path = match rest.iter().position(|word| word == "SOURCES") {
		Some(position) => rest.get(position + 1),
		None => rest.get(1),
	}
	.ok_or_else(|| CmakeError::evaluation(format!("{} needs a source file", invocation.name())))?;
	let resolved = interpreter.resolve_source_path(source_path);
	let source = interpreter
		.read_workspace_file(&resolved)
		.map_err(|error| CmakeError::evaluation(format!("{} cannot read `{resolved}`: {error}", invocation.name())))?;

	let options = try_options(rest);
	let mut request = probe_request(interpreter, source_language(&resolved), source, run);
	request.definitions.extend(options.definitions.clone());
	request.libraries.extend(options.libraries.clone());

	let variable = result_variables[0].as_str();
	let Some(result) = outcome(interpreter, variable, &request)? else {
		return Err(CmakeError::unsupported(format!("{} needs a compiler", invocation.name()))
			.with_help("set probe_mode = \"host\" in [frontend.cmake] to run it with the system compiler"));
	};

	if let Some(name) = &options.compile_output {
		interpreter.vars.set(name, result.compile_output.clone());
	}
	if let Some(name) = &options.run_output {
		interpreter.vars.set(name, result.output.clone());
	}

	let compiled = if result.compiled { "TRUE" } else { "FALSE" };
	if run {
		interpreter.vars.set(&result_variables[1], compiled);
		let exit = match (result.compiled, result.ran) {
			(false, _) => "FAILED_TO_RUN",
			(true, true) => "0",
			(true, false) => "1",
		};
		interpreter.vars.set(variable, exit);
	} else {
		interpreter.vars.set(variable, compiled);
	}
	Ok(())
}

fn try_compile(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	try_build(interpreter, invocation, false)
}

fn try_run(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	try_build(interpreter, invocation, true)
}

fn check_linker_flag(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let [language, flag, variable, ..] = invocation.args.as_slice() else {
		return Err(CmakeError::evaluation(
			"check_linker_flag needs a language, a flag and a variable",
		));
	};
	let language = match language.as_str() {
		"C" => ProbeLanguage::C,
		"CXX" => ProbeLanguage::Cxx,
		other => {
			return Err(CmakeError::unsupported(format!(
				"check_linker_flag for language `{other}` is not supported"
			)));
		}
	};
	let previous = interpreter.vars.get("CMAKE_REQUIRED_LINK_OPTIONS").map(str::to_string);
	let mut combined = split_list(previous.as_deref().unwrap_or_default());
	combined.push(flag.clone());
	interpreter
		.vars
		.set("CMAKE_REQUIRED_LINK_OPTIONS", crate::expand::join_list(&combined));
	let result = boolean_check(interpreter, variable, language, TRIVIAL_MAIN.to_string(), false);
	match previous {
		Some(value) => interpreter.vars.set("CMAKE_REQUIRED_LINK_OPTIONS", value),
		None => interpreter.vars.unset("CMAKE_REQUIRED_LINK_OPTIONS"),
	}
	result
}

const CHECK_VARIABLES: &[&str] = &[
	"CMAKE_REQUIRED_FLAGS",
	"CMAKE_REQUIRED_DEFINITIONS",
	"CMAKE_REQUIRED_INCLUDES",
	"CMAKE_REQUIRED_LINK_OPTIONS",
	"CMAKE_REQUIRED_LIBRARIES",
	"CMAKE_REQUIRED_QUIET",
];

fn clear_check_variables(interpreter: &mut Interpreter) {
	for name in CHECK_VARIABLES {
		interpreter.vars.unset(name);
	}
}

fn push_check_state(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let saved: Vec<(String, Option<String>)> = CHECK_VARIABLES
		.iter()
		.map(|name| ((*name).to_string(), interpreter.vars.get(name).map(str::to_string)))
		.collect();
	interpreter.check_states.push(saved);
	if invocation.args.iter().any(|word| word == "RESET") {
		clear_check_variables(interpreter);
	}
	Ok(())
}

fn pop_check_state(interpreter: &mut Interpreter, _invocation: &Invocation) -> Result<()> {
	let Some(saved) = interpreter.check_states.pop() else {
		return Err(CmakeError::evaluation("cmake_pop_check_state without a matching push"));
	};
	for (name, value) in saved {
		match value {
			Some(value) => interpreter.vars.set(&name, value),
			None => interpreter.vars.unset(&name),
		}
	}
	Ok(())
}

fn reset_check_state(interpreter: &mut Interpreter, _invocation: &Invocation) -> Result<()> {
	clear_check_variables(interpreter);
	Ok(())
}

fn test_big_endian(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let variable = &invocation.args[0];
	if already_known(interpreter, variable) {
		return Ok(());
	}

	let big_endian = match declared(interpreter, variable) {
		Some(value) => crate::condition::is_true_constant(&value),
		None => {
			let source = "int main(void) { unsigned int one = 1; return *(unsigned char*)&one == 1 ? 1 : 0; }\n".to_string();
			let request = probe_request(interpreter, ProbeLanguage::C, source, true);
			let Some(result) = outcome(interpreter, variable, &request)? else {
				return Err(undeclared(variable));
			};
			result.compiled && result.ran
		}
	};
	interpreter.vars.cache_set(variable, if big_endian { "1" } else { "0" });
	Ok(())
}
