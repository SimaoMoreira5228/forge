use std::collections::HashMap;
use std::path::Path;

use regex::Regex;

use crate::error::{CmakeError, Result};
use crate::expand::join_list;
use crate::paths;

use super::{Handler, Invocation};
use crate::interpreter::{Flow, Interpreter};

pub fn register(table: &mut HashMap<&'static str, Handler>) {
	table.insert("file", file);
	table.insert("get_filename_component", get_filename_component);
	table.insert("cmake_path", cmake_path);
	table.insert("include", include);
	table.insert("include_guard", include_guard);
	table.insert("add_subdirectory", add_subdirectory);
}

fn file(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let subcommand = invocation.args[0].as_str();
	let rest = &invocation.args[1..];

	match subcommand {
		"GLOB" | "GLOB_RECURSE" => glob(interpreter, subcommand == "GLOB_RECURSE", rest),
		"READ" => read(interpreter, rest),
		"REAL_PATH" => real_path(interpreter, rest),
		"RELATIVE_PATH" => {
			let [variable, base, path] = rest else {
				return Err(CmakeError::evaluation(
					"file(RELATIVE_PATH) needs a variable, a directory and a path",
				));
			};
			interpreter.vars.set(variable, paths::relative_to(path, base));
			Ok(())
		}
		"TO_CMAKE_PATH" | "TO_NATIVE_PATH" => {
			let [path, variable] = rest else {
				return Err(CmakeError::evaluation(format!(
					"file({subcommand}) needs a path and a variable"
				)));
			};
			interpreter.vars.set(variable, path.replace('\\', "/"));
			Ok(())
		}
		"MAKE_DIRECTORY" | "REMOVE" | "REMOVE_RECURSE" | "CREATE_LINK" | "TOUCH" => {
			interpreter.note_ignored(invocation);
			if subcommand == "CREATE_LINK"
				&& let Some(position) = rest.iter().position(|word| word == "RESULT")
				&& let Some(variable) = rest.get(position + 1)
			{
				interpreter.vars.set(variable, "0");
			}
			Ok(())
		}
		other => Err(CmakeError::unsupported(format!("file({other}) is not supported"))
			.with_help("builds are hermetic, so commands that write, download or extract files are not implemented yet")),
	}
}

fn glob(interpreter: &mut Interpreter, recursive: bool, rest: &[String]) -> Result<()> {
	let (variable, arguments) = rest
		.split_first()
		.ok_or_else(|| CmakeError::evaluation("file(GLOB) needs an output variable"))?;

	let mut relative: Option<&str> = None;
	let mut list_directories = !recursive;
	let mut patterns: Vec<&str> = Vec::new();
	let mut index = 0;
	while index < arguments.len() {
		match arguments[index].as_str() {
			"CONFIGURE_DEPENDS" | "FOLLOW_SYMLINKS" => {}
			"RELATIVE" => {
				index += 1;
				relative = arguments.get(index).map(String::as_str);
			}
			"LIST_DIRECTORIES" => {
				index += 1;
				list_directories = arguments
					.get(index)
					.is_some_and(|value| value == "TRUE" || value == "ON" || value == "1");
			}
			pattern => patterns.push(pattern),
		}
		index += 1;
	}

	let mut matches: Vec<String> = Vec::new();
	for pattern in patterns {
		let absolute = interpreter.resolve_source_path(pattern);
		let found = if recursive {
			glob_recursive(interpreter, &absolute)?
		} else {
			glob_flat(interpreter, &absolute, list_directories)?
		};
		for path in found {
			if !matches.contains(&path) {
				matches.push(path);
			}
		}
	}
	matches.sort();

	if let Some(base) = relative {
		let base = interpreter.resolve_source_path(base);
		matches = matches.iter().map(|path| paths::relative_to(path, &base)).collect();
	}
	interpreter.vars.set(variable, join_list(&matches));
	Ok(())
}

