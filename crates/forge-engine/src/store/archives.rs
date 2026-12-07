use std::path::{Path, PathBuf};

use forge_diagnostics::ForgeDiagnostic;
use forge_script::host::ArchiveFetcher;

use crate::store::Store;
use crate::toolchain::sync;

pub struct StoreArchives {
	store: Store,
	offline: bool,
}

impl StoreArchives {
	pub fn new(store: Store, offline: bool) -> Self {
		Self { store, offline }
	}
}

impl ArchiveFetcher for StoreArchives {
	fn fetch(&self, url: &str, sha256: &str) -> Result<PathBuf, ForgeDiagnostic> {
		sync::fetch_blob(&self.store, url, Some(sha256), self.offline)
	}

	fn extract(&self, archive: &Path, destination: &Path) -> Result<(), ForgeDiagnostic> {
		sync::extract(archive, destination)
	}
}
