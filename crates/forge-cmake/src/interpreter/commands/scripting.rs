use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};

use super::{Handler, Invocation};
use crate::error::{CmakeError, Result};
use crate::interpreter::Interpreter;

pub fn register(table: &mut HashMap<&'static str, Handler>) {
	table.insert("execute_process", execute_process);
}

pub fn file(interpreter: &mut Interpreter, subcommand: &str, rest: &[String]) -> Result<bool> {
	match subcommand {
		"WRITE" | "APPEND" => {
			let [path, content @ ..] = rest else {
				return Err(CmakeError::evaluation(format!("file({subcommand}) needs a path and content")));
			};
			write(interpreter, path, &content.concat(), subcommand == "APPEND")?;
		}
		"MAKE_DIRECTORY" => {
			for path in rest {
				std::fs::create_dir_all(interpreter.workspace_path(path)).map_err(|error| failed("create", path, error))?;
			}
		}
		"REMOVE" | "REMOVE_RECURSE" => {
			for path in rest {
				remove(&interpreter.workspace_path(path)).map_err(|error| failed("remove", path, error))?;
			}
		}
		"TOUCH" => {
			for path in rest {
				write(interpreter, path, "", true)?;
			}
		}
		"RENAME" => {
			let [from, to] = rest else {
				return Err(CmakeError::evaluation("file(RENAME) needs a source and a destination"));
			};
			std::fs::rename(interpreter.workspace_path(from), interpreter.workspace_path(to))
				.map_err(|error| failed("rename", from, error))?;
		}
		"CREATE_LINK" => create_link(interpreter, rest)?,
		_ => return Ok(false),
	}
	Ok(true)
}

fn failed(action: &str, path: &str, error: std::io::Error) -> CmakeError {
	CmakeError::evaluation(format!("cannot {action} `{path}`: {error}"))
}

fn remove(path: &Path) -> std::io::Result<()> {
	match std::fs::symlink_metadata(path) {
		Ok(metadata) if metadata.is_dir() => std::fs::remove_dir_all(path),
		Ok(_) => std::fs::remove_file(path),
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
		Err(error) => Err(error),
	}
}

fn write(interpreter: &Interpreter, path: &str, content: &str, append: bool) -> Result<()> {
	use std::io::Write;

	let full = interpreter.workspace_path(path);
	if let Some(parent) = full.parent() {
		std::fs::create_dir_all(parent).map_err(|error| failed("create", path, error))?;
	}

	let mut file = std::fs::OpenOptions::new()
		.create(true)
		.write(true)
		.append(append)
		.truncate(!append)
		.open(&full)
		.map_err(|error| failed("open", path, error))?;
	file.write_all(content.as_bytes())
		.map_err(|error| failed("write", path, error))
}

#[cfg(unix)]
fn symbolic_link(source: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
	std::os::unix::fs::symlink(source, target)
}

#[cfg(windows)]
fn symbolic_link(source: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
	if source.is_dir() {
		std::os::windows::fs::symlink_dir(source, target)
	} else {
		std::os::windows::fs::symlink_file(source, target)
	}
}

#[cfg(not(any(unix, windows)))]
fn symbolic_link(source: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
	std::fs::copy(source, target).map(|_| ())
}

fn create_link(interpreter: &mut Interpreter, rest: &[String]) -> Result<()> {
	let [original, link, options @ ..] = rest else {
		return Err(CmakeError::evaluation("file(CREATE_LINK) needs an original and a link"));
	};
	let symbolic = options.iter().any(|word| word == "SYMBOLIC");
	let copy_on_error = options.iter().any(|word| word == "COPY_ON_ERROR");

	let source = interpreter.workspace_path(original);
	let target = interpreter.workspace_path(link);
	let _ = remove(&target);
	let linked = if symbolic {
		symbolic_link(&source, &target)
	} else {
		std::fs::hard_link(&source, &target)
	};
	let result = match linked {
		Err(_) if copy_on_error => std::fs::copy(&source, &target).map(|_| ()),
		other => other,
	};

	let status = match &result {
		Ok(()) => "0".to_string(),
		Err(error) => error.to_string(),
	};
	if let Some(position) = options.iter().position(|word| word == "RESULT")
		&& let Some(variable) = options.get(position + 1)
	{
		interpreter.vars.set(variable, status);
		return Ok(());
	}
	result.map_err(|error| failed("link", link, error))
}

