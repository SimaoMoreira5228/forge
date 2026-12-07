use forge_cmake::{CmakeError, ErrorKind};
use forge_diagnostics::{ForgeDiagnostic, codes};

pub fn to_diagnostic(error: CmakeError) -> ForgeDiagnostic {
	let code = match error.kind {
		ErrorKind::Syntax => codes::script::PARSE_ERROR,
		ErrorKind::Unsupported => codes::script::CMAKE_UNSUPPORTED,
		ErrorKind::Evaluation | ErrorKind::Fatal => codes::script::CMAKE_ERROR,
	};

	let located = error.source_code.is_some() && error.span.is_some();
	let message = match (&error.span, located) {
		(Some(span), false) => format!("{span}: {}", error.message),
		_ => error.message.clone(),
	};

	let mut diagnostic = ForgeDiagnostic::error(code, message);
	if let Some(help) = error.help {
		diagnostic = diagnostic.with_help(help);
	}
	if let (Some(source), Some(span)) = (error.source_code, error.span) {
		diagnostic.source = Some(source.as_ref().clone());
		diagnostic = diagnostic.at((span.offset, span.length.max(1)));
	}
	diagnostic
}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;
	use std::sync::Arc;

	use forge_cmake::Span;

	use super::*;

	fn span() -> Span {
		Span {
			file: Arc::new(PathBuf::from("CMakeLists.txt")),
			offset: 3,
			length: 4,
			line: 2,
			column: 1,
		}
	}

	#[test]
	fn unsupported_errors_keep_their_help_and_use_the_cmake_code() {
		let error = CmakeError::unsupported("nope").with_help("try later");
		let diagnostic = to_diagnostic(error);
		assert_eq!(diagnostic.code.0, codes::script::CMAKE_UNSUPPORTED);
		assert_eq!(diagnostic.help.as_deref(), Some("try later"));
	}

	#[test]
	fn errors_without_source_text_carry_their_location_in_the_message() {
		let error = CmakeError::evaluation("bad").at(&span());
		let diagnostic = to_diagnostic(error);
		assert_eq!(diagnostic.message, "CMakeLists.txt:2:1: bad");
		assert!(diagnostic.source.is_none());
	}

	#[test]
	fn errors_with_source_text_point_at_their_span() {
		let error = CmakeError::evaluation("bad")
			.at(&span())
			.with_source_text(&PathBuf::from("CMakeLists.txt"), "abc defg\n");
		let diagnostic = to_diagnostic(error);
		assert_eq!(diagnostic.message, "bad");
		assert!(diagnostic.source.is_some());
		assert!(diagnostic.span.is_some());
	}
}
