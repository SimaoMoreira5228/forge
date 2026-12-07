use std::path::{Path, PathBuf};
use std::sync::Arc;

use forge_cmake::{Downloader, SharedDownloader};

use crate::host::ArchiveFetcher;

struct FetcherAdapter {
	fetcher: Arc<dyn ArchiveFetcher>,
}

impl std::fmt::Debug for FetcherAdapter {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("FetcherAdapter")
	}
}

impl Downloader for FetcherAdapter {
	fn download(&self, url: &str, sha256: &str) -> Result<PathBuf, String> {
		self.fetcher.fetch(url, sha256).map_err(|error| error.to_string())
	}

	fn extract(&self, archive: &Path, destination: &Path) -> Result<(), String> {
		self.fetcher.extract(archive, destination).map_err(|error| error.to_string())
	}
}

pub fn downloader(fetcher: Arc<dyn ArchiveFetcher>) -> SharedDownloader {
	Arc::new(FetcherAdapter { fetcher })
}
