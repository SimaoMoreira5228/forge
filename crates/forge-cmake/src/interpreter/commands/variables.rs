use std::collections::HashMap;

use crate::error::{CmakeError, Result};
use crate::expand::{join_list, split_list};

use super::{Handler, Invocation};
use crate::interpreter::Interpreter;

pub fn register(table: &mut HashMap<&'static str, Handler>) {
	table.insert("set", set);
	table.insert("unset", unset);
	table.insert("option", option);
	table.insert("mark_as_advanced", ignore_command);
	table.insert("cmake_parse_arguments", parse_arguments);
	table.insert("separate_arguments", separate_arguments);
}

fn ignore_command(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	interpreter.note_ignored(invocation);
	Ok(())
}

fn set(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let name = &invocation.args[0];

	if name.starts_with("ENV{") {
		return Err(CmakeError::unsupported("setting environment variables is not supported")
			.with_help("builds are hermetic; pass configuration through [frontend.cmake] instead"));
	}

	let mut values: Vec<String> = invocation.args[1..].to_vec();
	let parent_scope = values.last().is_some_and(|last| last == "PARENT_SCOPE");
	if parent_scope {
		values.pop();
	}

	if let Some(position) = values.iter().position(|value| value == "CACHE") {
		let force = values.iter().any(|value| value == "FORCE");
		values.truncate(position);
		let joined = join_list(&values);
		if force || interpreter.vars.cache_get(name).is_none() {
			interpreter.vars.cache_set(name, joined);
		}
		return Ok(());
	}

	if invocation.args.len() == 1 {
		match parent_scope {
			true => interpreter.vars.unset_in_parent(name),
			false => interpreter.vars.unset(name),
		}
		return Ok(());
	}

	let joined = join_list(&values);
	match parent_scope {
		true => interpreter.vars.set_in_parent(name, joined),
		false => interpreter.vars.set(name, joined),
	}
	Ok(())
}

fn unset(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let name = &invocation.args[0];
	match invocation.args.get(1).map(String::as_str) {
		Some("CACHE") => interpreter.vars.cache_unset(name),
		Some("PARENT_SCOPE") => interpreter.vars.unset_in_parent(name),
		_ => interpreter.vars.unset(name),
	}
	Ok(())
}

fn option(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let name = &invocation.args[0];
	if interpreter.vars.get(name).is_some() {
		return Ok(());
	}
	let default = invocation.args.get(2).cloned().unwrap_or_else(|| "OFF".to_string());
	interpreter.vars.cache_set(name, default);
	Ok(())
}