fn wildcard_regex(pattern: &str) -> Result<Regex> {
	let mut expression = String::from("^");
	let mut chars = pattern.chars().peekable();
	while let Some(ch) = chars.next() {
		match ch {
			'*' => expression.push_str("[^/]*"),
			'?' => expression.push_str("[^/]"),
			'[' => {
				expression.push('[');
				for inner in chars.by_ref() {
					expression.push(inner);
					if inner == ']' {
						break;
					}
				}
			}
			other => expression.push_str(&regex::escape(&other.to_string())),
		}
	}
	expression.push('$');
	Regex::new(&expression).map_err(|error| CmakeError::evaluation(format!("invalid glob `{pattern}`: {error}")))
}

fn has_wildcard(segment: &str) -> bool {
	segment.contains(['*', '?', '['])
}

fn glob_flat(interpreter: &Interpreter, pattern: &str, list_directories: bool) -> Result<Vec<String>> {
	let mut current = vec![String::new()];
	let absolute = paths::is_absolute(pattern);
	let segments: Vec<&str> = pattern.split('/').filter(|segment| !segment.is_empty()).collect();
	let last = segments.len().saturating_sub(1);

	for (position, segment) in segments.iter().enumerate() {
		let mut next = Vec::new();
		for base in &current {
			if !has_wildcard(segment) {
				let candidate = join_segments(base, segment, absolute);
				if interpreter.workspace_path(&candidate).exists() {
					next.push(candidate);
				}
				continue;
			}
			let matcher = wildcard_regex(segment)?;
			let directory = if base.is_empty() && !absolute {
				".".to_string()
			} else {
				base.clone()
			};
			for name in list_names(interpreter.workspace_path(&directory).as_path()) {
				if matcher.is_match(&name) {
					next.push(join_segments(base, &name, absolute));
				}
			}
		}
		current = next;
		if position < last {
			current.retain(|path| interpreter.workspace_path(path).is_dir());
		}
	}

	current.retain(|path| list_directories || !interpreter.workspace_path(path).is_dir());
	Ok(current.into_iter().map(|path| paths::normalize(&path)).collect())
}

fn join_segments(base: &str, segment: &str, absolute: bool) -> String {
	match (base.is_empty(), absolute) {
		(true, true) => format!("/{segment}"),
		(true, false) => segment.to_string(),
		(false, _) => format!("{base}/{segment}"),
	}
}

fn list_names(directory: &Path) -> Vec<String> {
	let Ok(entries) = std::fs::read_dir(directory) else {
		return Vec::new();
	};
	let mut names: Vec<String> = entries
		.flatten()
		.map(|entry| entry.file_name().to_string_lossy().into_owned())
		.collect();
	names.sort();
	names
}

fn glob_recursive(interpreter: &Interpreter, pattern: &str) -> Result<Vec<String>> {
	let (directory, file_pattern) = match pattern.rfind('/') {
		Some(index) => (&pattern[..index], &pattern[index + 1..]),
		None => (".", pattern),
	};
	if has_wildcard(directory) {
		return Err(CmakeError::unsupported(format!(
			"file(GLOB_RECURSE) with wildcards in the directory part (`{pattern}`) is not supported"
		)));
	}
	let matcher = wildcard_regex(file_pattern)?;
	let mut found = Vec::new();
	let mut pending = vec![paths::normalize(directory)];
	while let Some(current) = pending.pop() {
		for name in list_names(interpreter.workspace_path(&current).as_path()) {
			let path = paths::join(&current, &name);
			if interpreter.workspace_path(&path).is_dir() {
				pending.push(path);
			} else if matcher.is_match(&name) {
				found.push(path);
			}
		}
	}
	Ok(found)
}

fn read(interpreter: &mut Interpreter, rest: &[String]) -> Result<()> {
	let [path, variable, ..] = rest else {
		return Err(CmakeError::evaluation("file(READ) needs a path and a variable"));
	};
	let resolved = interpreter.resolve_source_path(path);
	let text = interpreter
		.read_workspace_file(&resolved)
		.map_err(|error| CmakeError::evaluation(format!("file(READ) cannot read `{resolved}`: {error}")))?;
	interpreter.vars.set(variable, text);
	Ok(())
}

