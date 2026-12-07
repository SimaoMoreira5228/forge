use crate::ast::{Command, IfClause, Statement};
use crate::condition;
use crate::error::{CmakeError, Result};
use crate::expand::split_list;

use super::{Flow, Interpreter};

const MAX_LOOP_ITERATIONS: usize = 1_000_000;

impl Interpreter<'_> {
	pub(super) fn exec_if(&mut self, clauses: &[IfClause], otherwise: Option<&[Statement]>) -> Result<Flow> {
		for clause in clauses {
			let operands = self.expand_command(&clause.condition)?;
			let matched = condition::evaluate(&operands, self).map_err(|error| error.at(&clause.condition.span))?;
			if matched {
				return self.exec_statements(&clause.body);
			}
		}
		match otherwise {
			Some(body) => self.exec_statements(body),
			None => Ok(Flow::Normal),
		}
	}

	pub(super) fn exec_while(&mut self, header: &Command, body: &[Statement]) -> Result<Flow> {
		for _ in 0..MAX_LOOP_ITERATIONS {
			let operands = self.expand_command(header)?;
			let proceed = condition::evaluate(&operands, self).map_err(|error| error.at(&header.span))?;
			if !proceed {
				return Ok(Flow::Normal);
			}
			match self.exec_statements(body)? {
				Flow::Break => return Ok(Flow::Normal),
				Flow::Return => return Ok(Flow::Return),
				Flow::Normal | Flow::Continue => {}
			}
		}
		Err(CmakeError::evaluation("while loop exceeded the iteration limit").at(&header.span))
	}

	pub(super) fn exec_foreach(&mut self, header: &Command, body: &[Statement]) -> Result<Flow> {
		let operands = self.expand_command(header)?;
		let words: Vec<String> = operands.into_iter().map(|operand| operand.text).collect();
		let Some((variable, rest)) = words.split_first() else {
			return Err(CmakeError::evaluation("foreach requires a loop variable").at(&header.span));
		};

		let iterations = self.foreach_items(variable, rest).map_err(|error| error.at(&header.span))?;
		for iteration in iterations {
			for (name, value) in iteration {
				self.vars.set(&name, value);
			}
			match self.exec_statements(body)? {
				Flow::Break => break,
				Flow::Return => return Ok(Flow::Return),
				Flow::Normal | Flow::Continue => {}
			}
		}
		Ok(Flow::Normal)
	}

	fn foreach_items(&self, variable: &str, rest: &[String]) -> Result<Vec<Vec<(String, String)>>> {
		let single = |items: Vec<String>| -> Vec<Vec<(String, String)>> {
			items.into_iter().map(|item| vec![(variable.to_string(), item)]).collect()
		};

		match rest.first().map(String::as_str) {
			Some("RANGE") => Ok(single(range_items(&rest[1..])?)),
			Some("IN") => self.foreach_in(variable, &rest[1..]),
			_ => Ok(single(rest.to_vec())),
		}
	}

	fn foreach_in(&self, variable: &str, rest: &[String]) -> Result<Vec<Vec<(String, String)>>> {
		let mut mode = "";
		let mut items: Vec<String> = Vec::new();
		let mut lists: Vec<Vec<String>> = Vec::new();

		for word in rest {
			match word.as_str() {
				"ITEMS" | "LISTS" | "ZIP_LISTS" => mode = word.as_str(),
				other => match mode {
					"ITEMS" => items.push(other.to_string()),
					"LISTS" => {
						let value = self.vars.get(other).unwrap_or_default();
						items.extend(split_list(value));
					}
					"ZIP_LISTS" => lists.push(split_list(self.vars.get(other).unwrap_or_default())),
					_ => return Err(CmakeError::evaluation("foreach(IN) expects ITEMS, LISTS or ZIP_LISTS")),
				},
			}
		}

		if mode != "ZIP_LISTS" {
			return Ok(items.into_iter().map(|item| vec![(variable.to_string(), item)]).collect());
		}

		let length = lists.iter().map(Vec::len).max().unwrap_or(0);
		let mut rows = Vec::new();
		for index in 0..length {
			let mut row = Vec::new();
			for (position, list) in lists.iter().enumerate() {
				let value = list.get(index).cloned().unwrap_or_default();
				row.push((format!("{variable}_{position}"), value));
			}
			rows.push(row);
		}
		Ok(rows)
	}

	pub(super) fn exec_block(&mut self, header: &Command, body: &[Statement]) -> Result<Flow> {
		let operands = self.expand_command(header)?;
		let words: Vec<String> = operands.into_iter().map(|operand| operand.text).collect();
		let mut propagate = Vec::new();
		let mut collecting = false;
		for word in &words {
			match word.as_str() {
				"PROPAGATE" => collecting = true,
				"SCOPE_FOR" | "VARIABLES" | "POLICIES" => collecting = false,
				name if collecting => propagate.push(name.to_string()),
				_ => {}
			}
		}

		self.vars.push_frame();
		let flow = self.exec_statements(body);
		let values: Vec<(String, Option<String>)> = propagate
			.iter()
			.map(|name| (name.clone(), self.vars.get(name).map(str::to_string)))
			.collect();
		self.vars.pop_frame();

		for (name, value) in values {
			match value {
				Some(value) => self.vars.set(&name, value),
				None => self.vars.unset(&name),
			}
		}
		flow
	}
}

fn range_items(arguments: &[String]) -> Result<Vec<String>> {
	let numbers: Vec<i64> = arguments
		.iter()
		.map(|text| {
			text.parse::<i64>()
				.map_err(|_| CmakeError::evaluation(format!("foreach(RANGE) expects integers, found `{text}`")))
		})
		.collect::<Result<_>>()?;

	let (start, stop, step) = match numbers.as_slice() {
		[stop] => (0, *stop, 1),
		[start, stop] => (*start, *stop, 1),
		[start, stop, step] => (*start, *stop, *step),
		_ => return Err(CmakeError::evaluation("foreach(RANGE) takes one to three numbers")),
	};
	if step <= 0 {
		return Err(CmakeError::evaluation("foreach(RANGE) step must be positive"));
	}

	let mut items = Vec::new();
	let mut current = start;
	while current <= stop {
		items.push(current.to_string());
		current += step;
	}
	Ok(items)
}
