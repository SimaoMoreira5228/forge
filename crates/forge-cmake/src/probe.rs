use std::fmt::Debug;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeLanguage {
	C,
	Cxx,
}

#[derive(Debug, Clone)]
pub struct ProbeRequest {
	pub language: ProbeLanguage,
	pub source: String,
	pub flags: Vec<String>,
	pub definitions: Vec<String>,
	pub include_dirs: Vec<String>,
	pub libraries: Vec<String>,
	pub run: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ProbeOutcome {
	pub compiled: bool,
	pub ran: bool,
	pub output: String,
	pub compile_output: String,
}

pub trait ProbeRunner: Debug + Send + Sync {
	fn probe(&self, request: &ProbeRequest) -> std::io::Result<ProbeOutcome>;
}

pub type SharedProbeRunner = Arc<dyn ProbeRunner>;
