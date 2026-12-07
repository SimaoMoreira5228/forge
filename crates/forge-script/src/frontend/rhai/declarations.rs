use std::cell::RefCell;
use std::rc::Rc;

use forge_diagnostics::ForgeDiagnostic;
use rhai::{Dynamic, EvalAltResult, Map};

use crate::declaration::{FieldsBuilder, TargetDecl, TargetKind};

pub(super) fn register_collectors(
	engine: &mut rhai::Engine,
	decls: &Rc<RefCell<Vec<TargetDecl>>>,
	dependencies: &Rc<RefCell<Vec<forge_core::DependencyRequest>>>,
	requirements: &Rc<RefCell<Vec<forge_core::DependencyRequirement>>>,
	candidates: &Rc<RefCell<Vec<forge_core::PackageCandidate>>>,
) {
	macro_rules! collector {
		($fn_name:literal, $kind:expr) => {
			let sink = Rc::clone(decls);
			engine.register_fn(
				$fn_name,
				move |name: &str, fields: Map| -> Result<(), Box<EvalAltResult>> {
					let decl = build_decl($kind, name, fields).map_err(diag_to_box)?;
					sink.borrow_mut().push(decl);
					Ok(())
				},
			);
		};
	}

	collector!("library", TargetKind::Library);
	collector!("binary", TargetKind::Binary);
	collector!("test", TargetKind::Test);
	collector!("rule", TargetKind::Rule);

	let sink = Rc::clone(dependencies);
	engine.register_fn(
		"dependency",
		move |name: &str, version: &str, source: &str, checksum: &str| -> Result<(), Box<EvalAltResult>> {
			if name.is_empty() || version.is_empty() || source.is_empty() || checksum.is_empty() {
				return Err("dependency requires non-empty name, version, source, and checksum".into());
			}
			sink.borrow_mut()
				.push(forge_core::DependencyRequest::new(name, version, source, checksum));
			Ok(())
		},
	);

	let sink = Rc::clone(dependencies);
	engine.register_fn(
		"dependency",
		move |name: &str,
		      version: &str,
		      source: &str,
		      checksum: &str,
		      deps: rhai::Array|
		      -> Result<(), Box<EvalAltResult>> {
			if name.is_empty() || version.is_empty() || source.is_empty() || checksum.is_empty() {
				return Err("dependency requires non-empty name, version, source, and checksum".into());
			}
			let dependencies = deps
				.into_iter()
				.map(|v| v.into_string().map_err(|_| "dependency deps must be strings".to_string()))
				.collect::<Result<Vec<_>, _>>()?;
			sink.borrow_mut()
				.push(forge_core::DependencyRequest::new(name, version, source, checksum).with_dependencies(dependencies));
			Ok(())
		},
	);

	let sink = Rc::clone(dependencies);
	engine.register_fn(
		"dependency_git",
		move |name: &str, version: &str, url: &str, revision: &str| -> Result<(), Box<EvalAltResult>> {
			if name.is_empty() || version.is_empty() || url.is_empty() || revision.is_empty() {
				return Err("dependency_git requires non-empty name, version, url, and revision".into());
			}
			sink.borrow_mut().push(forge_core::DependencyRequest::new(
				name,
				version,
				format!("git+{url}#{revision}"),
				String::new(),
			));
			Ok(())
		},
	);

	let sink = Rc::clone(dependencies);
	engine.register_fn(
		"dependency_git",
		move |name: &str, version: &str, url: &str, revision: &str, deps: rhai::Array| -> Result<(), Box<EvalAltResult>> {
			if name.is_empty() || version.is_empty() || url.is_empty() || revision.is_empty() {
				return Err("dependency_git requires non-empty name, version, url, and revision".into());
			}
			let dependencies = deps
				.into_iter()
				.map(|v| v.into_string().map_err(|_| "dependency deps must be strings".to_string()))
				.collect::<Result<Vec<_>, _>>()?;
			sink.borrow_mut().push(
				forge_core::DependencyRequest::new(name, version, format!("git+{url}#{revision}"), String::new())
					.with_dependencies(dependencies),
			);
			Ok(())
		},
	);

	let sink = Rc::clone(requirements);
	engine.register_fn(
		"dependency_require",
		move |name: &str, minimum: &str, maximum: &str| -> Result<(), Box<EvalAltResult>> {
			let range = parse_range(minimum, maximum)?;
			sink.borrow_mut().push(forge_core::DependencyRequirement::new(name, range));
			Ok(())
		},
	);

	let sink = Rc::clone(candidates);
	engine.register_fn(
		"dependency_candidate",
		move |name: &str,
		      version: &str,
		      source: &str,
		      checksum: &str,
		      deps: rhai::Array|
		      -> Result<(), Box<EvalAltResult>> {
			if name.is_empty() || version.is_empty() || source.is_empty() || checksum.is_empty() {
				return Err("dependency_candidate requires non-empty name, version, source, and checksum".into());
			}
			let dependencies = deps.iter().map(parse_requirement).collect::<Result<Vec<_>, _>>()?;
			sink.borrow_mut().push(
				forge_core::PackageCandidate::new(name, parse_version(version)?)
					.from_source(source, checksum)
					.with_dependencies(dependencies),
			);
			Ok(())
		},
	);
}

