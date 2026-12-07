use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;

use crate::condition::is_false_constant;
use crate::error::{CmakeError, Result};
use crate::paths;

use super::{Handler, Invocation};
use crate::interpreter::Interpreter;

pub fn register(table: &mut HashMap<&'static str, Handler>) {
	table.insert("configure_file", configure_file);
}

fn at_reference() -> &'static Regex {
	static PATTERN: OnceLock<Regex> = OnceLock::new();
	PATTERN.get_or_init(|| Regex::new(r"@([A-Za-z0-9_.+\-/]+)@").expect("static pattern is valid"))
}

fn brace_reference() -> &'static Regex {
	static PATTERN: OnceLock<Regex> = OnceLock::new();
	PATTERN.get_or_init(|| Regex::new(r"\$\{([A-Za-z0-9_.+\-/]+)\}").expect("static pattern is valid"))
}

fn configure_file(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(2)?;
	let input = interpreter.resolve_source_path(&invocation.args[0]);
	let output = resolve_output(interpreter, &invocation.args[1]);
	let flags = &invocation.args[2..];
	let copy_only = flags.iter().any(|word| word == "COPYONLY");
	let at_only = flags.iter().any(|word| word == "@ONLY");

	let text = interpreter
		.read_workspace_file(&input)
		.map_err(|error| CmakeError::evaluation(format!("configure_file cannot read `{input}`: {error}")))?;
	let configured = match copy_only {
		true => text,
		false => configure_text(interpreter, &text, at_only),
	};
	write_generated(interpreter, &output, &configured, false)
}

pub fn resolve_output(interpreter: &Interpreter, path: &str) -> String {
	if paths::is_absolute(path) {
		return interpreter.to_workspace(path);
	}
	paths::join(&interpreter.directory().binary, path)
}

pub fn write_generated(interpreter: &Interpreter, path: &str, content: &str, append: bool) -> Result<()> {
	let relative = paths::normalize(path);
	if !relative.starts_with("forge-out/") {
		return Err(
			CmakeError::unsupported(format!("writing `{relative}` outside the build directory is not supported"))
				.with_help("generated files must live under the CMake binary directory (forge-out/)"),
		);
	}

	let full = interpreter.workspace_path(&relative);
	if let Some(parent) = full.parent() {
		std::fs::create_dir_all(parent)
			.map_err(|error| CmakeError::evaluation(format!("cannot create `{}`: {error}", parent.display())))?;
	}

	let existing = std::fs::read_to_string(&full).unwrap_or_default();
	let next = match append {
		true => format!("{existing}{content}"),
		false => content.to_string(),
	};
	if existing == next {
		return Ok(());
	}
	std::fs::write(&full, next).map_err(|error| CmakeError::evaluation(format!("cannot write `{relative}`: {error}")))
}

fn configure_text(interpreter: &Interpreter, text: &str, at_only: bool) -> String {
	let mut output = String::with_capacity(text.len());
	for line in text.split_inclusive('\n') {
		output.push_str(&configure_line(interpreter, line, at_only));
	}
	output
}

fn configure_line(interpreter: &Interpreter, line: &str, at_only: bool) -> String {
	let trimmed = line.trim_start();
	let ending = &line[line.trim_end_matches(['\n', '\r']).len()..];

	if let Some(rest) = trimmed.strip_prefix("#cmakedefine01") {
		let name = rest.split_whitespace().next().unwrap_or_default();
		let value = if defined_true(interpreter, name) { 1 } else { 0 };
		return format!("#define {name} {value}{ending}");
	}

	if let Some(rest) = trimmed.strip_prefix("#cmakedefine") {
		let rest = rest.trim_start();
		let (name, value) = match rest.find(char::is_whitespace) {
			Some(index) => (&rest[..index], rest[index..].trim_end_matches(['\n', '\r']).trim_start()),
			None => (rest.trim_end_matches(['\n', '\r']), ""),
		};
		if !defined_true(interpreter, name) {
			return format!("/* #undef {name} */{ending}");
		}
		let value = substitute(interpreter, value, at_only);
		return match value.is_empty() {
			true => format!("#define {name}{ending}"),
			false => format!("#define {name} {value}{ending}"),
		};
	}

	substitute(interpreter, line, at_only)
}

fn defined_true(interpreter: &Interpreter, name: &str) -> bool {
	interpreter.vars.get(name).is_some_and(|value| !is_false_constant(value))
}

fn substitute(interpreter: &Interpreter, text: &str, at_only: bool) -> String {
	let lookup =
		|captures: &regex::Captures| -> String { interpreter.vars.get(&captures[1]).unwrap_or_default().to_string() };
	let replaced = at_reference().replace_all(text, lookup).into_owned();
	match at_only {
		true => replaced,
		false => brace_reference().replace_all(&replaced, lookup).into_owned(),
	}
}
