mod callable;
pub mod commands;
mod flow;
mod host;
mod modules;
pub(crate) mod targets;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use crate::ast::{Command, SourceFile, Statement};
use crate::condition::Operand;
use crate::environment::Environment;
use crate::error::{CmakeError, Result, Span};
use crate::expand::{self, Lookup};
use crate::model::{IgnoredCommand, IncludeDir, Project};
use crate::paths;
use crate::variables::Variables;

use callable::Callable;
use commands::{Handler, Invocation};

const MAX_CALL_DEPTH: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
	Normal,
	Break,
	Continue,
	Return,
}

#[derive(Debug, Clone, Default)]
pub struct DirectoryState {
	pub include_dirs: Vec<IncludeDir>,
	pub definitions: Vec<String>,
	pub options: Vec<String>,
	pub link_options: Vec<String>,
	pub link_items: Vec<String>,
	pub exclude_from_all: bool,
}

#[derive(Debug, Clone, Default)]
pub struct DeclaredContent {
	pub source_subdir: Option<String>,
	pub url: Option<String>,
	pub sha256: Option<String>,
	pub populated: bool,
}

#[derive(Debug, Clone)]
pub struct Directory {
	pub source: String,
	pub binary: String,
	pub state: DirectoryState,
}

pub struct Interpreter<'a> {
	pub(crate) env: &'a Environment,
	pub(crate) vars: Variables,
	pub(crate) project: Project,
	pub(crate) callables: HashMap<String, Callable>,
	pub(crate) directories: Vec<Directory>,
	pub(crate) included_once: HashSet<String>,
	pub(crate) global_properties: HashMap<String, String>,
	pub(crate) declared_content: HashMap<String, DeclaredContent>,
	pub(crate) check_states: Vec<Vec<(String, Option<String>)>>,
	pending_flow: Option<Flow>,
	handlers: HashMap<&'static str, Handler>,
	depth: usize,
}

struct VariableLookup<'v>(&'v Variables);

impl Lookup for VariableLookup<'_> {
	fn variable(&self, name: &str) -> Option<String> {
		self.0.get(name).map(str::to_string)
	}

	fn environment(&self, _name: &str) -> Option<String> {
		None
	}

	fn cache(&self, name: &str) -> Option<String> {
		self.0.cache_get(name).map(str::to_string)
	}
}

pub fn evaluate(env: &Environment) -> Result<Project> {
	let mut interpreter = Interpreter::new(env);
	interpreter.run_root()?;
	Ok(interpreter.project)
}

pub fn run_script(env: &Environment, script: &str) -> Result<()> {
	let mut interpreter = Interpreter::new(env);
	interpreter.run_script_file(script)
}

impl<'a> Interpreter<'a> {
	fn run_script_file(&mut self, script: &str) -> Result<()> {
		for (name, value) in &self.env.cache {
			self.vars.cache_set(name, value.clone());
		}
		self.define_platform_variables();
		self.enter_directory(".", ".");
		self.run_file(script).map(|_| ())
	}

	pub fn new(env: &'a Environment) -> Self {
		let mut handlers = HashMap::new();
		commands::register_all(&mut handlers);
		Self {
			env,
			vars: Variables::new(),
			project: Project::default(),
			callables: HashMap::new(),
			directories: Vec::new(),
			included_once: HashSet::new(),
			global_properties: HashMap::new(),
			declared_content: HashMap::new(),
			check_states: Vec::new(),
			pending_flow: None,
			handlers,
			depth: 0,
		}
	}

	fn run_root(&mut self) -> Result<()> {
		for (name, value) in &self.env.cache {
			self.vars.cache_set(name, value.clone());
		}
		self.define_platform_variables();

		let source = self.env.source_dir.clone();
		let binary = self.env.binary_dir.clone();
		self.enter_directory(&source, &binary);
		self.vars.set("CMAKE_SOURCE_DIR", self.absolute(&source));
		self.vars.set("CMAKE_BINARY_DIR", self.absolute(&binary));

		let entry = paths::join(&source, "CMakeLists.txt");
		let flow = self.run_file(&entry)?;
		debug_assert!(matches!(flow, Flow::Normal | Flow::Return));
		Ok(())
	}