fn real_path(interpreter: &mut Interpreter, rest: &[String]) -> Result<()> {
	let [path, variable, ..] = rest else {
		return Err(CmakeError::evaluation("file(REAL_PATH) needs a path and a variable"));
	};
	let base = match rest.iter().position(|word| word == "BASE_DIRECTORY") {
		Some(position) => rest.get(position + 1).cloned().unwrap_or_default(),
		None => interpreter.current_source_dir(),
	};
	interpreter.vars.set(variable, paths::join(&base, path));
	Ok(())
}

fn get_filename_component(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(3)?;
	let [variable, input, component, ..] = invocation.args.as_slice() else {
		unreachable!("require(3) guarantees three arguments");
	};
	let base = match invocation.args.iter().position(|word| word == "BASE_DIR") {
		Some(position) => invocation.args.get(position + 1).cloned().unwrap_or_default(),
		None => interpreter.current_source_dir(),
	};

	let value = match component.as_str() {
		"DIRECTORY" | "PATH" => paths::parent(input),
		"NAME" => paths::file_name(input).to_string(),
		"EXT" => paths::extension(input).to_string(),
		"LAST_EXT" => paths::last_extension(input).to_string(),
		"NAME_WE" => paths::stem(input).to_string(),
		"NAME_WLE" => {
			let name = paths::file_name(input);
			name.strip_suffix(paths::last_extension(input)).unwrap_or(name).to_string()
		}
		"ABSOLUTE" | "REALPATH" => paths::join(&base, input),
		other => {
			return Err(CmakeError::unsupported(format!(
				"get_filename_component({other}) is not supported"
			)));
		}
	};
	interpreter.vars.set(variable, value);
	Ok(())
}

fn cmake_path(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(2)?;
	let subcommand = invocation.args[0].as_str();
	match subcommand {
		"GET" => {
			let [_, variable, component, output, ..] = invocation.args.as_slice() else {
				return Err(CmakeError::evaluation(
					"cmake_path(GET) needs a path variable, a component and an output",
				));
			};
			let path = interpreter.vars.get(variable).unwrap_or_default().to_string();
			let value = match component.as_str() {
				"FILENAME" => paths::file_name(&path).to_string(),
				"EXTENSION" => paths::extension(&path).to_string(),
				"STEM" => paths::stem(&path).to_string(),
				"PARENT_PATH" => paths::parent(&path),
				"ROOT_DIRECTORY" => {
					if paths::is_absolute(&path) {
						"/".to_string()
					} else {
						String::new()
					}
				}
				other => return Err(CmakeError::unsupported(format!("cmake_path(GET {other}) is not supported"))),
			};
			interpreter.vars.set(output, value);
			Ok(())
		}
		"APPEND" => {
			let (variable, parts) = invocation.args[1..]
				.split_first()
				.ok_or_else(|| CmakeError::evaluation("cmake_path(APPEND) needs a variable"))?;
			let mut path = interpreter.vars.get(variable).unwrap_or_default().to_string();
			for part in parts.iter().take_while(|part| part.as_str() != "OUTPUT_VARIABLE") {
				path = if path.is_empty() {
					part.clone()
				} else {
					paths::join(&path, part)
				};
			}
			interpreter.vars.set(variable, path);
			Ok(())
		}
		"NORMAL_PATH" => {
			let variable = &invocation.args[1];
			let path = interpreter.vars.get(variable).unwrap_or_default().to_string();
			interpreter.vars.set(variable, paths::normalize(&path));
			Ok(())
		}
		"REMOVE_FILENAME" => {
			let variable = &invocation.args[1];
			let path = interpreter.vars.get(variable).unwrap_or_default().to_string();
			interpreter.vars.set(variable, paths::parent(&path));
			Ok(())
		}
		"IS_ABSOLUTE" => {
			let [_, variable, output] = invocation.args.as_slice() else {
				return Err(CmakeError::evaluation(
					"cmake_path(IS_ABSOLUTE) needs a path variable and an output",
				));
			};
			let path = interpreter.vars.get(variable).unwrap_or_default();
			let flag = if paths::is_absolute(path) { "TRUE" } else { "FALSE" };
			interpreter.vars.set(output, flag);
			Ok(())
		}
		other => Err(CmakeError::unsupported(format!("cmake_path({other}) is not supported"))),
	}
}

