use std::collections::HashMap;

use crate::error::{CmakeError, Result};
use crate::expand::split_list;
use crate::model::{IncludeDir, TargetKind};

use super::{Handler, Invocation};
use crate::interpreter::Interpreter;
use crate::interpreter::targets::push_scoped;

pub fn register(table: &mut HashMap<&'static str, Handler>) {
	table.insert("add_library", add_library);
	table.insert("add_executable", add_executable);
	table.insert("add_custom_target", add_custom_target);
	table.insert("target_sources", target_sources);
	table.insert("target_include_directories", target_include_directories);
	table.insert("target_compile_definitions", target_compile_definitions);
	table.insert("target_compile_options", target_compile_options);
	table.insert("target_compile_features", target_compile_features);
	table.insert("target_link_options", target_link_options);
	table.insert("target_link_libraries", target_link_libraries);
	table.insert("set_target_properties", set_target_properties);
	table.insert("get_target_property", get_target_property);
	table.insert("add_dependencies", add_dependencies);
	table.insert("set_source_files_properties", set_source_files_properties);
	table.insert("include_directories", include_directories);
	table.insert("add_compile_options", add_compile_options);
	table.insert("add_compile_definitions", add_compile_definitions);
	table.insert("add_definitions", add_definitions);
	table.insert("add_link_options", add_link_options);
	table.insert("link_directories", link_directories);
	table.insert("link_libraries", link_libraries);
}

fn is_scope(word: &str) -> bool {
	matches!(word, "PRIVATE" | "PUBLIC" | "INTERFACE")
}

fn scoped_groups(arguments: &[String]) -> Result<Vec<(String, Vec<String>)>> {
	let mut groups: Vec<(String, Vec<String>)> = Vec::new();
	for word in arguments {
		if is_scope(word) {
			groups.push((word.clone(), Vec::new()));
			continue;
		}
		match groups.last_mut() {
			Some((_, items)) => items.push(word.clone()),
			None => {
				return Err(CmakeError::evaluation(format!(
					"expected PRIVATE, PUBLIC or INTERFACE before `{word}`"
				)));
			}
		}
	}
	Ok(groups)
}

fn target_and_rest<'a>(invocation: &'a Invocation) -> Result<(&'a str, &'a [String])> {
	invocation.require(2)?;
	Ok((invocation.args[0].as_str(), &invocation.args[1..]))
}

fn add_library(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let name = invocation.args[0].clone();
	let rest = &invocation.args[1..];

	if rest.first().is_some_and(|word| word == "ALIAS") {
		let original = rest
			.get(1)
			.ok_or_else(|| CmakeError::evaluation("add_library(ALIAS) needs a target"))?;
		return add_alias(interpreter, &name, original);
	}

	let mut kind = None;
	let mut imported = false;
	let mut exclude = false;
	let mut sources: Vec<String> = Vec::new();
	for word in rest {
		match word.as_str() {
			"STATIC" => kind = Some(TargetKind::Static),
			"SHARED" => kind = Some(TargetKind::Shared),
			"MODULE" => kind = Some(TargetKind::Module),
			"OBJECT" => kind = Some(TargetKind::Object),
			"INTERFACE" => kind = Some(TargetKind::Interface),
			"UNKNOWN" => kind = Some(TargetKind::Static),
			"IMPORTED" => imported = true,
			"GLOBAL" => {}
			"EXCLUDE_FROM_ALL" => exclude = true,
			source => sources.push(source.to_string()),
		}
	}

	let kind = kind.unwrap_or_else(|| {
		let shared = interpreter
			.vars
			.get("BUILD_SHARED_LIBS")
			.is_some_and(crate::condition::is_true_constant);
		if shared { TargetKind::Shared } else { TargetKind::Static }
	});

	interpreter.create_target(&name, kind, &invocation.command.span, exclude)?;
	if imported {
		interpreter.require_target(&name)?.imported = true;
	}
	interpreter.add_target_sources(&name, &sources)
}

fn add_alias(interpreter: &mut Interpreter, alias: &str, original: &str) -> Result<()> {
	if !interpreter.project.has_target(original) {
		return Err(CmakeError::evaluation(format!("cannot alias `{original}`: no such target")));
	}
	interpreter.project.add_alias(alias, original);
	Ok(())
}

fn add_executable(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let name = invocation.args[0].clone();
	let rest = &invocation.args[1..];

	if rest.first().is_some_and(|word| word == "ALIAS") {
		let original = rest
			.get(1)
			.ok_or_else(|| CmakeError::evaluation("add_executable(ALIAS) needs a target"))?;
		return add_alias(interpreter, &name, original);
	}

	let mut imported = false;
	let mut exclude = false;
	let mut sources: Vec<String> = Vec::new();
	for word in rest {
		match word.as_str() {
			"IMPORTED" => imported = true,
			"GLOBAL" | "WIN32" | "MACOSX_BUNDLE" => {}
			"EXCLUDE_FROM_ALL" => exclude = true,
			source => sources.push(source.to_string()),
		}
	}

	interpreter.create_target(&name, TargetKind::Executable, &invocation.command.span, exclude)?;
	if imported {
		interpreter.require_target(&name)?.imported = true;
	}
	interpreter.add_target_sources(&name, &sources)
}

