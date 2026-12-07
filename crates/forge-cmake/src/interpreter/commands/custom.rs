use std::collections::HashMap;

use crate::error::{CmakeError, Result};
use crate::expand::split_list;
use crate::model::{CustomCommand, GeneratedFile, TargetKind};
use crate::paths;

use super::{Handler, Invocation};
use crate::interpreter::Interpreter;

const COMMAND_KEYWORDS: &[&str] = &[
	"OUTPUT",
	"COMMAND",
	"MAIN_DEPENDENCY",
	"DEPENDS",
	"BYPRODUCTS",
	"WORKING_DIRECTORY",
	"COMMENT",
	"VERBATIM",
	"APPEND",
	"USES_TERMINAL",
	"COMMAND_EXPAND_LISTS",
	"DEPFILE",
	"IMPLICIT_DEPENDS",
	"JOB_POOL",
	"ALL",
	"SOURCES",
	"TARGET",
];

pub fn register(table: &mut HashMap<&'static str, Handler>) {
	table.insert("add_custom_command", add_custom_command);
	table.insert("add_custom_target", add_custom_target);
}

struct Sections<'a> {
	words: &'a [String],
}

impl<'a> Sections<'a> {
	fn values(&self, keyword: &str) -> Vec<&'a [String]> {
		let mut found = Vec::new();
		let mut index = 0;
		while index < self.words.len() {
			if self.words[index] != keyword {
				index += 1;
				continue;
			}
			let start = index + 1;
			let mut end = start;
			while end < self.words.len() && !COMMAND_KEYWORDS.contains(&self.words[end].as_str()) {
				end += 1;
			}
			found.push(&self.words[start..end]);
			index = end;
		}
		found
	}

	fn has(&self, keyword: &str) -> bool {
		self.words.iter().any(|word| word == keyword)
	}
}

fn depends(interpreter: &Interpreter, sections: &Sections) -> Vec<String> {
	sections
		.values("DEPENDS")
		.into_iter()
		.chain(sections.values("MAIN_DEPENDENCY"))
		.flatten()
		.flat_map(|item| split_list(item))
		.map(|item| {
			let is_target = interpreter.project.has_target(&item);
			let is_expression = item.contains("$<");
			if is_target || is_expression || paths::is_absolute(&item) {
				return item;
			}
			interpreter.resolve_source_path(&item)
		})
		.collect()
}

fn add_custom_command(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let sections = Sections { words: &invocation.args };
	if sections.has("TARGET") {
		return Err(
			CmakeError::unsupported("add_custom_command(TARGET ...) hooks into another target's build")
				.with_help("use add_custom_command(OUTPUT ...) so the step has declared outputs"),
		);
	}

	let outputs: Vec<String> = sections
		.values("OUTPUT")
		.into_iter()
		.flatten()
		.map(|path| super::resolve_output(interpreter, path))
		.collect();
	if outputs.is_empty() {
		return Err(CmakeError::evaluation("add_custom_command needs OUTPUT files"));
	}
	for output in &outputs {
		if !paths::normalize(output).starts_with("forge-out/") {
			return Err(
				CmakeError::unsupported(format!("custom command output `{output}` is outside the build directory"))
					.with_help("outputs must live under the CMake binary directory (forge-out/)"),
			);
		}
	}

	let commands = sections.values("COMMAND");
	let [command] = commands.as_slice() else {
		return Err(
			CmakeError::unsupported("add_custom_command with several COMMAND steps is not supported")
				.with_help("declare one command per output"),
		);
	};
	if command.is_empty() {
		return Err(CmakeError::evaluation("add_custom_command has an empty COMMAND"));
	}

	if let Some(directory) = sections.values("WORKING_DIRECTORY").into_iter().flatten().next() {
		return Err(
			CmakeError::unsupported(format!("add_custom_command WORKING_DIRECTORY `{directory}` is not supported"))
				.with_help("commands run from the workspace root; pass absolute-free relative paths instead"),
		);
	}

	let depends = depends(interpreter, &sections);
	interpreter.project.custom_commands.push(CustomCommand {
		outputs,
		command: command.to_vec(),
		depends,
		defined_at: invocation.command.span.clone(),
	});
	Ok(())
}

fn add_custom_target(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let name = invocation.args[0].clone();
	let sections = Sections {
		words: &invocation.args[1..],
	};
	let all = sections.has("ALL");
	if all && sections.has("COMMAND") {
		return Err(CmakeError::unsupported(format!(
			"add_custom_target(`{name}` ALL) runs its own COMMAND during the build, which is not supported"
		))
		.with_help("attach the command to an add_custom_command(OUTPUT ...) and depend on its output"));
	}

	let depends = depends(interpreter, &sections);
	interpreter.create_target(&name, TargetKind::Interface, &invocation.command.span, !all)?;
	let target = interpreter.require_target(&name)?;
	target.properties.insert("CUSTOM_TARGET".to_string(), "1".to_string());
	target
		.properties
		.insert("CUSTOM_DEPENDS".to_string(), crate::expand::join_list(&depends));
	Ok(())
}

pub fn generate(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	let rest = &invocation.args[1..];
	let mut output = None;
	let mut content = None;
	let mut index = 0;
	while index < rest.len() {
		match rest[index].as_str() {
			"OUTPUT" => {
				output = rest.get(index + 1).cloned();
				index += 2;
			}
			"CONTENT" => {
				content = rest.get(index + 1).cloned();
				index += 2;
			}
			other => {
				return Err(
					CmakeError::unsupported(format!("file(GENERATE) option `{other}` is not supported"))
						.with_help("file(GENERATE) supports OUTPUT and CONTENT"),
				);
			}
		}
	}

	let (Some(output), Some(content)) = (output, content) else {
		return Err(CmakeError::evaluation("file(GENERATE) needs OUTPUT and CONTENT"));
	};
	let output = super::resolve_output(interpreter, &output);
	interpreter.project.generated_files.push(GeneratedFile {
		output,
		content,
		defined_at: invocation.command.span.clone(),
	});
	Ok(())
}
