use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Default)]
pub struct ImportedTarget {
	pub include_dirs: Vec<String>,
	pub definitions: Vec<String>,
	pub options: Vec<String>,
	pub link_items: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Package {
	pub variables: BTreeMap<String, String>,
	pub targets: BTreeMap<String, ImportedTarget>,
	pub module: Option<ImportedTarget>,
}

#[derive(Debug, Clone)]
pub struct Environment {
	pub root: PathBuf,
	pub source_dir: String,
	pub binary_dir: String,
	pub system_name: String,
	pub system_processor: String,
	pub compiler_id: String,
	pub compiler_version: String,
	pub build_type: String,
	pub cache: BTreeMap<String, String>,
	pub packages: BTreeMap<String, Package>,
	pub fetch: BTreeMap<String, String>,
	pub programs: BTreeMap<String, String>,
	pub probes: BTreeMap<String, String>,
	pub probe_runner: Option<crate::probe::SharedProbeRunner>,
	pub downloader: Option<crate::download::SharedDownloader>,
	pub script_mode: bool,
}

impl Environment {
	pub fn new(root: impl Into<PathBuf>) -> Self {
		Self {
			root: std::path::absolute(root.into()).unwrap_or_default(),
			source_dir: ".".to_string(),
			binary_dir: "forge-out/cmake".to_string(),
			system_name: host_system_name().to_string(),
			system_processor: host_processor().to_string(),
			compiler_id: "GNU".to_string(),
			compiler_version: String::new(),
			build_type: String::new(),
			cache: BTreeMap::new(),
			packages: BTreeMap::new(),
			fetch: BTreeMap::new(),
			programs: BTreeMap::new(),
			probes: BTreeMap::new(),
			probe_runner: None,
			downloader: None,
			script_mode: false,
		}
	}
}

fn host_system_name() -> &'static str {
	match std::env::consts::OS {
		"linux" => "Linux",
		"macos" => "Darwin",
		"windows" => "Windows",
		"freebsd" => "FreeBSD",
		_ => "Generic",
	}
}

fn host_processor() -> &'static str {
	match (std::env::consts::ARCH, std::env::consts::OS) {
		("aarch64", "macos") => "arm64",
		("x86_64", "windows") => "AMD64",
		(arch, _) => arch,
	}
}