fn target_sources(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let (name, rest) = target_and_rest(invocation)?;
	if rest.iter().any(|word| word == "FILE_SET") {
		return Err(CmakeError::unsupported("target_sources(FILE_SET) is not supported"));
	}
	for (scope, items) in scoped_groups(rest)? {
		if scope == "INTERFACE" {
			return Err(CmakeError::unsupported("target_sources(INTERFACE) is not supported"));
		}
		interpreter.add_target_sources(name, &items)?;
	}
	Ok(())
}

fn target_include_directories(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let (name, rest) = target_and_rest(invocation)?;
	let system = rest.iter().any(|word| word == "SYSTEM");
	let remaining: Vec<String> = rest
		.iter()
		.filter(|word| !matches!(word.as_str(), "SYSTEM" | "BEFORE" | "AFTER"))
		.cloned()
		.collect();

	for (scope, items) in scoped_groups(&remaining)? {
		let directories: Vec<IncludeDir> = items
			.iter()
			.map(|path| IncludeDir {
				path: interpreter.normalized_include(path),
				system,
			})
			.collect();
		let target = interpreter.require_target(name)?;
		push_scoped(
			&mut target.build.include_dirs,
			&mut target.interface.include_dirs,
			&scope,
			directories,
		)?;
	}
	Ok(())
}

fn strip_definition_prefix(definition: &str) -> String {
	definition.strip_prefix("-D").unwrap_or(definition).to_string()
}

fn target_compile_definitions(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let (name, rest) = target_and_rest(invocation)?;
	for (scope, items) in scoped_groups(rest)? {
		let definitions: Vec<String> = items.iter().map(|item| strip_definition_prefix(item)).collect();
		let target = interpreter.require_target(name)?;
		push_scoped(
			&mut target.build.definitions,
			&mut target.interface.definitions,
			&scope,
			definitions,
		)?;
	}
	Ok(())
}

fn target_compile_options(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let (name, rest) = target_and_rest(invocation)?;
	let remaining: Vec<String> = rest.iter().filter(|word| word.as_str() != "BEFORE").cloned().collect();
	for (scope, items) in scoped_groups(&remaining)? {
		let target = interpreter.require_target(name)?;
		push_scoped(&mut target.build.options, &mut target.interface.options, &scope, items)?;
	}
	Ok(())
}

fn target_compile_features(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let (name, rest) = target_and_rest(invocation)?;
	for (scope, items) in scoped_groups(rest)? {
		let target = interpreter.require_target(name)?;
		push_scoped(&mut target.build.features, &mut target.interface.features, &scope, items)?;
	}
	Ok(())
}

fn target_link_options(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let (name, rest) = target_and_rest(invocation)?;
	let remaining: Vec<String> = rest.iter().filter(|word| word.as_str() != "BEFORE").cloned().collect();
	for (scope, items) in scoped_groups(&remaining)? {
		let target = interpreter.require_target(name)?;
		push_scoped(
			&mut target.build.link_options,
			&mut target.interface.link_options,
			&scope,
			items,
		)?;
	}
	Ok(())
}

fn configuration_filtered(interpreter: &Interpreter, items: &[String]) -> Vec<String> {
	let debug = interpreter
		.vars
		.get("CMAKE_BUILD_TYPE")
		.is_some_and(|value| value.eq_ignore_ascii_case("debug"));
	let mut kept = Vec::new();
	let mut pending: Option<&str> = None;
	for item in items {
		if matches!(item.as_str(), "debug" | "optimized" | "general") {
			pending = Some(item.as_str());
			continue;
		}
		let keep = match pending.take() {
			Some("debug") => debug,
			Some("optimized") => !debug,
			_ => true,
		};
		if keep {
			kept.push(item.clone());
		}
	}
	kept
}

fn target_link_libraries(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let (name, rest) = target_and_rest(invocation)?;
	let mut groups: Vec<(String, Vec<String>)> = Vec::new();
	for word in rest {
		if is_scope(word) {
			groups.push((word.clone(), Vec::new()));
			continue;
		}
		if groups.is_empty() {
			groups.push(("PUBLIC".to_string(), Vec::new()));
		}
		groups.last_mut().expect("a group exists").1.push(word.clone());
	}

	for (scope, items) in groups {
		let items = configuration_filtered(interpreter, &items);
		let target = interpreter.require_target(name)?;
		push_scoped(&mut target.build.link_items, &mut target.interface.link_items, &scope, items)?;
	}
	Ok(())
}

fn set_target_properties(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let position = invocation
		.args
		.iter()
		.position(|word| word == "PROPERTIES")
		.ok_or_else(|| CmakeError::evaluation("set_target_properties needs PROPERTIES <name> <value>..."))?;
	let targets = &invocation.args[..position];
	let pairs = &invocation.args[position + 1..];
	if !pairs.len().is_multiple_of(2) {
		return Err(CmakeError::evaluation("set_target_properties needs name/value pairs"));
	}
	for target in targets {
		for pair in pairs.chunks(2) {
			interpreter.set_target_property(target, &pair[0], std::slice::from_ref(&pair[1]), false)?;
		}
	}
	Ok(())
}