fn parse_range(minimum: &str, maximum: &str) -> Result<forge_core::VersionRange, Box<EvalAltResult>> {
	match (minimum.is_empty(), maximum.is_empty()) {
		(true, true) => Ok(forge_core::VersionRange::full()),
		(false, true) => Ok(forge_core::VersionRange::higher_than(parse_version(minimum)?)),
		(true, false) => Ok(forge_core::VersionRange::strictly_lower_than(parse_version(maximum)?)),
		(false, false) => Ok(forge_core::VersionRange::between(
			parse_version(minimum)?,
			parse_version(maximum)?,
		)),
	}
}

fn parse_version(input: &str) -> Result<forge_core::Version, Box<EvalAltResult>> {
	forge_core::Version::parse(input).map_err(|error| -> Box<EvalAltResult> { error.into() })
}

fn parse_requirement(value: &Dynamic) -> Result<forge_core::DependencyRequirement, Box<EvalAltResult>> {
	let map = value
		.clone()
		.try_cast::<Map>()
		.ok_or_else(|| "candidate dependencies must be maps".to_string())?;
	let name = map
		.get("name")
		.and_then(|value| value.clone().into_string().ok())
		.ok_or_else(|| "candidate dependency requires string `name`".to_string())?;
	let minimum = map
		.get("min")
		.and_then(|value| value.clone().into_string().ok())
		.unwrap_or_default();
	let maximum = map
		.get("max")
		.and_then(|value| value.clone().into_string().ok())
		.unwrap_or_default();
	Ok(forge_core::DependencyRequirement::new(name, parse_range(&minimum, &maximum)?))
}

fn build_decl(kind: TargetKind, name: &str, fields: Map) -> Result<TargetDecl, ForgeDiagnostic> {
	let mut builder = FieldsBuilder::new(kind, name)?;
	for (key, value) in fields {
		apply_dynamic(&mut builder, key.to_string().as_str(), &value)?;
	}
	builder.finish()
}