	pub(crate) fn enter_directory(&mut self, source: &str, binary: &str) {
		let state = self
			.directories
			.last()
			.map(|directory| directory.state.clone())
			.unwrap_or_default();
		self.directories.push(Directory {
			source: source.to_string(),
			binary: binary.to_string(),
			state,
		});
		self.vars.set("CMAKE_CURRENT_SOURCE_DIR", self.absolute(source));
		self.vars.set("CMAKE_CURRENT_BINARY_DIR", self.absolute(binary));
	}

	pub(crate) fn include_directory(&mut self, source: &str, binary: &str) -> Result<()> {
		self.include_directory_with(source, binary, false)
	}

	pub(crate) fn include_directory_with(&mut self, source: &str, binary: &str, exclude: bool) -> Result<()> {
		let entry = paths::join(source, "CMakeLists.txt");
		self.vars.push_frame();
		self.enter_directory(source, binary);
		if exclude {
			self.directory_mut().state.exclude_from_all = true;
		}
		let result = self.run_file(&entry);
		self.vars.pop_frame();
		self.leave_directory();
		result.map(|_| ())
	}

	pub(crate) fn leave_directory(&mut self) {
		self.directories.pop();
	}

	pub(crate) fn directory(&self) -> &Directory {
		self.directories.last().expect("a directory is always active")
	}

	pub(crate) fn directory_mut(&mut self) -> &mut Directory {
		self.directories.last_mut().expect("a directory is always active")
	}

	pub(crate) fn current_source_dir(&self) -> String {
		self.directory().source.clone()
	}

	pub(crate) fn root(&self) -> String {
		self.env.root.to_string_lossy().into_owned()
	}

	pub(crate) fn absolute(&self, path: &str) -> String {
		if paths::is_absolute(path) {
			return paths::normalize(path);
		}
		paths::join(&self.root(), path)
	}

	pub(crate) fn to_workspace(&self, path: &str) -> String {
		paths::strip_root(path, &self.root())
	}

	pub(crate) fn resolve_source_path(&self, path: &str) -> String {
		if paths::is_absolute(path) {
			return self.to_workspace(path);
		}
		paths::join(&self.directory().source, path)
	}

	pub(crate) fn read_workspace_file(&self, path: &str) -> std::io::Result<String> {
		std::fs::read_to_string(self.env.root.join(path))
	}

	pub(crate) fn workspace_path(&self, path: &str) -> PathBuf {
		if paths::is_absolute(path) {
			return PathBuf::from(path);
		}
		self.env.root.join(path)
	}

	pub(crate) fn run_file(&mut self, path: &str) -> Result<Flow> {
		let text = self
			.read_workspace_file(path)
			.map_err(|error| CmakeError::evaluation(format!("cannot read `{path}`: {error}")))?;
		let location = PathBuf::from(path);
		let file = crate::parser::parse(&text, &Arc::new(location.clone()))
			.map_err(|error| error.with_source_text(&location, &text))?;
		self.run_parsed_file(&file).map_err(|error| {
			error
				.with_source_text(&location, &text)
				.with_source_from(|path| self.read_workspace_file(&path.to_string_lossy()).ok())
		})
	}

	pub(crate) fn run_parsed_file(&mut self, file: &SourceFile) -> Result<Flow> {
		let path = file.path.to_string_lossy().to_string();
		let previous_file = self.vars.get("CMAKE_CURRENT_LIST_FILE").map(str::to_string);
		let previous_dir = self.vars.get("CMAKE_CURRENT_LIST_DIR").map(str::to_string);
		self.vars.set("CMAKE_CURRENT_LIST_FILE", self.absolute(&path));
		self.vars.set("CMAKE_CURRENT_LIST_DIR", self.absolute(&paths::parent(&path)));

		let flow = self.exec_statements(&file.statements);

		restore(&mut self.vars, "CMAKE_CURRENT_LIST_FILE", previous_file);
		restore(&mut self.vars, "CMAKE_CURRENT_LIST_DIR", previous_dir);
		flow
	}

