use std::collections::{BTreeMap, BTreeSet};

use crate::environment::Environment;
use crate::error::{CmakeError, Result, Span};
use crate::expand::split_list;
use crate::genex::Genex;
use crate::model::{CustomCommand, Project, TestSpec};
use crate::paths;

pub const CMAKE_COMMAND: &str = "cmake";

const ARTIFACT_OPEN: &str = "{artifact:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Runner {
	CmakeScript,
	Program(String),
}

#[derive(Debug, Clone)]
pub struct CustomRule {
	pub name: String,
	pub outputs: Vec<String>,
	pub runner: Runner,
	pub args: Vec<String>,
	pub inputs: Vec<String>,
	pub deps: Vec<String>,
	pub writes: BTreeMap<String, String>,
	pub test: bool,
	pub defined_at: Span,
}

pub fn resolve_custom(project: &Project, env: &Environment) -> Result<Vec<CustomRule>> {
	let resolver = Resolver {
		project,
		genex: Genex {
			env,
			project,
			language: "CXX",
			link_context: false,
			artifacts: true,
		},
		root: {
			let root = paths::normalize(&env.root.to_string_lossy());
			format!("{}/", root.trim_end_matches('/'))
		},
	};
	resolver.resolve()
}

struct Resolver<'a> {
	project: &'a Project,
	genex: Genex<'a>,
	root: String,
}

impl Resolver<'_> {
	fn resolve(&self) -> Result<Vec<CustomRule>> {
		let used = self.used_commands()?;
		let mut rules = Vec::new();
		for (index, command) in self.project.custom_commands.iter().enumerate() {
			if used.contains(&index) {
				rules.push(self.rule(command)?);
			}
		}
		for test in &self.project.tests {
			if test.command.first().is_some_and(|program| program == CMAKE_COMMAND) {
				rules.push(self.test_rule(test)?);
			}
		}
		Ok(rules)
	}

	fn evaluate(&self, text: &str) -> Result<String> {
		Ok(self.genex.evaluate(text)?.replace(&self.root, ""))
	}

	fn evaluate_list(&self, items: &[String]) -> Result<Vec<String>> {
		let mut values = Vec::new();
		for item in items {
			values.extend(split_list(&self.evaluate(item)?));
		}
		Ok(values)
	}

	fn used_commands(&self) -> Result<BTreeSet<usize>> {
		let mut pending: Vec<String> = Vec::new();
		for target in self.project.targets() {
			if !target.properties.contains_key("CUSTOM_TARGET") || target.properties.contains_key("EXCLUDE_FROM_ALL") {
				continue;
			}
			let depends = split_list(
				target
					.properties
					.get("CUSTOM_DEPENDS")
					.map(String::as_str)
					.unwrap_or_default(),
			);
			for item in self.evaluate_list(&depends)? {
				pending.push(paths::normalize(&item));
			}
		}

		let mut used = BTreeSet::new();
		while let Some(output) = pending.pop() {
			let Some(index) = self.producer_of(&output)? else {
				continue;
			};
			if !used.insert(index) {
				continue;
			}
			for item in self.evaluate_list(&self.project.custom_commands[index].depends)? {
				pending.push(paths::normalize(&item));
			}
		}
		Ok(used)
	}

	fn producer_of(&self, output: &str) -> Result<Option<usize>> {
		for (index, command) in self.project.custom_commands.iter().enumerate() {
			for candidate in &command.outputs {
				if paths::normalize(&self.evaluate(candidate)?) == output {
					return Ok(Some(index));
				}
			}
		}
		Ok(None)
	}

	fn rule(&self, command: &CustomCommand) -> Result<CustomRule> {
		let at = |error: CmakeError| error.at(&command.defined_at);
		let outputs = command
			.outputs
			.iter()
			.map(|output| self.evaluate(output).map(|value| paths::normalize(&value)))
			.collect::<Result<Vec<_>>>()
			.map_err(at)?;
		let name = rule_name(&outputs[0]);
		self.build(name, outputs, &command.command, &command.depends, false, &command.defined_at)
	}

	fn test_rule(&self, test: &TestSpec) -> Result<CustomRule> {
		let name = format!("test_{}", rule_name(&test.name).trim_start_matches("custom_"));
		self.build(name, Vec::new(), &test.command, &[], true, &test.defined_at)
	}

	fn build(
		&self,
		name: String,
		outputs: Vec<String>,
		command: &[String],
		depends: &[String],
		test: bool,
		defined_at: &Span,
	) -> Result<CustomRule> {
		let at = |error: CmakeError| error.at(defined_at);
		let words = command
			.iter()
			.map(|word| self.evaluate(word))
			.collect::<Result<Vec<_>>>()
			.map_err(at)?;
		let (first, rest) = words.split_first().expect("custom commands have a program");

		let mut inputs = Vec::new();
		let (runner, args) = if first == CMAKE_COMMAND {
			if rest.iter().any(|word| word == "-E") {
				return Err(at(CmakeError::unsupported("`cmake -E` commands are not supported")
					.with_help("use `cmake -P script.cmake` so the step is a script forge can run")));
			}
			let script = rest
				.iter()
				.position(|word| word == "-P")
				.and_then(|position| rest.get(position + 1))
				.ok_or_else(|| at(CmakeError::unsupported("only `cmake -P <script>` commands are supported")))?;
			inputs.push(paths::normalize(script));
			(Runner::CmakeScript, rest.to_vec())
		} else {
			(Runner::Program(first.clone()), rest.to_vec())
		};

		let mut deps = Vec::new();
		let mut writes = BTreeMap::new();
		for generated in &self.project.generated_files {
			let path = paths::normalize(&self.evaluate(&generated.output).map_err(at)?);
			if args.iter().any(|word| word.contains(&path)) {
				let content = self.evaluate(&generated.content).map_err(at)?;
				collect_artifacts(&content, &mut deps);
				writes.insert(path, content);
			}
		}
		for word in &args {
			collect_artifacts(word, &mut deps);
		}

		for item in self.evaluate_list(depends).map_err(at)? {
			let normalized = paths::normalize(&item);
			if item.contains(ARTIFACT_OPEN) {
				collect_artifacts(&item, &mut deps);
			} else if self.project.has_target(&item) {
				let target = self.project.target(&item).expect("checked above");
				if crate::usage::is_archive_target(target) {
					deps.push(target.name.clone());
				}
			} else if self.producer_of(&normalized).map_err(at)?.is_some() {
				return Err(at(CmakeError::unsupported(format!(
					"custom command depends on `{normalized}`, which another custom command produces"
				))));
			} else if !inputs.contains(&normalized) {
				inputs.push(normalized);
			}
		}

		deps.sort();
		deps.dedup();
		Ok(CustomRule {
			name,
			outputs,
			runner,
			args,
			inputs,
			deps,
			writes,
			test,
			defined_at: defined_at.clone(),
		})
	}
}

pub fn collect_artifacts(text: &str, names: &mut Vec<String>) {
	let mut rest = text;
	while let Some(start) = rest.find(ARTIFACT_OPEN) {
		let after = &rest[start + ARTIFACT_OPEN.len()..];
		let Some(end) = after.find('}') else {
			return;
		};
		names.push(after[..end].to_string());
		rest = &after[end + 1..];
	}
}

fn rule_name(output: &str) -> String {
	let sanitized: String = output
		.chars()
		.map(|character| if character.is_ascii_alphanumeric() { character } else { '_' })
		.collect();
	format!("custom_{sanitized}")
}