fn execute_process(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	if !interpreter.env.script_mode {
		return Err(CmakeError::unsupported("execute_process runs programs at configure time")
			.with_help("run the program from a custom command or a forge rule instead"));
	}

	let mut commands: Vec<Vec<String>> = Vec::new();
	let mut working_directory = None;
	let mut input_file = None;
	let mut error_is_fatal = false;
	let mut result_variable = None;
	let mut index = 0;
	let words = &invocation.args;
	while index < words.len() {
		match words[index].as_str() {
			"COMMAND" => {
				let mut command = Vec::new();
				index += 1;
				while index < words.len() && !is_option(&words[index]) {
					command.push(words[index].clone());
					index += 1;
				}
				commands.push(command);
				continue;
			}
			"WORKING_DIRECTORY" => {
				working_directory = words.get(index + 1).cloned();
				index += 2;
			}
			"INPUT_FILE" => {
				input_file = words.get(index + 1).cloned();
				index += 2;
			}
			"RESULT_VARIABLE" => {
				result_variable = words.get(index + 1).cloned();
				index += 2;
			}
			"COMMAND_ERROR_IS_FATAL" => {
				error_is_fatal = words.get(index + 1).is_some_and(|value| value == "ANY");
				index += 2;
			}
			"COMMAND_ECHO"
			| "OUTPUT_VARIABLE"
			| "ERROR_VARIABLE"
			| "OUTPUT_FILE"
			| "ERROR_FILE"
			| "TIMEOUT"
			| "ENCODING"
			| "OUTPUT_STRIP_TRAILING_WHITESPACE"
			| "ERROR_STRIP_TRAILING_WHITESPACE" => {
				return Err(CmakeError::unsupported(format!(
					"execute_process option `{}` is not supported",
					words[index]
				)));
			}
			_ => index += 1,
		}
	}

	let [command] = commands.as_slice() else {
		return Err(CmakeError::unsupported(
			"execute_process supports exactly one COMMAND in a pipeline",
		));
	};
	let (program, arguments) = command
		.split_first()
		.ok_or_else(|| CmakeError::evaluation("execute_process has an empty COMMAND"))?;

	let directory = match working_directory {
		Some(directory) => interpreter.workspace_path(&directory),
		None => interpreter.env.root.clone(),
	};
	let mut process = Command::new(locate(program, &interpreter.env.root));
	process
		.args(arguments)
		.current_dir(directory)
		.stdout(Stdio::inherit())
		.stderr(Stdio::inherit());
	if let Some(input) = input_file {
		let file = std::fs::File::open(interpreter.workspace_path(&input)).map_err(|error| failed("open", &input, error))?;
		process.stdin(file);
	}

	let status = process
		.status()
		.map_err(|error| CmakeError::evaluation(format!("cannot run `{program}`: {error}")))?;
	let code = status.code().unwrap_or(-1);
	if let Some(variable) = result_variable {
		interpreter.vars.set(&variable, code.to_string());
	}
	if error_is_fatal && !status.success() {
		return Err(CmakeError::fatal(format!("`{program}` exited with status {code}")));
	}
	Ok(())
}

fn is_option(word: &str) -> bool {
	matches!(
		word,
		"COMMAND"
			| "WORKING_DIRECTORY"
			| "INPUT_FILE"
			| "RESULT_VARIABLE"
			| "COMMAND_ERROR_IS_FATAL"
			| "COMMAND_ECHO"
			| "OUTPUT_VARIABLE"
			| "ERROR_VARIABLE"
			| "OUTPUT_FILE"
			| "ERROR_FILE"
			| "TIMEOUT"
			| "ENCODING"
			| "OUTPUT_STRIP_TRAILING_WHITESPACE"
			| "ERROR_STRIP_TRAILING_WHITESPACE"
	)
}

fn locate(program: &str, root: &Path) -> std::path::PathBuf {
	if program.contains('/') {
		return root.join(program);
	}

	let path = std::env::var("PATH").unwrap_or_default();
	let fallback = "/usr/local/bin:/usr/bin:/bin";
	for directory in path.split(':').chain(fallback.split(':')) {
		let candidate = Path::new(directory).join(program);
		if candidate.is_file() {
			return candidate;
		}
	}
	program.into()
}
