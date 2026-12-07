use std::path::PathBuf;

use forge_diagnostics::{ForgeDiagnostic, codes};
use serde::Deserialize;

#[derive(Debug, Clone)]
pub enum SubrepoSource {
	Archive { url: String, sha256: String },
	Path { path: PathBuf },
}

#[derive(Debug, Clone)]
pub struct Subrepo {
	pub name: String,
	pub source: SubrepoSource,
	pub source_dir: Option<String>,
	pub frontends: Option<Vec<String>>,
	pub discover: bool,
}

#[derive(Deserialize)]
pub(crate) struct RawSubrepo {
	#[serde(default)]
	pub(crate) url: Option<String>,
	#[serde(default)]
	pub(crate) sha256: Option<String>,
	#[serde(default)]
	pub(crate) path: Option<String>,
	#[serde(default)]
	pub(crate) source_dir: Option<String>,
	#[serde(default)]
	pub(crate) frontends: Option<Vec<String>>,
	#[serde(default = "default_true")]
	pub(crate) discover: bool,
}

fn default_true() -> bool {
	true
}

impl RawSubrepo {
	pub(crate) fn into_subrepo(self, name: String) -> Result<Subrepo, ForgeDiagnostic> {
		if name.is_empty() || matches!(name.as_str(), "." | "..") || name.contains(['/', '@', '\\']) {
			return Err(ForgeDiagnostic::error(
				codes::script::UNKNOWN_KEY,
				format!("subrepo name `{name}` must be a single path component"),
			));
		}

		if self.source_dir.as_deref().is_some_and(|directory| {
			directory.is_empty() || directory.starts_with('/') || directory.split('/').any(|part| matches!(part, "." | ".."))
		}) {
			return Err(ForgeDiagnostic::error(
				codes::script::WRONG_TYPE,
				format!("subrepo `{name}` has an invalid source_dir"),
			));
		}

		let source = match (self.url, self.path) {
			(Some(url), None) => {
				let sha256 = self.sha256.ok_or_else(|| {
					ForgeDiagnostic::error(codes::script::WRONG_TYPE, format!("subrepo `{name}` sets url but no sha256"))
				})?;
				SubrepoSource::Archive { url, sha256 }
			}
			(None, Some(path)) => SubrepoSource::Path {
				path: PathBuf::from(path),
			},
			(None, None) => {
				return Err(ForgeDiagnostic::error(
					codes::script::WRONG_TYPE,
					format!("subrepo `{name}` needs either url+sha256 or path"),
				));
			}
			(Some(_), Some(_)) => {
				return Err(ForgeDiagnostic::error(
					codes::script::WRONG_TYPE,
					format!("subrepo `{name}` cannot set both url and path"),
				));
			}
		};

		Ok(Subrepo {
			name,
			source,
			source_dir: self.source_dir,
			frontends: self.frontends,
			discover: self.discover,
		})
	}
}
