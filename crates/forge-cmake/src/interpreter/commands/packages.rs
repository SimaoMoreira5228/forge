use std::collections::HashMap;

use super::{Handler, Invocation};
use crate::environment::{ImportedTarget, Package};
use crate::error::{CmakeError, Result};
use crate::interpreter::Interpreter;
use crate::model::{IncludeDir, TargetKind};

pub fn register(table: &mut HashMap<&'static str, Handler>) {
	table.insert("find_package", find_package);
	table.insert("find_program", find_program);
	table.insert("pkg_check_modules", pkg_check_modules);
	table.insert("pkg_search_module", pkg_check_modules);
}

fn find_package(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let name = invocation.args[0].clone();
	let required = invocation.args.iter().any(|word| word == "REQUIRED");

	if name == "PkgConfig" {
		interpreter.vars.set("PkgConfig_FOUND", "1");
		interpreter.vars.set("PKG_CONFIG_FOUND", "1");
		return Ok(());
	}

	if name == "Threads" {
		define_threads(interpreter)?;
		return Ok(());
	}

	let package = interpreter
		.env
		.packages
		.get(&name)
		.or_else(|| {
			interpreter
				.env
				.packages
				.iter()
				.find(|(key, _)| key.eq_ignore_ascii_case(&name))
				.map(|(_, package)| package)
		})
		.cloned();

	let Some(package) = package else {
		if required {
			return Err(missing_package(&name, "packages"));
		}
		interpreter.vars.set(&format!("{name}_FOUND"), "0");
		return Ok(());
	};

	interpreter.vars.set(&format!("{name}_FOUND"), "1");
	for (variable, value) in &package.variables {
		interpreter.vars.set(variable, value.clone());
	}
	for (target_name, imported) in &package.targets {
		define_imported(interpreter, target_name, imported, invocation)?;
	}
	Ok(())
}

fn pkg_check_modules(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(2)?;
	let prefix = invocation.args[0].clone();
	let required = invocation.args.iter().any(|word| word == "REQUIRED");
	let imported_target = invocation.args.iter().any(|word| word == "IMPORTED_TARGET");

	let modules: Vec<&String> = invocation.args[1..]
		.iter()
		.filter(|word| {
			!matches!(
				word.as_str(),
				"REQUIRED" | "QUIET" | "IMPORTED_TARGET" | "GLOBAL" | "NO_CMAKE_PATH" | "NO_CMAKE_ENVIRONMENT_PATH"
			)
		})
		.collect();

	let mut combined = ImportedTarget::default();
	for module in &modules {
		let module_name = module.split(['>', '<', '=']).next().unwrap_or(module).trim().to_string();
		let package = interpreter
			.env
			.packages
			.get(&module_name)
			.and_then(|package: &Package| package.module.clone());
		let Some(found) = package else {
			if required {
				return Err(missing_package(&module_name, "packages"));
			}
			interpreter.vars.set(&format!("{prefix}_FOUND"), "");
			return Ok(());
		};
		combined.include_dirs.extend(found.include_dirs);
		combined.definitions.extend(found.definitions);
		combined.options.extend(found.options);
		combined.link_items.extend(found.link_items);
	}

	interpreter.vars.set(&format!("{prefix}_FOUND"), "1");
	if imported_target {
		define_imported(interpreter, &format!("PkgConfig::{prefix}"), &combined, invocation)?;
	}
	Ok(())
}

fn define_threads(interpreter: &mut Interpreter) -> Result<()> {
	interpreter.vars.set("Threads_FOUND", "1");
	interpreter.vars.set("CMAKE_THREAD_LIBS_INIT", "-pthread");
	interpreter.vars.set("CMAKE_USE_PTHREADS_INIT", "1");
	if interpreter.project.has_target("Threads::Threads") {
		return Ok(());
	}
	let mut target = crate::model::Target::new("Threads::Threads", TargetKind::Interface, ".");
	target.imported = true;
	target.interface.link_items.push("-pthread".to_string());
	interpreter.project.add_target(target);
	Ok(())
}

fn define_imported(
	interpreter: &mut Interpreter,
	name: &str,
	imported: &ImportedTarget,
	invocation: &Invocation,
) -> Result<()> {
	if interpreter.project.has_target(name) {
		return Ok(());
	}
	let mut target = crate::model::Target::new(name, TargetKind::Interface, ".");
	target.imported = true;
	target.defined_at = Some(invocation.command.span.clone());
	target.interface.include_dirs = imported
		.include_dirs
		.iter()
		.map(|path| IncludeDir {
			path: path.clone(),
			system: true,
		})
		.collect();
	target.interface.definitions = imported.definitions.clone();
	target.interface.options = imported.options.clone();
	target.interface.link_items = imported.link_items.clone();
	interpreter.project.add_target(target);
	Ok(())
}

fn missing_package(name: &str, table: &str) -> CmakeError {
	CmakeError::fatal(format!("required package `{name}` is not available")).with_help(format!(
		"declare it in FORGE_ROOT, for example [frontend.cmake.{table}.{name}] with link_items and include_dirs"
	))
}

fn find_program(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(2)?;

	let variable = invocation.args[0].clone();
	let required = invocation.args.iter().any(|word| word == "REQUIRED");
	let mut names: Vec<String> = Vec::new();
	let mut mode = "NAMES";

	for word in &invocation.args[1..] {
		if is_program_option(word) {
			mode = word.as_str();
			continue;
		}

		if mode == "NAMES" {
			names.push(word.clone());
		}
	}

	if names.is_empty() {
		names.push(invocation.args[1].clone());
	}

	let already_found = interpreter
		.vars
		.get(&variable)
		.is_some_and(|value| !value.ends_with("-NOTFOUND"));
	if already_found {
		return Ok(());
	}

	let found = names.iter().find_map(|name| interpreter.env.programs.get(name).cloned());

	match found {
		Some(path) => interpreter.vars.cache_set(&variable, path),
		None if required => return Err(missing_program(&names[0])),
		None => interpreter.vars.cache_set(&variable, format!("{variable}-NOTFOUND")),
	}

	Ok(())
}

fn is_program_option(word: &str) -> bool {
	matches!(
		word,
		"NAMES"
			| "HINTS"
			| "PATHS"
			| "PATH_SUFFIXES"
			| "DOC"
			| "NAMES_PER_DIR"
			| "REQUIRED"
			| "NO_DEFAULT_PATH"
			| "NO_CMAKE_PATH"
			| "NO_SYSTEM_ENVIRONMENT_PATH"
			| "QUIET"
	)
}

fn missing_program(name: &str) -> CmakeError {
	let message = format!("program `{name}` is not declared");
	let help = format!("declare it with [frontend.cmake.programs] {name} = \"/path/to/{name}\"");
	CmakeError::evaluation(message).with_help(help)
}