fn get_target_property(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let [variable, target, property] = invocation.args.as_slice() else {
		return Err(CmakeError::evaluation(
			"get_target_property needs a variable, a target and a property",
		));
	};
	match interpreter.target_property(target, property) {
		Some(value) => interpreter.vars.set(variable, value),
		None => interpreter.vars.set(variable, format!("{variable}-NOTFOUND")),
	}
	Ok(())
}

fn add_dependencies(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let (name, dependencies) = target_and_rest(invocation)?;
	let target = interpreter.require_target(name)?;
	target.order_dependencies.extend(dependencies.iter().cloned());
	Ok(())
}

fn set_source_files_properties(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let position = invocation
		.args
		.iter()
		.position(|word| word == "PROPERTIES")
		.ok_or_else(|| CmakeError::evaluation("set_source_files_properties needs PROPERTIES <name> <value>..."))?;
	if invocation
		.args
		.iter()
		.any(|word| word == "DIRECTORY" || word == "TARGET_DIRECTORY")
	{
		return Err(CmakeError::unsupported(
			"set_source_files_properties(DIRECTORY) is not supported",
		));
	}
	let files = &invocation.args[..position];
	let pairs = &invocation.args[position + 1..];
	if !pairs.len().is_multiple_of(2) {
		return Err(CmakeError::evaluation("set_source_files_properties needs name/value pairs"));
	}
	for file in files {
		for pair in pairs.chunks(2) {
			interpreter.set_source_property(file, &pair[0], std::slice::from_ref(&pair[1]))?;
		}
	}
	Ok(())
}

fn include_directories(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let system = invocation.args.iter().any(|word| word == "SYSTEM");
	let directories: Vec<IncludeDir> = invocation
		.args
		.iter()
		.filter(|word| !matches!(word.as_str(), "SYSTEM" | "BEFORE" | "AFTER"))
		.map(|path| IncludeDir {
			path: interpreter.normalized_include(path),
			system,
		})
		.collect();

	interpreter.directory_mut().state.include_dirs.extend(directories.clone());
	let current = interpreter.current_source_dir();
	for target in interpreter.project.targets_in_directory_mut(&current) {
		target.build.include_dirs.extend(directories.clone());
	}
	Ok(())
}

fn add_compile_options(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	append_directory_requirements(interpreter, &[], &invocation.args);
	Ok(())
}

fn add_compile_definitions(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let definitions: Vec<String> = invocation.args.iter().map(|item| strip_definition_prefix(item)).collect();
	append_directory_requirements(interpreter, &definitions, &[]);
	Ok(())
}

fn add_definitions(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let mut definitions = Vec::new();
	let mut options = Vec::new();
	for flag in &invocation.args {
		match flag.strip_prefix("-D") {
			Some(definition) => definitions.push(definition.to_string()),
			None => options.push(flag.clone()),
		}
	}
	append_directory_requirements(interpreter, &definitions, &options);
	Ok(())
}

fn append_directory_requirements(interpreter: &mut Interpreter, definitions: &[String], options: &[String]) {
	let current = interpreter.current_source_dir();
	let state = &mut interpreter.directory_mut().state;
	state.definitions.extend(definitions.iter().cloned());
	state.options.extend(options.iter().cloned());
	for target in interpreter.project.targets_in_directory_mut(&current) {
		target.build.definitions.extend(definitions.iter().cloned());
		target.build.options.extend(options.iter().cloned());
	}
}

fn add_link_options(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	interpreter
		.directory_mut()
		.state
		.link_options
		.extend(invocation.args.iter().cloned());
	Ok(())
}

fn link_directories(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	for directory in invocation
		.args
		.iter()
		.filter(|word| !matches!(word.as_str(), "BEFORE" | "AFTER"))
	{
		let resolved = interpreter.resolve_source_path(directory);
		interpreter.directory_mut().state.link_options.push(format!("-L{resolved}"));
	}
	Ok(())
}

fn link_libraries(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let items: Vec<String> = invocation.args.iter().flat_map(|item| split_list(item)).collect();
	let filtered = configuration_filtered(interpreter, &items);
	interpreter.directory_mut().state.link_items.extend(filtered);
	Ok(())
}

fn add_custom_target(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let name = invocation.args[0].clone();
	if invocation.args[1..].iter().any(|word| word == "ALL") {
		return Err(CmakeError::unsupported(format!(
			"add_custom_target(`{name}` ALL) runs commands during the build, which is not supported"
		))
		.with_help("drop ALL so the target is only built on request, or express the step as a forge rule"));
	}

	interpreter.create_target(&name, TargetKind::Interface, &invocation.command.span, true)?;
	interpreter
		.require_target(&name)?
		.properties
		.insert("CUSTOM_TARGET".to_string(), "1".to_string());
	Ok(())
}
