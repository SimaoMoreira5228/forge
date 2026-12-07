use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub trait Downloader: Debug + Send + Sync {
	fn download(&self, url: &str, sha256: &str) -> Result<PathBuf, String>;

	fn extract(&self, archive: &Path, destination: &Path) -> Result<(), String>;
}

pub type SharedDownloader = Arc<dyn Downloader>;