fn apply_dynamic(builder: &mut FieldsBuilder, key: &str, value: &Dynamic) -> Result<(), ForgeDiagnostic> {
	fn metadata_value(value: Dynamic) -> Result<toml::Value, ForgeDiagnostic> {
		if let Some(map) = value.clone().try_cast::<Map>() {
			let table = map
				.into_iter()
				.map(|(k, v)| Ok((k.to_string(), metadata_value(v)?)))
				.collect::<Result<toml::Table, ForgeDiagnostic>>()?;
			return Ok(toml::Value::Table(table));
		}
		if let Some(list) = value.clone().try_cast::<rhai::Array>() {
			return Ok(toml::Value::Array(
				list.into_iter().map(metadata_value).collect::<Result<_, _>>()?,
			));
		}
		if let Ok(v) = value.as_bool() {
			return Ok(toml::Value::Boolean(v));
		}
		if let Ok(v) = value.as_int() {
			return Ok(toml::Value::Integer(v));
		}
		if let Ok(v) = value.as_float() {
			return Ok(toml::Value::Float(v));
		}
		if let Ok(v) = value.into_string() {
			return Ok(toml::Value::String(v));
		}
		Err(ForgeDiagnostic::error(
			103,
			"metadata values must be strings, numbers, booleans, arrays, or maps",
		))
	}

	builder.check(key)?;
	if key == "metadata" {
		if !value.is::<Map>() {
			return Err(ForgeDiagnostic::error(103, "field `metadata` expects a map"));
		}
		if let toml::Value::Table(table) = metadata_value(value.clone())? {
			return builder.metadata(table);
		}
	}
	if let Some(map) = value.clone().try_cast::<Map>() {
		if key == "writes" {
			for (path, content) in map {
				let text = content
					.into_string()
					.map_err(|_| ForgeDiagnostic::error(103, format!("`writes` entry `{path}` must be a string")))?;
				builder.write(path.to_string(), text)?;
			}
			return Ok(());
		}
		if key == "source_flags" {
			for (source, flags) in map {
				let list = flags.try_cast::<rhai::Array>().ok_or_else(|| {
					ForgeDiagnostic::error(103, format!("`source_flags` entry `{source}` must be a list of strings"))
				})?;
				let mut texts = Vec::new();
				for flag in list {
					texts.push(flag.into_string().map_err(|_| {
						ForgeDiagnostic::error(103, format!("`source_flags` entry `{source}` must hold strings"))
					})?);
				}
				builder.source_flags(source.to_string(), texts)?;
			}
			return Ok(());
		}
		if key == "env" {
			for (k, v) in map {
				let text = v
					.into_string()
					.map_err(|_| ForgeDiagnostic::error(103, format!("env `{k}` must be a string")))?;
				builder.env_entry(k.to_string(), text)?;
			}
			return Ok(());
		}
		return Err(ForgeDiagnostic::error(103, format!("field `{key}` does not accept a map")));
	}
	if let Some(list) = value.clone().try_cast::<rhai::Array>() {
		if key == "deps" {
			for item in &list {
				if let Some(dep) = item.clone().try_cast::<Map>() {
					let label = dep
						.get("target")
						.and_then(|value| value.clone().into_string().ok())
						.ok_or_else(|| ForgeDiagnostic::error(103, "dependency requires string `target`"))?;
					let edge_name = dep
						.get("edge")
						.and_then(|value| value.clone().into_string().ok())
						.unwrap_or_else(|| "hard".into());
					let edge = match edge_name.as_str() {
						"hard" | "" => forge_core::DependencyEdge::Hard,
						"order_only" => forge_core::DependencyEdge::OrderOnly,
						other => match forge_core::ConfigTransition::parse(other) {
							Some(transition) => forge_core::DependencyEdge::Transition(transition),
							None => forge_core::DependencyEdge::Tagged(other.to_string()),
						},
					};
					builder.dependency(label, edge)?;
				} else {
					builder.dependency(
						item.clone()
							.into_string()
							.map_err(|_| ForgeDiagnostic::error(103, "field `deps` expects strings or maps"))?,
						forge_core::DependencyEdge::Hard,
					)?;
				}
			}
			return Ok(());
		}
		let to_strings = |items: &[Dynamic]| -> Result<Vec<String>, ForgeDiagnostic> {
			items
				.iter()
				.map(|v| {
					v.clone()
						.into_string()
						.map_err(|_| ForgeDiagnostic::error(103, format!("field `{key}` expects strings")))
				})
				.collect()
		};
		if key == "visibility" {
			return builder.visibility_patterns(to_strings(&list)?);
		}
		let strings = to_strings(&list)?;
		if key == "outputs" {
			for s in strings {
				builder.output_entry(s)?;
			}
			return Ok(());
		}
		return builder.string_list(key, strings);
	}
	if value.is_int() {
		return builder.integer(key, value.as_int().expect("checked int"));
	}
	if value.is_bool() {
		if key != "test" {
			return Err(ForgeDiagnostic::error(103, format!("field `{key}` does not take booleans")));
		}
		return builder.boolean(key, value.as_bool().expect("checked bool"));
	}
	if let Ok(text) = value.clone().into_string() {
		if key == "outputs" {
			return builder.output_entry(text);
		}
		return builder.string(key, text);
	}
	Err(ForgeDiagnostic::error(103, format!("field `{key}` has an unsupported type")))
}

fn diag_to_box(d: ForgeDiagnostic) -> Box<EvalAltResult> {
	d.to_string().into()
}
