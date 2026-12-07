use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use forge_diagnostics::{ForgeDiagnostic, codes};
use rhai::{Dynamic, Map};

#[derive(Debug, Clone)]
pub struct ActionDecl {
	pub name: String,
	pub configuration: forge_core::ConfigTransition,
	pub command: String,
	pub args: Vec<String>,
	pub inputs: Vec<PathBufArg>,
	pub execution_deps: Vec<PathBufArg>,
	pub staged_inputs: Vec<PathBufArg>,
	pub depfile: Option<String>,
	pub outputs: Vec<(PathBufArg, bool)>,
	pub artifact: Option<String>,
	pub workdir: Option<String>,
	pub stdout: Option<String>,
	pub is_test: bool,
	pub compile_command: Option<String>,
	pub environment_files: Vec<(String, String, Option<String>, Vec<String>)>,
	pub argument_files: Vec<(String, String, String, Option<String>)>,
	pub env: BTreeMap<String, String>,
	pub toolchain_id: Option<String>,
	pub writes: BTreeMap<String, String>,
}

type PathBufArg = String;

#[derive(Debug, Clone, Default)]
pub struct ComponentView {
	pub session: CellSession,
	pub label: String,
	pub name: String,
	pub kind: String,
	pub compiler: String,
	pub srcs: Vec<String>,
	pub hdrs: Vec<String>,
	pub includes: Vec<String>,
	pub defines: Vec<String>,
	pub flags: Vec<String>,
	pub source_flags: BTreeMap<String, Vec<String>>,
	pub standard: Option<String>,
	pub system_libs: Vec<String>,
	pub run_args: Vec<String>,
	pub data: Vec<String>,
	pub env: BTreeMap<String, String>,
	pub dep_archives: Vec<String>,
	pub dep_artifacts: Vec<(String, String)>,
	pub linker: String,
	pub link_flags: Vec<String>,
	pub metadata: toml::Table,
}

#[derive(Debug, Clone, Default)]
pub struct CellSession {
	pub fetched_sources: Vec<FetchedSource>,
	pub workspace: String,
	pub platform_os: String,
	pub platform_arch: String,
	pub platform_abi: String,
	pub profile: ProfileView,
	pub cell_config: toml::Table,
	pub targets: Vec<toml::Table>,
}

#[derive(Debug, Clone, Default)]
pub struct FetchedSource {
	pub name: String,
	pub version: String,
	pub root: String,
	pub dependencies: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ProfileView {
	pub name: String,
	pub opt_level: String,
	pub debug: String,
	pub lto: String,
	pub strip: String,
	pub coverage: bool,
	pub defines: Vec<String>,
	pub sanitizers: Vec<String>,
	pub options: toml::Table,
	pub build: Option<Box<ProfileView>>,
}

impl From<&forge_core::Profile> for ProfileView {
	fn from(profile: &forge_core::Profile) -> Self {
		Self {
			name: profile.name.clone(),
			opt_level: profile.opt_level.as_str().into(),
			debug: profile.debug.as_str().into(),
			lto: profile.lto.as_str().into(),
			strip: profile.strip.as_str().into(),
			coverage: profile.coverage,
			defines: profile.defines.clone(),
			sanitizers: profile.sanitizers.clone(),
			options: profile.options.clone(),
			build: profile.build.as_deref().map(|build| Box::new(ProfileView::from(build))),
		}
	}
}

type ArtifactPath = Box<dyn Fn(&str, &str) -> Result<String, String>>;
type FileReader = Box<dyn Fn(&str) -> Result<String, String>>;
type Globber = Box<dyn Fn(&str) -> Result<Vec<String>, String>>;
type ToolchainGlob = Box<dyn Fn(&str, &str) -> Result<Vec<String>, String>>;
type ToolchainReader = Box<dyn Fn(&str, &str) -> Result<String, String>>;

const CLAIMED_SECTION: &str = "forge-claimed";

pub struct WorkspaceHooks {
	pub read_file: FileReader,
	pub glob: Globber,
}

pub struct CellHooks {
	pub workspace: WorkspaceHooks,
	pub artifact_path: ArtifactPath,
	pub lib_path: Box<dyn Fn(&str) -> String>,
	pub bin: Box<dyn Fn(&str) -> String>,
	pub tool_bin: Box<dyn Fn(&str) -> String>,
	pub toolchain_dir: Box<dyn Fn(&str) -> String>,
	pub toolchain_glob: ToolchainGlob,
	pub toolchain_read: ToolchainReader,
	pub tool_id: Box<dyn Fn() -> String>,
}

#[derive(Clone, Default)]
pub struct CellPlan {
	value: Rc<RefCell<Dynamic>>,
}

impl CellPlan {
	pub fn new(value: Dynamic) -> Self {
		Self {
			value: Rc::new(RefCell::new(value)),
		}
	}