	pub(crate) fn exec_statements(&mut self, statements: &[Statement]) -> Result<Flow> {
		for statement in statements {
			let flow = self.exec_statement(statement)?;
			if flow != Flow::Normal {
				return Ok(flow);
			}
		}
		Ok(Flow::Normal)
	}

	fn exec_statement(&mut self, statement: &Statement) -> Result<Flow> {
		match statement {
			Statement::Command(command) => self.run_command(command),
			Statement::If { clauses, otherwise } => self.exec_if(clauses, otherwise.as_deref()),
			Statement::Foreach { header, body } => self.exec_foreach(header, body),
			Statement::While { header, body } => self.exec_while(header, body),
			Statement::Block { header, body } => self.exec_block(header, body),
			Statement::Function(definition) => self.define_callable(definition, false),
			Statement::Macro(definition) => self.define_callable(definition, true),
		}
	}

	pub(crate) fn expand_command(&self, command: &Command) -> Result<Vec<Operand>> {
		let lookup = VariableLookup(&self.vars);
		let mut operands = Vec::new();
		for argument in &command.arguments {
			let quoted = !matches!(argument.kind, crate::ast::ArgumentKind::Unquoted);
			for text in expand::expand_argument(argument, &lookup)? {
				operands.push(Operand { text, quoted });
			}
		}
		Ok(operands)
	}

	fn run_command(&mut self, command: &Command) -> Result<Flow> {
		match command.key.as_str() {
			"break" => return Ok(Flow::Break),
			"continue" => return Ok(Flow::Continue),
			"return" => return Ok(Flow::Return),
			_ => {}
		}

		let operands = self.expand_command(command)?;
		let args: Vec<String> = operands.iter().map(|operand| operand.text.clone()).collect();

		if let Some(callable) = self.callables.get(&command.key).cloned() {
			return self.invoke(&callable, command, args);
		}

		let Some(handler) = self.handlers.get(command.key.as_str()).copied() else {
			return Err(unsupported_command(command));
		};

		let invocation = Invocation { command, args, operands };
		handler(self, &invocation).map_err(|error| error.at(&command.span))?;
		Ok(self.pending_flow.take().unwrap_or(Flow::Normal))
	}

	pub(crate) fn guard_depth(&mut self, span: &Span) -> Result<()> {
		if self.depth >= MAX_CALL_DEPTH {
			return Err(CmakeError::evaluation("call depth limit exceeded; is a function recursing forever?").at(span));
		}
		Ok(())
	}

	pub(crate) fn request_flow(&mut self, flow: Flow) {
		self.pending_flow = Some(flow);
	}

	pub(crate) fn note_ignored(&mut self, invocation: &Invocation) {
		self.project.ignored.push(IgnoredCommand {
			name: invocation.command.name.clone(),
			span: invocation.command.span.clone(),
		});
	}

	pub(crate) fn enter(&mut self) {
		self.depth += 1;
	}

	pub(crate) fn leave(&mut self) {
		self.depth -= 1;
	}

	pub(crate) fn command_exists(&self, name: &str) -> bool {
		let key = name.to_ascii_lowercase();
		self.callables.contains_key(&key) || self.handlers.contains_key(key.as_str())
	}
}

fn restore(vars: &mut Variables, name: &str, previous: Option<String>) {
	match previous {
		Some(value) => vars.set(name, value),
		None => vars.unset(name),
	}
}

fn unsupported_command(command: &Command) -> CmakeError {
	CmakeError::unsupported(format!("CMake command `{}` is not supported", command.name))
		.with_help("forge's CMake frontend implements a subset of CMake; this command has no equivalent yet")
		.at(&command.span)
}