fn include(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let target = invocation.args[0].clone();
	let optional = invocation.args.iter().any(|word| word == "OPTIONAL");
	let result_variable = invocation
		.args
		.iter()
		.position(|word| word == "RESULT_VARIABLE")
		.and_then(|position| invocation.args.get(position + 1));

	let looks_like_path = target.contains('/') || target.ends_with(".cmake");
	let resolved = if looks_like_path {
		let path = interpreter.resolve_source_path(&target);
		interpreter.workspace_path(&path).is_file().then_some(path)
	} else {
		interpreter.find_module(&target)
	};

	let Some(path) = resolved else {
		if interpreter.builtin_module(&target)? {
			return Ok(());
		}
		if optional {
			if let Some(variable) = result_variable {
				interpreter.vars.set(variable, "NOTFOUND");
			}
			return Ok(());
		}
		return Err(CmakeError::evaluation(format!("include could not find `{target}`"))
			.with_help("add its directory to CMAKE_MODULE_PATH or use a path relative to the current directory"));
	};

	interpreter.run_file(&path)?;
	if let Some(variable) = result_variable {
		interpreter.vars.set(variable, path);
	}
	Ok(())
}

fn include_guard(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let current = interpreter
		.vars
		.get("CMAKE_CURRENT_LIST_FILE")
		.unwrap_or_default()
		.to_string();
	if !interpreter.included_once.insert(current) {
		interpreter.request_flow(Flow::Return);
	}
	let _ = invocation;
	Ok(())
}

fn add_subdirectory(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let source = interpreter.resolve_source_path(&invocation.args[0]);
	let explicit_binary = invocation
		.args
		.get(1)
		.filter(|word| !matches!(word.as_str(), "EXCLUDE_FROM_ALL" | "SYSTEM"));
	let exclude = invocation.args.iter().any(|word| word == "EXCLUDE_FROM_ALL");

	let current_binary = interpreter.directory().binary.clone();
	let current_source = interpreter.current_source_dir();
	let binary = match explicit_binary {
		Some(path) => paths::join(&current_binary, path),
		None => paths::join(&current_binary, &paths::relative_to(&source, &current_source)),
	};

	let entry = paths::join(&source, "CMakeLists.txt");
	if !interpreter.workspace_path(&entry).is_file() {
		return Err(CmakeError::evaluation(format!("add_subdirectory: `{entry}` does not exist")));
	}

	interpreter.enter_directory(&source, &binary);
	if exclude {
		interpreter.directory_mut().state.exclude_from_all = true;
	}
	interpreter.vars.push_frame();
	interpreter.vars.set("CMAKE_CURRENT_SOURCE_DIR", source);
	interpreter.vars.set("CMAKE_CURRENT_BINARY_DIR", binary);
	let result = interpreter.run_file(&entry);
	interpreter.vars.pop_frame();
	interpreter.leave_directory();
	result.map(|_| ())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn wildcard_patterns_translate_to_anchored_expressions() {
		let regex = wildcard_regex("*.c[pp]*").unwrap();
		assert!(regex.is_match("a.cpp"));
		assert!(regex.is_match("b.cpp.in"));
		assert!(!regex.is_match("dir/a.cpp"));
		assert!(wildcard_regex("a?c").unwrap().is_match("abc"));
	}
}
