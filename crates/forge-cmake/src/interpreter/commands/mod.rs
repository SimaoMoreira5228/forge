mod checks;
mod custom;
mod fetch;
mod files;
mod generate;
mod lists;
mod math;
mod packages;
mod project;
mod properties;
mod scripting;
mod strings;
mod targets;
mod variables;

use std::collections::HashMap;

use crate::ast::Command;
use crate::condition::Operand;
use crate::error::{CmakeError, Result};

use super::Interpreter;

pub(super) use custom::generate as generate_file;
pub(super) use generate::{resolve_output, write_generated};

pub type Handler = fn(&mut Interpreter, &Invocation) -> Result<()>;

pub struct Invocation<'c> {
	pub command: &'c Command,
	pub args: Vec<String>,
	pub operands: Vec<Operand>,
}

impl Invocation<'_> {
	pub fn name(&self) -> &str {
		&self.command.name
	}

	pub fn require(&self, count: usize) -> Result<()> {
		if self.args.len() < count {
			return Err(CmakeError::evaluation(format!(
				"`{}` needs at least {count} argument{}",
				self.name(),
				if count == 1 { "" } else { "s" }
			)));
		}
		Ok(())
	}
}

pub fn register_all(table: &mut HashMap<&'static str, Handler>) {
	checks::register(table);
	custom::register(table);
	fetch::register(table);
	files::register(table);
	generate::register(table);
	lists::register(table);
	math::register(table);
	packages::register(table);
	project::register(table);
	scripting::register(table);
	strings::register(table);
	targets::register(table);
	variables::register(table);
}
