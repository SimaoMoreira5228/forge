use std::path::{Path, PathBuf};

use forge_diagnostics::ForgeDiagnostic;

pub trait ArchiveFetcher: Send + Sync {
	fn fetch(&self, url: &str, sha256: &str) -> Result<PathBuf, ForgeDiagnostic>;

	fn extract(&self, archive: &Path, destination: &Path) -> Result<(), ForgeDiagnostic>;
}
