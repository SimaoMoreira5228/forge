use std::fmt;

use forge_diagnostics::ForgeDiagnostic;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct Label {
	subrepo: Option<String>,
	package: String,
	name: String,
}

impl Label {
	pub fn new(package: impl Into<String>, name: impl Into<String>) -> Self {
		Self {
			subrepo: None,
			package: normalize_package(package.into()),
			name: name.into(),
		}
	}

	pub fn in_subrepo(subrepo: Option<&str>, package: impl Into<String>, name: impl Into<String>) -> Self {
		Self {
			subrepo: subrepo.map(str::to_string),
			package: normalize_package(package.into()),
			name: name.into(),
		}
	}

	pub fn parse(text: &str, context: &str) -> Result<Self, ForgeDiagnostic> {
		Self::parse_in(text, context, None)
	}

	pub fn parse_in(text: &str, context: &str, subrepo: Option<&str>) -> Result<Self, ForgeDiagnostic> {
		let text = text.trim();
		if let Some(rest) = text.strip_prefix('@') {
			let Some((name, rest)) = rest.split_once("//") else {
				return Err(unknown_target(text));
			};
			if name.is_empty() {
				return Err(unknown_target(text));
			}
			return Self::parse_repository(name, rest, text);
		}
		if let Some(rest) = text.strip_prefix("//") {
			return Self::parse_package(rest, subrepo, text);
		}

		let name = text.strip_prefix(':').unwrap_or(text);
		if name.is_empty() || name.contains('/') {
			return Err(unknown_target(text));
		}

		Ok(Self::in_subrepo(subrepo, context, name))
	}

	fn parse_repository(subrepo: &str, rest: &str, original: &str) -> Result<Self, ForgeDiagnostic> {
		match rest.split_once(':') {
			Some((package, name)) => Ok(Self::in_subrepo(Some(subrepo), package, name)),
			None if !rest.is_empty() => Ok(Self::in_subrepo(Some(subrepo), rest, last_segment(rest))),
			None => Err(unknown_target(original)),
		}
	}

	fn parse_package(rest: &str, subrepo: Option<&str>, original: &str) -> Result<Self, ForgeDiagnostic> {
		match rest.split_once(':') {
			Some((package, name)) => Ok(Self::in_subrepo(subrepo, package, name)),
			None if !rest.is_empty() => Ok(Self::in_subrepo(subrepo, rest, last_segment(rest))),
			None => Err(unknown_target(original)),
		}
	}

	pub fn subrepo(&self) -> Option<&str> {
		self.subrepo.as_deref()
	}

	pub fn package(&self) -> &str {
		&self.package
	}

	pub fn name(&self) -> &str {
		&self.name
	}

	pub fn project(&self) -> String {
		match &self.subrepo {
			Some(subrepo) => format!("@{subrepo}"),
			None if self.package.is_empty() => "//".to_string(),
			None => self.package.clone(),
		}
	}
}

fn last_segment(path: &str) -> &str {
	path.rsplit('/').next().unwrap_or(path)
}

fn normalize_package(pkg: String) -> String {
	pkg.trim_matches('/').to_string()
}

fn unknown_target(text: &str) -> ForgeDiagnostic {
	ForgeDiagnostic::error(2, format!("unknown target `{text}`"))
}

impl fmt::Display for Label {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		if let Some(subrepo) = &self.subrepo {
			write!(f, "@{subrepo}//{}:{}", self.package, self.name)
		} else if self.package.is_empty() {
			write!(f, "//:{}", self.name)
		} else {
			write!(f, "//{}:{}", self.package, self.name)
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_qualified_labels() {
		let l = Label::parse("//lib/math:utils", "").unwrap();
		assert_eq!(l.package(), "lib/math");
		assert_eq!(l.name(), "utils");
		assert_eq!(l.to_string(), "//lib/math:utils");
	}

	#[test]
	fn implicit_name_from_package() {
		let l = Label::parse("//lib/math", "").unwrap();
		assert_eq!(l.name(), "math");
	}

	#[test]
	fn resolves_relative_against_context() {
		assert_eq!(Label::parse("calc", "bin").unwrap(), Label::new("bin", "calc"));
		assert_eq!(Label::parse(":calc", "bin").unwrap(), Label::new("bin", "calc"));
	}

	#[test]
	fn parses_and_displays_subrepo_labels() {
		let l = Label::parse("@zlib//zstd:libzstd", "").unwrap();
		assert_eq!(l.subrepo(), Some("zlib"));
		assert_eq!(l.package(), "zstd");
		assert_eq!(l.project(), "@zlib");
		assert_eq!(l.to_string(), "@zlib//zstd:libzstd");
	}

	#[test]
	fn relative_labels_stay_inside_the_context_subrepo() {
		let l = Label::parse_in(":impl", "codec", Some("zlib")).unwrap();
		assert_eq!(l.to_string(), "@zlib//codec:impl");

		let l = Label::parse_in("//other:t", "codec", Some("zlib")).unwrap();
		assert_eq!(l.to_string(), "@zlib//other:t");

		let l = Label::parse_in("@root//lib:t", "codec", Some("zlib")).unwrap();
		assert_eq!(l.to_string(), "@root//lib:t");
	}

	#[test]
	fn rejects_garbage() {
		assert!(Label::parse("//", "").is_err());
		assert!(Label::parse("", "x").is_err());
		assert!(Label::parse("a/b", "").is_err());
		assert!(Label::parse("@//x:y", "").is_err());
	}
}
