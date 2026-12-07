use std::collections::HashMap;

use crate::error::{CmakeError, Result};
use crate::expand::split_list;
use crate::model::{Message, MessageLevel, TestSpec};

use super::{Handler, Invocation};
use crate::interpreter::Interpreter;

const IGNORED_COMMANDS: &[&str] = &[
	"install",
	"export",
	"source_group",
	"set_directory_properties",
	"define_property",
	"set_tests_properties",
	"cpack_add_component",
	"enable_testing",
	"add_feature_info",
	"feature_summary",
	"write_basic_package_version_file",
	"configure_package_config_file",
	"set_package_properties",
];

pub fn register(table: &mut HashMap<&'static str, Handler>) {
	table.insert("cmake_minimum_required", cmake_minimum_required);
	table.insert("cmake_policy", cmake_policy);
	table.insert("project", project);
	table.insert("message", message);
	table.insert("enable_language", enable_language);
	table.insert("add_test", add_test);
	table.insert("doctest_discover_tests", discover_tests);
	table.insert("gtest_discover_tests", discover_tests);
	table.insert("cmake_dependent_option", dependent_option);
	table.insert("set_property", super::properties::set_property);
	table.insert("get_property", super::properties::get_property);
	table.insert("get_directory_property", super::properties::get_directory_property);
	for name in IGNORED_COMMANDS {
		table.insert(name, ignore);
	}
}

fn ignore(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	interpreter.note_ignored(invocation);
	Ok(())
}

fn cmake_minimum_required(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let position = invocation
		.args
		.iter()
		.position(|word| word == "VERSION")
		.ok_or_else(|| CmakeError::evaluation("cmake_minimum_required needs VERSION <version>"))?;
	let version = invocation
		.args
		.get(position + 1)
		.ok_or_else(|| CmakeError::evaluation("cmake_minimum_required VERSION needs a value"))?;
	interpreter.vars.set("CMAKE_MINIMUM_REQUIRED_VERSION", version.clone());
	Ok(())
}

fn cmake_policy(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	if invocation.args.first().is_some_and(|word| word == "GET") {
		let [_, _, variable, ..] = invocation.args.as_slice() else {
			return Err(CmakeError::evaluation("cmake_policy(GET) needs a policy and a variable"));
		};
		interpreter.vars.set(variable, "NEW");
	}
	Ok(())
}

fn project(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let name = invocation.args[0].clone();

	let mut languages: Vec<String> = Vec::new();
	let mut version = String::new();
	let mut mode = "";
	for word in &invocation.args[1..] {
		match word.as_str() {
			"VERSION" | "LANGUAGES" | "DESCRIPTION" | "HOMEPAGE_URL" | "COMPAT_VERSION" | "SPDX_LICENSE" => {
				mode = word.as_str();
			}
			value => match mode {
				"VERSION" => version = value.to_string(),
				"LANGUAGES" | "" => languages.push(value.to_string()),
				_ => {}
			},
		}
	}
	for language in &languages {
		check_language(language)?;
	}

	let source = interpreter.absolute(&interpreter.current_source_dir());
	let binary = interpreter.absolute(&interpreter.directory().binary.clone());
	let top_level = interpreter.directories.len() == 1;
	let flag = if top_level { "ON" } else { "OFF" };

	interpreter.vars.set("PROJECT_NAME", name.clone());
	interpreter.vars.set("PROJECT_SOURCE_DIR", source.clone());
	interpreter.vars.set("PROJECT_BINARY_DIR", binary.clone());
	interpreter.vars.set(&format!("{name}_SOURCE_DIR"), source);
	interpreter.vars.set(&format!("{name}_BINARY_DIR"), binary);
	interpreter.vars.set("PROJECT_IS_TOP_LEVEL", flag);
	interpreter.vars.set(&format!("{name}_IS_TOP_LEVEL"), flag);
	if top_level {
		interpreter.vars.set("CMAKE_PROJECT_NAME", name.clone());
	}

	if !version.is_empty() {
		let parts: Vec<&str> = version.split('.').collect();
		interpreter.vars.set("PROJECT_VERSION", version.clone());
		interpreter.vars.set(&format!("{name}_VERSION"), version.clone());
		for (index, label) in ["MAJOR", "MINOR", "PATCH", "TWEAK"].iter().enumerate() {
			let part = parts.get(index).copied().unwrap_or("0").to_string();
			interpreter.vars.set(&format!("PROJECT_VERSION_{label}"), part.clone());
			interpreter.vars.set(&format!("{name}_VERSION_{label}"), part);
		}
	}
	Ok(())
}

