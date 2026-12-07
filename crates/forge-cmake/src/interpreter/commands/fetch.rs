use std::collections::HashMap;

use crate::error::{CmakeError, Result};
use crate::paths;

use super::{Handler, Invocation};
use crate::interpreter::{DeclaredContent, Interpreter};

pub fn register(table: &mut HashMap<&'static str, Handler>) {
	table.insert("fetchcontent_declare", declare);
	table.insert("fetchcontent_makeavailable", make_available);
	table.insert("fetchcontent_getproperties", get_properties);
}

fn declare(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let name = invocation.args[0].to_ascii_lowercase();
	if interpreter.declared_content.contains_key(&name) {
		return Ok(());
	}

	let source_subdir = invocation
		.args
		.iter()
		.position(|word| word == "SOURCE_SUBDIR")
		.and_then(|position| invocation.args.get(position + 1))
		.cloned();
	let url = keyword_value(&invocation.args, "URL");
	let sha256 = match keyword_value(&invocation.args, "URL_HASH") {
		Some(hash) => Some(parse_sha256(&hash)?),
		None => None,
	};
	interpreter.declared_content.insert(
		name,
		DeclaredContent {
			source_subdir,
			url,
			sha256,
			populated: false,
		},
	);
	Ok(())
}

fn make_available(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	for original in &invocation.args {
		let name = original.to_ascii_lowercase();
		if interpreter
			.declared_content
			.get(&name)
			.is_some_and(|content| content.populated)
		{
			continue;
		}
		let declared = interpreter.declared_content.get(&name).cloned().ok_or_else(|| {
			CmakeError::evaluation(format!("FetchContent_MakeAvailable(`{original}`) was never declared"))
				.with_help("call FetchContent_Declare for it first")
		})?;

		let source = match interpreter.env.fetch.get(&name) {
			Some(directory) => paths::normalize(directory),
			None => populate_download(interpreter, original, &name, &declared)?,
		};
		let binary = paths::join(&interpreter.env.binary_dir, &format!("_deps/{name}-build"));

		if let Some(content) = interpreter.declared_content.get_mut(&name) {
			content.populated = true;
		}
		let absolute_source = interpreter.absolute(&source);
		let absolute_binary = interpreter.absolute(&binary);
		interpreter.vars.set(&format!("{name}_SOURCE_DIR"), absolute_source);
		interpreter.vars.set(&format!("{name}_BINARY_DIR"), absolute_binary);
		interpreter.vars.set(&format!("{name}_POPULATED"), "TRUE");

		let project_dir = match &declared.source_subdir {
			Some(subdir) => paths::join(&source, subdir),
			None => source,
		};
		if interpreter
			.workspace_path(&paths::join(&project_dir, "CMakeLists.txt"))
			.is_file()
		{
			interpreter.include_directory(&project_dir, &binary)?;
		}
	}
	Ok(())
}

fn keyword_value(arguments: &[String], keyword: &str) -> Option<String> {
	let position = arguments.iter().position(|word| word == keyword)?;
	arguments.get(position + 1).cloned()
}

pub(super) fn parse_sha256(text: &str) -> Result<String> {
	let digest = text.strip_prefix("SHA256=").ok_or_else(|| {
		CmakeError::unsupported(format!("content hash `{text}` is not a SHA256"))
			.with_help("pin downloads with SHA256=<hex digest>; other algorithms are not supported")
	})?;
	if digest.len() != 64 || !digest.chars().all(|ch| ch.is_ascii_hexdigit()) {
		return Err(CmakeError::evaluation(format!("`{digest}` is not a valid SHA256 digest")));
	}
	Ok(digest.to_ascii_lowercase())
}

fn populate_download(
	interpreter: &mut Interpreter,
	original: &str,
	name: &str,
	declared: &DeclaredContent,
) -> Result<String> {
	let (Some(url), Some(sha256)) = (&declared.url, &declared.sha256) else {
		return Err(CmakeError::unsupported(format!("FetchContent `{original}` has no pinned source"))
			.with_help(format!(
				"declare it with URL and URL_HASH SHA256=..., or point it at a workspace directory with [frontend.cmake.fetch] {name} = \"third_party/{name}\""
			)));
	};
	let Some(downloader) = interpreter.env.downloader.clone() else {
		return Err(CmakeError::unsupported(format!("FetchContent `{original}` needs to download `{url}`"))
			.with_help(format!(
				"downloads are unavailable here; point it at a workspace directory with [frontend.cmake.fetch] {name} = \"third_party/{name}\""
			)));
	};

	let destination = paths::join(&interpreter.env.binary_dir, &format!("_deps/{name}-src"));
	let marker = paths::join(&destination, &format!(".forge-source-{sha256}"));
	if interpreter.workspace_path(&marker).is_file() {
		return Ok(destination);
	}

	let archive = downloader.download(url, sha256).map_err(CmakeError::evaluation)?;
	let staging = format!("{destination}.extract");
	let staging_path = interpreter.workspace_path(&staging);
	let destination_path = interpreter.workspace_path(&destination);
	let _ = std::fs::remove_dir_all(&staging_path);
	let _ = std::fs::remove_dir_all(&destination_path);
	std::fs::create_dir_all(&staging_path).map_err(|error| CmakeError::evaluation(error.to_string()))?;
	downloader.extract(&archive, &staging_path).map_err(CmakeError::evaluation)?;

	let root = single_top_level(&staging_path).unwrap_or_else(|| staging_path.clone());
	std::fs::rename(&root, &destination_path).map_err(|error| CmakeError::evaluation(error.to_string()))?;
	let _ = std::fs::remove_dir_all(&staging_path);
	std::fs::write(interpreter.workspace_path(&marker), url).map_err(|error| CmakeError::evaluation(error.to_string()))?;
	Ok(destination)
}

fn single_top_level(directory: &std::path::Path) -> Option<std::path::PathBuf> {
	let mut entries = std::fs::read_dir(directory).ok()?.flatten();
	let first = entries.next()?;
	if entries.next().is_some() || !first.file_type().ok()?.is_dir() {
		return None;
	}
	Some(first.path())
}

fn get_properties(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(1)?;
	let name = invocation.args[0].to_ascii_lowercase();
	let rest = &invocation.args[1..];
	let mut index = 0;
	while index + 1 < rest.len() {
		let variable = rest[index + 1].clone();
		let value = match rest[index].as_str() {
			"SOURCE_DIR" => interpreter.vars.get(&format!("{name}_SOURCE_DIR")).map(str::to_string),
			"BINARY_DIR" => interpreter.vars.get(&format!("{name}_BINARY_DIR")).map(str::to_string),
			"POPULATED" => Some(
				interpreter
					.declared_content
					.get(&name)
					.is_some_and(|content| content.populated)
					.to_string()
					.to_uppercase(),
			),
			other => {
				return Err(CmakeError::unsupported(format!(
					"FetchContent_GetProperties({other}) is not supported"
				)));
			}
		};
		match value {
			Some(text) => interpreter.vars.set(&variable, text),
			None => interpreter.vars.unset(&variable),
		}
		index += 2;
	}
	Ok(())
}
