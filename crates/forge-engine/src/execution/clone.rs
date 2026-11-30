use std::path::Path;

#[cfg(target_os = "linux")]
pub(crate) fn clone_or_copy(src: &Path, dst: &Path) -> std::io::Result<()> {
	use std::os::fd::AsRawFd;

	const FICLONE: libc::c_ulong = 0x4004_9409;

	let source = std::fs::File::open(src)?;
	let target = std::fs::File::create(dst)?;
	let cloned = unsafe { libc::ioctl(target.as_raw_fd(), FICLONE, source.as_raw_fd()) } == 0;
	if !cloned {
		drop(target);
		std::fs::copy(src, dst)?;

		return Ok(());
	}

	target.set_permissions(source.metadata()?.permissions())
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn clone_or_copy(src: &Path, dst: &Path) -> std::io::Result<()> {
	std::fs::copy(src, dst).map(|_| ())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_copy_is_independent_of_the_source() {
		let dir = std::env::temp_dir().join(format!("forge-clone-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).unwrap();
		let src = dir.join("src.txt");
		let dst = dir.join("dst.txt");
		std::fs::write(&src, "original").unwrap();

		clone_or_copy(&src, &dst).unwrap();
		std::fs::write(&dst, "changed").unwrap();

		assert_eq!(std::fs::read_to_string(&src).unwrap(), "original");
		assert_eq!(std::fs::read_to_string(&dst).unwrap(), "changed");
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[cfg(unix)]
	#[test]
	fn permissions_follow_the_source() {
		use std::os::unix::fs::PermissionsExt;

		let dir = std::env::temp_dir().join(format!("forge-clone-mode-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).unwrap();
		let src = dir.join("tool");
		let dst = dir.join("tool-copy");
		std::fs::write(&src, "#!/bin/sh\n").unwrap();
		std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o755)).unwrap();

		clone_or_copy(&src, &dst).unwrap();

		assert_eq!(std::fs::metadata(&dst).unwrap().permissions().mode() & 0o777, 0o755);
		let _ = std::fs::remove_dir_all(&dir);
	}
}
