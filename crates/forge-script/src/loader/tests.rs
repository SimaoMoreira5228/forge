use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::*;

fn fixture(name: &str) -> PathBuf {
	let dir = std::env::temp_dir().join(format!("forge-register-{name}-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	std::fs::write(
		dir.join("FORGE_ROOT"),
		"[project]\nname = \"t\"\n\n[discovery]\ninclude = [\".\"]\n",
	)
	.unwrap();
	std::fs::write(
		dir.join("FORGE.toml"),
		"[library.gen]\nsrcs = [\"gen.c\"]\n\n[binary.app]\ndeps = [{ target = \"gen\", edge = \"host\" }]\nsrcs = [\"app.c\"]\n",
	)
	.unwrap();
	std::fs::write(dir.join("gen.c"), "int g;\n").unwrap();
	std::fs::write(dir.join("app.c"), "int main(void){return 0;}\n").unwrap();
	dir
}

fn graph_for(dir: &Path, active: &forge_core::Platform) -> BuildGraph {
	let config = crate::workspace::WorkspaceConfig::load(dir).unwrap();
	let packages = crate::discovery::discover_packages(dir, &config.discovery, &[]).unwrap();
	let ws = load_workspace(&LoadInputs::new(dir, &packages, active).cells(&config.cell));
	ws.graph
}

#[test]
fn resolution_context_reaches_bootstrap_and_packages() {
	let dir = fixture("resolution-context");
	let script = r#"if !resolving_dependencies { throw "not resolving"; } binary(fetch(cell_config.name), #{});"#;
	let scripts = vec![("demo".into(), script.into())];
	let config = crate::workspace::WorkspaceConfig::parse("[cell.demo]\nname = \"bootstrap\"\n").unwrap();
	let file = dir.join("FORGE.rhai");
	std::fs::write(
		&file,
		r#"if !resolving_dependencies { throw "not resolving"; } binary(fetch("package"), #{});"#,
	)
	.unwrap();
	let packages = vec![PackageSource {
		package: String::new(),
		file,
		frontend: "rhai",
		subrepo: None,
		root: dir.clone(),
	}];
	let context = crate::host::ResolutionContext {
		resolving: true,
		bytes: BTreeMap::from([
			("bootstrap".to_string(), "bootstrap".to_string()),
			("package".to_string(), "package".to_string()),
		]),
		..Default::default()
	};
	let platform = forge_core::Platform::host();
	let platforms = BTreeMap::new();
	let ws = load_workspace_resolving(
		&LoadInputs::new(&dir, &packages, &platform)
			.platforms(&platforms)
			.bootstrap(&scripts)
			.cells(&config.cell),
		&context,
	);
	assert!(ws.diagnostics.is_empty(), "{:?}", ws.diagnostics);
	assert!(ws.graph.get(&Label::new("", "bootstrap")).is_some());
	assert!(ws.graph.get(&Label::new("", "package")).is_some());
	assert!(context.requested.borrow().is_empty());
	let ws = load_workspace(
		&LoadInputs::new(&dir, &packages, &platform)
			.platforms(&platforms)
			.bootstrap(&scripts)
			.cells(&config.cell),
	);
	assert_eq!(ws.diagnostics.len(), 2);
	assert!(ws.diagnostics.iter().all(|error| error.to_string().contains("not resolving")));
	std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn bootstrap_targets_use_cell_config_and_wire_root_declarations() {
	let dir = fixture("bootstrap");
	let packages = vec![PackageSource {
		package: String::new(),
		file: dir.join("FORGE.toml"),
		frontend: "toml",
		subrepo: None,
		root: dir.clone(),
	}];
	let config = crate::workspace::WorkspaceConfig::parse("[cell.demo]\nname = \"boot\"\n").unwrap();
	let scripts = vec![(
		"demo".into(),
		r#"rule(cell_config.name, #{ command: "run", deps: ["app"], inputs: ["app.c"] });"#.into(),
	)];
	let LoadedWorkspace {
		graph,
		decls,
		imported_lock,
		diagnostics,
		..
	} = load_workspace(
		&LoadInputs::new(&dir, &packages, &forge_core::Platform::host())
			.bootstrap(&scripts)
			.cells(&config.cell),
	);
	assert!(diagnostics.is_empty(), "{diagnostics:?}");
	assert!(imported_lock.is_none());
	let boot = graph.get(&Label::new("", "boot")).unwrap();
	let app = graph.get(&Label::new("", "app")).unwrap();
	assert!(graph.dependencies_of(boot).contains(&app));
	assert_eq!(decls["//:boot"].resolved_inputs, vec![PathBuf::from("app.c")]);
	std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn bootstrap_only_workspace_and_empty_package_discovery() {
	let dir = fixture("bootstrap-only");
	std::fs::remove_file(dir.join("FORGE.toml")).unwrap();
	let config = crate::workspace::WorkspaceConfig::load(&dir).unwrap();
	let packages = crate::discovery::discover_packages(&dir, &config.discovery, &[]).unwrap();
	assert!(packages.is_empty());
	let scripts = vec![("demo".into(), r#"binary("boot", #{});"#.into())];
	let ws = load_workspace(
		&LoadInputs::new(&dir, &packages, &forge_core::Platform::host())
			.bootstrap(&scripts)
			.cells(&config.cell),
	);
	assert!(ws.diagnostics.is_empty(), "{:?}", ws.diagnostics);
	assert_eq!(ws.graph.node_count(), 1);
	let ws = load_workspace(&LoadInputs::new(&dir, &packages, &forge_core::Platform::host()).cells(&config.cell));
	assert!(ws.diagnostics.iter().any(|d| d.to_string().contains("no targets registered")));
	std::fs::write(dir.join("FORGE.rhai"), "").unwrap();
	let packages = crate::discovery::discover_packages(&dir, &config.discovery, &[]).unwrap();
	let ws = load_workspace(&LoadInputs::new(&dir, &packages, &forge_core::Platform::host()).cells(&config.cell));
	assert!(ws.diagnostics.is_empty(), "{:?}", ws.diagnostics);
	std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn imported_authority_rejects_conflicts_package_claims_and_solver_inputs() {
	let dir = fixture("authority");
	let first = ("first".into(), r#"imported_lock("external.lock");"#.into());
	let second = ("second".into(), r#"imported_lock("other.lock");"#.into());
	let LoadedWorkspace {
		imported_lock: authority,
		diagnostics,
		..
	} = load_workspace(&LoadInputs::new(&dir, &[], &forge_core::Platform::host()).bootstrap(&[first.clone(), second]));
	assert_eq!(authority.as_deref(), Some("external.lock"));
	assert!(
		diagnostics
			.iter()
			.any(|d| d.to_string().contains("conflicting imported lock"))
	);
	let path = dir.join("FORGE.rhai");
	let packages = vec![PackageSource {
		package: String::new(),
		file: path.clone(),
		frontend: "rhai",
		subrepo: None,
		root: dir.clone(),
	}];
	for (script, expected) in [
		(r#"imported_lock("external.lock");"#, "only be declared by a workspace cell"),
		(
			r#"dependency_require("demo", "1.0.0", "2.0.0");"#,
			"solver requirements and candidates",
		),
		(
			r#"dependency_candidate("demo", "1.0.0", "https://example.invalid/demo", "sha", []);"#,
			"solver requirements and candidates",
		),
	] {
		std::fs::write(&path, script).unwrap();
		let LoadedWorkspace { diagnostics, .. } = load_workspace(
			&LoadInputs::new(&dir, &packages, &forge_core::Platform::host()).bootstrap(std::slice::from_ref(&first)),
		);
		assert!(
			diagnostics.iter().any(|d| d.to_string().contains(expected)),
			"{diagnostics:?}"
		);
	}
	std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn host_transition_splits_configuration_under_a_different_target() {
	let dir = fixture("split");
	let target = forge_core::Platform {
		os: "none".into(),
		arch: "armv7".into(),
		abi: None,
		cpu: None,
	};
	let graph = graph_for(&dir, &target);
	let variant = graph
		.get(&Label::new("", "gen__host"))
		.expect("a host-configured variant must exist");
	assert_eq!(graph.component(variant).configuration, forge_core::ConfigTransition::Host);
	let app = graph.get(&Label::new("", "app")).unwrap();
	assert!(graph.dependencies_of(app).contains(&variant));
}

#[test]
fn transition_coalesces_when_it_resolves_to_the_active_platform() {
	let dir = fixture("coalesce");
	let graph = graph_for(&dir, &forge_core::Platform::host());
	assert!(
		graph.get(&Label::new("", "gen__host")).is_none(),
		"host and active platform coincide, so no duplicate variant is built"
	);
	let app = graph.get(&Label::new("", "app")).unwrap();
	let target_gen = graph.get(&Label::new("", "gen")).unwrap();
	assert!(graph.dependencies_of(app).contains(&target_gen));
}
