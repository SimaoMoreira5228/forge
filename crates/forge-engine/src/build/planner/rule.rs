use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use forge_core::{ActionSpec, ComponentId, OutputDeclaration, OutputKind};
use forge_diagnostics::{ForgeDiagnostic, codes};

use super::{Planner, tool_id};

impl<'a> Planner<'a> {
	pub(super) fn plan_rule(&mut self, id: ComponentId) -> Result<(), ForgeDiagnostic> {
		let label = self.ctx.graph.component(id).label.to_string();
		let decl = self.decl_for(id)?.clone();
		if decl.command.as_deref().is_none_or(str::is_empty) {
			return Err(ForgeDiagnostic::error(
				codes::script::WRONG_TYPE,
				format!("rule `{label}` has no command"),
			));
		}

		let command = decl.command.expect("checked above");
		let toolchain = decl.compiler.as_deref().and_then(|name| self.ctx.toolchains.get(name));
		let toolchain_id = toolchain.map(tool_id);
		let artifacts: BTreeMap<String, String> = self.collect_products(id).into_iter().collect();
		let mut execution_deps: Vec<PathBuf> = Vec::new();
		for name in &decl.artifacts {
			let path = artifacts.get(name).ok_or_else(|| missing_artifact(&label, name))?;
			execution_deps.push(PathBuf::from(path));
		}

		let mut resolve = |text: &str| -> Result<String, ForgeDiagnostic> {
			let substituted = crate::build::artifacts::substitute(text, &artifacts).map_err(|message| {
				ForgeDiagnostic::error(codes::script::WRONG_TYPE, format!("rule `{label}`: {message}"))
			})?;

			for name in &substituted.used {
				execution_deps.push(PathBuf::from(&artifacts[name]));
			}

			Ok(substituted.text)
		};

		let substituted_command = resolve(&command)?;
		let command = if Path::new(&substituted_command)
			.parent()
			.is_some_and(|parent| !parent.as_os_str().is_empty())
		{
			substituted_command
		} else {
			crate::toolchain::resolve_tool_reference(self.ctx.toolchains, &substituted_command)?
		};

		let mut args = Vec::with_capacity(decl.args.len());
		for arg in &decl.args {
			args.push(resolve(arg)?);
		}

		let mut writes = BTreeMap::new();
		for (path, content) in &decl.writes {
			writes.insert(resolve(path)?, resolve(content)?);
		}

		execution_deps.sort();
		execution_deps.dedup();
		let worker = match &decl.worker {
			Some(variant) => Some(self.worker_binding(&label, variant, toolchain)?),
			None => None,
		};
		let outputs = match &decl.output_dir {
			Some(dir) => vec![OutputDeclaration {
				path: PathBuf::from(dir),
				kind: OutputKind::Directory,
			}],
			None => decl
				.outputs
				.iter()
				.map(|(path, is_dir)| OutputDeclaration {
					path: path.clone(),
					kind: if *is_dir { OutputKind::Directory } else { OutputKind::File },
				})
				.collect(),
		};
		self.emit(ActionSpec {
			name: format!("rule {label}"),
			component: label,
			configuration: self.ctx.graph.component(id).configuration,
			command,
			args,
			inputs: decl.resolved_inputs.clone(),
			execution_deps,
			staged_inputs: Vec::new(),
			depfile: None,
			outputs,
			workdir: None,
			is_test: decl.run_as_test,
			stdout: None,
			compile_command: None,
			environment_files: Vec::new(),
			argument_files: Vec::new(),
			env: decl.env.clone(),
			toolchain_ids: Vec::new(),
			toolchain_id,
			worker,
			writes,
		});
		Ok(())
	}
}

fn missing_artifact(label: &str, name: &str) -> ForgeDiagnostic {
	ForgeDiagnostic::error(
		codes::script::WRONG_TYPE,
		format!("rule `{label}`: `{name}` is not a dependency that produces an artifact"),
	)
}