fn parse_arguments(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;

	let (prefix, options, singles, multis, arguments) = if invocation.args[0] == "PARSE_ARGV" {
		invocation.require(5)?;
		let start: usize = invocation.args[1]
			.parse()
			.map_err(|_| CmakeError::evaluation("cmake_parse_arguments(PARSE_ARGV) expects a number"))?;
		let count: usize = interpreter.vars.get("ARGC").and_then(|value| value.parse().ok()).unwrap_or(0);
		let collected: Vec<String> = (start..count)
			.map(|index| interpreter.vars.get(&format!("ARGV{index}")).unwrap_or_default().to_string())
			.collect();
		(
			invocation.args[2].clone(),
			split_list(&invocation.args[3]),
			split_list(&invocation.args[4]),
			split_list(invocation.args.get(5).map(String::as_str).unwrap_or_default()),
			collected,
		)
	} else {
		invocation.require(4)?;
		(
			invocation.args[0].clone(),
			split_list(&invocation.args[1]),
			split_list(&invocation.args[2]),
			split_list(&invocation.args[3]),
			invocation.args[4..].to_vec(),
		)
	};

	let mut single_values: Vec<(String, String)> = Vec::new();
	let mut multi_values: Vec<(String, Vec<String>)> = Vec::new();
	let mut present: Vec<String> = Vec::new();
	let mut unparsed: Vec<String> = Vec::new();
	let mut missing: Vec<String> = Vec::new();

	let mut current: Option<(String, bool)> = None;
	for argument in &arguments {
		if options.contains(argument) {
			present.push(argument.clone());
			current = None;
			continue;
		}
		if singles.contains(argument) {
			current = Some((argument.clone(), false));
			continue;
		}
		if multis.contains(argument) {
			multi_values.push((argument.clone(), Vec::new()));
			current = Some((argument.clone(), true));
			continue;
		}
		match &current {
			Some((keyword, false)) => {
				single_values.push((keyword.clone(), argument.clone()));
				current = None;
			}
			Some((keyword, true)) => {
				if let Some(entry) = multi_values.iter_mut().rev().find(|(name, _)| name == keyword) {
					entry.1.push(argument.clone());
				}
			}
			None => unparsed.push(argument.clone()),
		}
	}

	for keyword in &singles {
		if let Some((_, value)) = single_values.iter().find(|(name, _)| name == keyword) {
			interpreter.vars.set(&format!("{prefix}_{keyword}"), value.clone());
		} else {
			interpreter.vars.unset(&format!("{prefix}_{keyword}"));
		}
	}
	for keyword in &multis {
		let values: Vec<String> = multi_values
			.iter()
			.filter(|(name, _)| name == keyword)
			.flat_map(|(_, values)| values.clone())
			.collect();
		if values.is_empty() {
			interpreter.vars.unset(&format!("{prefix}_{keyword}"));
			if multi_values.iter().any(|(name, _)| name == keyword) {
				missing.push(keyword.clone());
			}
		} else {
			interpreter.vars.set(&format!("{prefix}_{keyword}"), join_list(&values));
		}
	}
	for keyword in &options {
		let flag = if present.contains(keyword) { "TRUE" } else { "FALSE" };
		interpreter.vars.set(&format!("{prefix}_{keyword}"), flag);
	}
	interpreter
		.vars
		.set(&format!("{prefix}_UNPARSED_ARGUMENTS"), join_list(&unparsed));
	interpreter
		.vars
		.set(&format!("{prefix}_KEYWORDS_MISSING_VALUES"), join_list(&missing));
	Ok(())
}

fn separate_arguments(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let variable = &invocation.args[0];
	let (mode, text) = match invocation.args.get(1).map(String::as_str) {
		Some(mode @ ("UNIX_COMMAND" | "WINDOWS_COMMAND" | "NATIVE_COMMAND")) => {
			let text = invocation.args.get(2).cloned().unwrap_or_default();
			(mode, text)
		}
		Some(text) => ("", text.to_string()),
		None => ("", interpreter.vars.get(variable).unwrap_or_default().to_string()),
	};

	let words = match mode {
		"UNIX_COMMAND" | "NATIVE_COMMAND" => unix_words(&text)?,
		"WINDOWS_COMMAND" => {
			return Err(CmakeError::unsupported(
				"separate_arguments(WINDOWS_COMMAND) is not supported",
			));
		}
		_ => text.split_whitespace().map(str::to_string).collect(),
	};
	interpreter.vars.set(variable, join_list(&words));
	Ok(())
}

fn unix_words(text: &str) -> Result<Vec<String>> {
	let mut words = Vec::new();
	let mut current = String::new();
	let mut started = false;
	let mut quote: Option<char> = None;
	let mut chars = text.chars();
	while let Some(ch) = chars.next() {
		match (quote, ch) {
			(Some(open), ch) if ch == open => quote = None,
			(Some(_), '\\') => {
				if let Some(next) = chars.next() {
					current.push(next);
				}
			}
			(Some(_), ch) => current.push(ch),
			(None, '\'' | '"') => {
				quote = Some(ch);
				started = true;
			}
			(None, '\\') => {
				started = true;
				if let Some(next) = chars.next() {
					current.push(next);
				}
			}
			(None, ch) if ch.is_whitespace() => {
				if started {
					words.push(std::mem::take(&mut current));
					started = false;
				}
			}
			(None, ch) => {
				started = true;
				current.push(ch);
			}
		}
	}
	if quote.is_some() {
		return Err(CmakeError::evaluation("unterminated quote in separate_arguments"));
	}
	if started {
		words.push(current);
	}
	Ok(words)
}
