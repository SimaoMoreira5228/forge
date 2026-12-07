use std::rc::Rc;

use crate::ast::{Command, Definition, Statement};
use crate::error::{CmakeError, Result};
use crate::expand::join_list;

use super::{Flow, Interpreter};

#[derive(Debug, Clone)]
pub(crate) struct Callable {
	pub macro_style: bool,
	pub parameters: Vec<String>,
	pub body: Rc<Vec<Statement>>,
}

impl Interpreter<'_> {
	pub(super) fn define_callable(&mut self, definition: &Definition, macro_style: bool) -> Result<Flow> {
		let operands = self.expand_command(&definition.header)?;
		let mut words = operands.into_iter().map(|operand| operand.text);
		let Some(name) = words.next() else {
			return Err(CmakeError::evaluation("function and macro definitions need a name").at(&definition.header.span));
		};

		self.callables.insert(
			name.to_ascii_lowercase(),
			Callable {
				macro_style,
				parameters: words.collect(),
				body: definition.body.clone(),
			},
		);
		Ok(Flow::Normal)
	}

	pub(super) fn invoke(&mut self, callable: &Callable, command: &Command, args: Vec<String>) -> Result<Flow> {
		self.guard_depth(&command.span)?;

		let bindings = argument_bindings(callable, &args);
		self.enter();
		let result = if callable.macro_style {
			self.invoke_macro(callable, bindings)
		} else {
			self.invoke_function(callable, bindings)
		};
		self.leave();

		match result? {
			Flow::Return | Flow::Break | Flow::Continue | Flow::Normal => Ok(Flow::Normal),
		}
	}

	fn invoke_function(&mut self, callable: &Callable, bindings: Vec<(String, String)>) -> Result<Flow> {
		self.vars.push_frame();
		for (name, value) in bindings {
			self.vars.set(&name, value);
		}
		let flow = self.exec_statements(&callable.body);
		self.vars.pop_frame();
		flow
	}

	fn invoke_macro(&mut self, callable: &Callable, bindings: Vec<(String, String)>) -> Result<Flow> {
		let saved: Vec<(String, Option<String>)> = bindings
			.iter()
			.map(|(name, _)| (name.clone(), self.vars.get(name).map(str::to_string)))
			.collect();
		for (name, value) in bindings {
			self.vars.set(&name, value);
		}

		let flow = self.exec_statements(&callable.body);

		for (name, previous) in saved {
			match previous {
				Some(value) => self.vars.set(&name, value),
				None => self.vars.unset(&name),
			}
		}
		flow
	}
}

fn argument_bindings(callable: &Callable, args: &[String]) -> Vec<(String, String)> {
	let mut bindings = vec![
		("ARGC".to_string(), args.len().to_string()),
		("ARGV".to_string(), join_list(args)),
	];

	for (index, value) in args.iter().enumerate() {
		bindings.push((format!("ARGV{index}"), value.clone()));
	}

	for (index, name) in callable.parameters.iter().enumerate() {
		bindings.push((name.clone(), args.get(index).cloned().unwrap_or_default()));
	}

	let extra = args.get(callable.parameters.len()..).unwrap_or_default();
	bindings.push(("ARGN".to_string(), join_list(extra)));
	bindings
}
