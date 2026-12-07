use std::path::PathBuf;

use forge_diagnostics::{ForgeDiagnostic, codes};

use super::{SourceExpr, TargetDecl, TargetKind};

fn unknown_key(key: &str, kind: TargetKind, suggestion: Option<&str>) -> ForgeDiagnostic {
	let d = ForgeDiagnostic::error(
		codes::script::UNKNOWN_KEY,
		format!("unknown key `{key}` in {} declaration", kind.table_name()),
	);
	match suggestion {
		Some(s) => d.with_help(format!("did you mean `{s}`?")),
		None => d,
	}
}

pub struct FieldsBuilder {
	decl: TargetDecl,
}

impl FieldsBuilder {
	pub fn new(kind: TargetKind, name: impl Into<String>) -> Result<Self, ForgeDiagnostic> {
		Ok(Self {
			decl: TargetDecl::new(kind, name),
		})
	}

	pub(crate) fn check(&self, key: &str) -> Result<(), ForgeDiagnostic> {
		if self.decl.kind.allowed_keys().contains(&key) {
			return Ok(());
		}
		let suggestion = forge_diagnostics::suggest::closest(key, self.decl.kind.allowed_keys().iter().copied());
		Err(unknown_key(key, self.decl.kind, suggestion))
	}

	pub fn string_list(&mut self, key: &str, values: Vec<String>) -> Result<(), ForgeDiagnostic> {
		self.check(key)?;
		if !values.is_empty() || !self.decl.fields_set.contains(key) {
			self.decl.fields_set.insert(key.to_string());
		}
		let decl = &mut self.decl;
		match key {
			"srcs" => decl.sources.extend(values.into_iter().map(to_source_expr)),
			"hdrs" => decl.headers.extend(values.into_iter().map(to_source_expr)),
			"inputs" => decl.inputs.extend(values.into_iter().map(to_source_expr)),
			"deps" => decl.deps.extend(values.into_iter().map(|label| forge_core::DependencyDecl {
				label,
				edge: forge_core::DependencyEdge::Hard,
			})),
			"includes" => decl.includes.extend(values),
			"defines" => decl.defines.extend(values),
			"flags" => decl.flags.extend(values),
			"compatible_with" => decl.compatible_with.extend(values),
			"system_libs" => decl.system_libs.extend(values),
			"link_flags" => decl.link_flags.extend(values),
			"artifacts" => decl.artifacts.extend(values),
			"args" | "data" => {
				if key == "args" {
					decl.args.extend(values)
				} else {
					decl.data.extend(values.iter().map(PathBuf::from))
				}
			}
			_ => unreachable!("string_list on non-list key"),
		}
		Ok(())
	}

	pub fn source_flags(&mut self, source: String, flags: Vec<String>) -> Result<(), ForgeDiagnostic> {
		self.check("source_flags")?;
		self.decl.fields_set.insert("source_flags".into());
		self.decl.source_flags.entry(source).or_default().extend(flags);
		Ok(())
	}

	pub fn boolean(&mut self, key: &str, value: bool) -> Result<(), ForgeDiagnostic> {
		self.check(key)?;
		self.decl.fields_set.insert(key.to_string());
		match key {
			"test" => self.decl.run_as_test = value,
			_ => unreachable!("boolean on unexpected key"),
		}
		Ok(())
	}

	pub fn output(&mut self, path: String, is_directory: bool) -> Result<(), ForgeDiagnostic> {
		self.check("outputs")?;
		self.decl.fields_set.insert("outputs".into());
		self.decl.outputs.push((PathBuf::from(path), is_directory));
		Ok(())
	}

	pub fn write(&mut self, path: String, content: String) -> Result<(), ForgeDiagnostic> {
		self.check("writes")?;
		self.decl.fields_set.insert("writes".into());
		self.decl.writes.insert(path, content);
		Ok(())
	}

	pub fn dependency(&mut self, label: String, edge: forge_core::DependencyEdge) -> Result<(), ForgeDiagnostic> {
		self.check("deps")?;
		self.decl.fields_set.insert("deps".into());
		self.decl.deps.push(forge_core::DependencyDecl { label, edge });
		Ok(())
	}

	pub fn string(&mut self, key: &str, value: String) -> Result<(), ForgeDiagnostic> {
		self.check(key)?;
		self.decl.fields_set.insert(key.to_string());
		let decl = &mut self.decl;
		match key {
			"visibility" => decl.visibility = parse_visibility(&value)?,
			"compiler" => decl.compiler = Some(value),
			"standard" => decl.standard = Some(value),
			"linker" => decl.linker = Some(value),
			"command" => decl.command = Some(value),
			"worker" => decl.worker = Some(value),
			"output_dir" => decl.output_dir = Some(value.trim_end_matches('/').to_string()),
			_ => unreachable!("string on unexpected key"),
		}
		Ok(())
	}

	pub fn integer(&mut self, _key: &str, value: i64) -> Result<(), ForgeDiagnostic> {
		self.check("timeout_secs")?;
		self.decl.fields_set.insert("timeout_secs".into());
		self.decl.timeout_secs = value.max(1) as u64;
		Ok(())
	}

	pub fn output_entry(&mut self, entry: String) -> Result<(), ForgeDiagnostic> {
		self.decl.fields_set.insert("outputs".into());
		let is_dir = entry.ends_with('/');
		let path = PathBuf::from(entry.trim_end_matches('/'));
		self.decl.outputs.push((path, is_dir));
		Ok(())
	}

	pub fn env_entry(&mut self, k: String, v: String) -> Result<(), ForgeDiagnostic> {
		self.decl.fields_set.insert("env".into());
		self.decl.env.insert(k, v);
		Ok(())
	}

	pub fn metadata(&mut self, metadata: toml::Table) -> Result<(), ForgeDiagnostic> {
		self.check("metadata")?;
		self.decl.fields_set.insert("metadata".into());
		self.decl.metadata = metadata;
		Ok(())
	}

	pub fn visibility_patterns(&mut self, patterns: Vec<String>) -> Result<(), ForgeDiagnostic> {
		self.decl.fields_set.insert("visibility".into());
		self.decl.visibility = forge_core::Visibility::Patterns(patterns);
		Ok(())
	}

	pub fn finish(self) -> Result<TargetDecl, ForgeDiagnostic> {
		match self.decl.kind {
			TargetKind::Rule if self.decl.command.is_none() => Err(ForgeDiagnostic::error(
				codes::script::WRONG_TYPE,
				format!("rule `{}` requires `command`", self.decl.name),
			)),
			_ => Ok(self.decl),
		}
	}
}

fn to_source_expr(v: String) -> SourceExpr {
	if v.contains('*') || v.contains('?') {
		SourceExpr::Glob(v)
	} else {
		SourceExpr::File(PathBuf::from(v))
	}
}

fn parse_visibility(text: &str) -> Result<forge_core::Visibility, ForgeDiagnostic> {
	match text {
		"public" => Ok(forge_core::Visibility::Public),
		"package" | "private" => Ok(forge_core::Visibility::Package),
		other => Err(
			ForgeDiagnostic::error(codes::script::WRONG_TYPE, format!("invalid visibility `{other}`"))
				.with_help("expected \"public\", \"package\", or an array of //pkg patterns"),
		),
	}
}