	pub fn section(&self, name: &str) -> Dynamic {
		let value = self.value.borrow();
		match value.as_map_ref() {
			Ok(plan) => entry(&plan, name),
			Err(_) => Dynamic::UNIT,
		}
	}

	pub fn entry(&self, section: &str, key: &str) -> Dynamic {
		let value = self.value.borrow();
		let Ok(plan) = value.as_map_ref() else {
			return Dynamic::UNIT;
		};
		let Some(section) = plan.get(section) else {
			return Dynamic::UNIT;
		};
		let Ok(entries) = section.as_map_ref() else {
			return Dynamic::UNIT;
		};
		entries.get(key).cloned().unwrap_or(Dynamic::UNIT)
	}

	pub fn claim(&self, responsibility: &str) -> bool {
		let mut value = self.value.borrow_mut();
		let claimed = value.as_map_mut().map_err(|_| "cell plan is not a map").map(|mut plan| {
			let mut claimed = match plan.get(CLAIMED_SECTION) {
				Some(list) => list.clone().try_cast::<rhai::Array>().unwrap_or_default(),
				None => rhai::Array::new(),
			};
			let already = claimed
				.iter()
				.any(|name| name.is_string() && name.clone_cast::<String>() == responsibility);
			if !already {
				claimed.push(Dynamic::from(responsibility.to_string()));
				plan.insert(CLAIMED_SECTION.into(), Dynamic::from(claimed));
			}
			!already
		});
		claimed.unwrap_or(false)
	}
}

fn entry(map: &Map, key: &str) -> Dynamic {
	map.get(key).cloned().unwrap_or(Dynamic::UNIT)
}

pub fn plan(script: &str, session: &CellSession, hooks: WorkspaceHooks) -> Result<CellPlan, ForgeDiagnostic> {
	let mut engine = new_engine();
	register_workspace(&mut engine, hooks);
	register_memo(&mut engine);
	register_graph_ops(&mut engine);
	let ast = cell_script(&mut engine, script)?;
	let mut scope = rhai::Scope::new();
	let value = engine
		.call_fn::<Dynamic>(&mut scope, &ast, "plan", (context_map(session, None),))
		.map_err(|e| ForgeDiagnostic::error(codes::script::PARSE_ERROR, format!("cell plan failed: {e}")))?;
	Ok(CellPlan::new(value))
}

pub fn lower(
	script: &str,
	plan: &CellPlan,
	component: &ComponentView,
	hooks: CellHooks,
) -> Result<Vec<ActionDecl>, ForgeDiagnostic> {
	let actions: std::rc::Rc<std::cell::RefCell<Vec<ActionDecl>>> = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
	let mut engine = new_engine();
	register_emitters(&mut engine, &actions);
	register_plan_ops(&mut engine);
	register_component(&mut engine, hooks);
	register_memo(&mut engine);
	register_graph_ops(&mut engine);

	let ast = cell_script(&mut engine, script)?;
	let mut scope = rhai::Scope::new();
	engine
		.call_fn::<()>(
			&mut scope,
			&ast,
			"build",
			(context_map(&component.session, Some(component)), Dynamic::from(plan.clone())),
		)
		.map_err(|e| ForgeDiagnostic::error(codes::script::PARSE_ERROR, format!("cell failed: {e}")))?;

	Ok(std::mem::take(&mut *actions.borrow_mut()))
}

use bindings::{
	cell_script, context_map, new_engine, register_component, register_emitters, register_graph_ops, register_memo,
	register_plan_ops, register_workspace,
};

mod bindings;
pub mod graph;
pub mod standard;
#[cfg(test)]
mod tests;