fn check_language(language: &str) -> Result<()> {
	match language {
		"C" | "CXX" | "ASM" | "NONE" => Ok(()),
		other => Err(
			CmakeError::unsupported(format!("language `{other}` is not supported")).with_help(
				"forge's C cell builds C and C++ sources; ASM may be declared but assembly sources are not compiled",
			),
		),
	}
}

fn enable_language(_interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	for language in &invocation.args {
		if language != "OPTIONAL" {
			check_language(language)?;
		}
	}
	Ok(())
}

fn message(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let mode = invocation.args.first().map(String::as_str).unwrap_or("");
	let (level, skip) = match mode {
		"FATAL_ERROR" | "SEND_ERROR" => {
			let text = invocation.args[1..].concat();
			return Err(CmakeError::fatal(text));
		}
		"WARNING" | "AUTHOR_WARNING" | "DEPRECATION" => (MessageLevel::Warning, 1),
		"STATUS" | "NOTICE" | "VERBOSE" | "DEBUG" | "TRACE" | "CHECK_START" | "CHECK_PASS" | "CHECK_FAIL"
		| "CONFIGURE_LOG" => (MessageLevel::Status, 1),
		_ => (MessageLevel::Status, 0),
	};
	interpreter.project.messages.push(Message {
		level,
		text: invocation.args[skip..].concat(),
		span: invocation.command.span.clone(),
	});
	Ok(())
}

fn add_test(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(2)?;
	let named_form = invocation.args[0] == "NAME";
	let (name, tail) = if named_form {
		(invocation.args[1].clone(), &invocation.args[2..])
	} else {
		(invocation.args[0].clone(), &invocation.args[1..])
	};

	let mut command: Vec<String> = Vec::new();
	let mut working_directory = None;
	let mut mode = if named_form { "" } else { "COMMAND" };
	let mut index = 0;
	while index < tail.len() {
		match tail[index].as_str() {
			"COMMAND" => mode = "COMMAND",
			"WORKING_DIRECTORY" => {
				index += 1;
				working_directory = tail.get(index).cloned();
				mode = "";
			}
			"CONFIGURATIONS" | "COMMAND_EXPAND_LISTS" => mode = "",
			value if mode == "COMMAND" => command.push(value.to_string()),
			_ => {}
		}
		index += 1;
	}

	if command.is_empty() {
		return Err(CmakeError::evaluation(format!("add_test `{name}` has no COMMAND")));
	}
	interpreter.project.tests.push(TestSpec {
		name,
		command,
		working_directory,
		defined_at: invocation.command.span.clone(),
	});
	Ok(())
}

fn discover_tests(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let target = invocation.args[0].clone();
	interpreter.project.tests.push(TestSpec {
		name: target.clone(),
		command: vec![target],
		working_directory: None,
		defined_at: invocation.command.span.clone(),
	});
	Ok(())
}

fn dependent_option(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(5)?;
	let name = &invocation.args[0];
	let default = &invocation.args[2];
	let mut enabled = true;
	for clause in split_list(&invocation.args[3]) {
		let operands: Vec<crate::condition::Operand> = clause
			.split_whitespace()
			.map(|text| crate::condition::Operand {
				text: text.to_string(),
				quoted: false,
			})
			.collect();
		if !crate::condition::evaluate(&operands, interpreter)? {
			enabled = false;
			break;
		}
	}
	let forced = invocation.args.get(4).cloned().unwrap_or_default();

	if enabled {
		if interpreter.vars.get(name).is_none() {
			interpreter.vars.cache_set(name, default.clone());
		}
	} else {
		interpreter.vars.set(name, forced);
	}
	Ok(())
}
