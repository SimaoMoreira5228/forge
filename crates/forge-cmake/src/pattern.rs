use regex::Regex;

use crate::error::{CmakeError, Result};

pub fn compile(pattern: &str) -> Result<Regex> {
	Regex::new(&format!("(?s){pattern}"))
		.map_err(|error| CmakeError::evaluation(format!("invalid regular expression `{pattern}`: {error}")))
}

#[cfg(test)]
mod tests {
	use super::compile;

	#[test]
	fn dot_matches_newlines_like_cmake() {
		assert!(compile("a.b").unwrap().is_match("a\nb"));
		assert!(compile("^x.*y$").unwrap().is_match("x\n\ny"));
	}

	#[test]
	fn anchors_match_only_at_the_ends_of_the_whole_string() {
		assert!(!compile("^b").unwrap().is_match("a\nb"));
	}

	#[test]
	fn invalid_patterns_are_evaluation_errors() {
		assert!(compile("(").is_err());
	}
}
