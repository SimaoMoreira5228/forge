use crate::condition::{compare_versions, is_true_constant};
use crate::environment::Environment;
use crate::error::{CmakeError, Result};
use crate::expand::{join_list, split_list};
use crate::model::Project;

pub struct Genex<'a> {
	pub env: &'a Environment,
	pub project: &'a Project,
	pub language: &'a str,
	pub link_context: bool,
	pub artifacts: bool,
}

impl Genex<'_> {
	pub fn evaluate(&self, text: &str) -> Result<String> {
		if !text.contains("$<") {
			return Ok(text.to_string());
		}
		let mut output = String::new();
		let mut rest = text;
		while let Some(start) = rest.find("$<") {
			output.push_str(&rest[..start]);
			let after = &rest[start + 2..];
			let end = matching_close(after)
				.ok_or_else(|| CmakeError::syntax(format!("unterminated generator expression in `{text}`")))?;
			output.push_str(&self.evaluate_expression(&after[..end])?);
			rest = &after[end + 1..];
		}
		output.push_str(rest);
		Ok(output)
	}

	fn evaluate_expression(&self, body: &str) -> Result<String> {
		let (head, argument) = match split_top_level(body, ':') {
			Some((head, argument)) => (head, Some(argument)),
			None => (body, None),
		};
		let head = self.evaluate(head)?;

		if head == "0" || head == "1" {
			let content = argument.ok_or_else(|| CmakeError::syntax("conditional generator expression needs content"))?;
			return match head == "1" {
				true => self.evaluate(content),
				false => Ok(String::new()),
			};
		}

		let arguments = match argument {
			Some(text) => split_all_top_level(text, ',')
				.into_iter()
				.map(|part| self.evaluate(part))
				.collect::<Result<Vec<_>>>()?,
			None => Vec::new(),
		};
		self.named(&head, argument, &arguments)
	}

	fn named(&self, name: &str, raw: Option<&str>, arguments: &[String]) -> Result<String> {
		let first = || arguments.first().map(String::as_str).unwrap_or_default();
		let flag = |value: bool| if value { "1" } else { "0" }.to_string();

		match name {
			"BOOL" => Ok(flag(is_true_constant(first()))),
			"NOT" => Ok(flag(!is_true_constant(first()))),
			"AND" => Ok(flag(arguments.iter().all(|value| is_true_constant(value)))),
			"OR" => Ok(flag(arguments.iter().any(|value| is_true_constant(value)))),
			"IF" => {
				let [condition, then, otherwise] = arguments else {
					return Err(CmakeError::syntax("$<IF:cond,then,else> needs three arguments"));
				};
				Ok(if is_true_constant(condition) {
					then.clone()
				} else {
					otherwise.clone()
				})
			}
			"STREQUAL" => Ok(flag(arguments.len() == 2 && arguments[0] == arguments[1])),
			"EQUAL" => Ok(flag(
				arguments.len() == 2 && arguments[0].parse::<f64>().ok() == arguments[1].parse::<f64>().ok(),
			)),
			"IN_LIST" => {
				let [item, list] = arguments else {
					return Err(CmakeError::syntax("$<IN_LIST:item,list> needs two arguments"));
				};
				Ok(flag(split_list(list).contains(item)))
			}
			"VERSION_LESS" | "VERSION_GREATER" | "VERSION_EQUAL" | "VERSION_LESS_EQUAL" | "VERSION_GREATER_EQUAL" => {
				let [a, b] = arguments else {
					return Err(CmakeError::syntax(format!("$<{name}:a,b> needs two arguments")));
				};
				let ordering = compare_versions(a, b);
				Ok(flag(match name {
					"VERSION_LESS" => ordering.is_lt(),
					"VERSION_GREATER" => ordering.is_gt(),
					"VERSION_EQUAL" => ordering.is_eq(),
					"VERSION_LESS_EQUAL" => ordering.is_le(),
					_ => ordering.is_ge(),
				}))
			}
			"CONFIG" => Ok(self.config_matches(arguments, raw.is_some())),
			"C_COMPILER_ID" | "CXX_COMPILER_ID" => Ok(self.id_matches(arguments, &self.env.compiler_id, raw.is_some())),
			"C_COMPILER_VERSION" | "CXX_COMPILER_VERSION" => Ok(self.env.compiler_version.clone()),
			"COMPILE_LANGUAGE" | "LINK_LANGUAGE" => Ok(match raw {
				Some(_) => flag(arguments.iter().any(|language| language == self.language)),
				None => self.language.to_string(),
			}),
			"COMPILE_LANG_AND_ID" => {
				let (language, ids) = arguments
					.split_first()
					.ok_or_else(|| CmakeError::syntax("$<COMPILE_LANG_AND_ID:lang,ids...> needs a language"))?;
				Ok(flag(
					language == self.language && ids.iter().any(|id| id == &self.env.compiler_id),
				))
			}
			"PLATFORM_ID" => Ok(self.id_matches(arguments, &self.env.system_name, raw.is_some())),
			"BUILD_INTERFACE" | "BUILD_LOCAL_INTERFACE" => self.evaluate(raw.unwrap_or_default()),
			"INSTALL_INTERFACE" => Ok(String::new()),
			"LINK_ONLY" => Ok(if self.link_context {
				first().to_string()
			} else {
				String::new()
			}),
			"TARGET_EXISTS" => Ok(flag(self.project.has_target(first()))),
			"TARGET_NAME_IF_EXISTS" => Ok(if self.project.has_target(first()) {
				first().to_string()
			} else {
				String::new()
			}),
			"LOWER_CASE" => Ok(first().to_lowercase()),
			"UPPER_CASE" => Ok(first().to_uppercase()),
			"JOIN" => {
				let (list, glue) = (first(), arguments.get(1).map(String::as_str).unwrap_or_default());
				Ok(split_list(list).join(glue))
			}
			"REMOVE_DUPLICATES" => {
				let mut seen = Vec::new();
				for item in split_list(first()) {
					if !seen.contains(&item) {
						seen.push(item);
					}
				}
				Ok(join_list(&seen))
			}
			"TARGET_FILE" if self.artifacts => self.artifact_reference(first()),
			"TARGET_PROPERTY" => {
				let [target, property] = arguments else {
					return Err(CmakeError::syntax("$<TARGET_PROPERTY:target,property> needs two arguments"));
				};
				if !self.project.has_target(target) {
					return Err(CmakeError::evaluation(format!("$<TARGET_PROPERTY:{target}> names no target")));
				}
				Ok(self.project.property(target, property).unwrap_or_default())
			}
			"SEMICOLON" => Ok(";".to_string()),
			"COMMA" => Ok(",".to_string()),
			"ANGLE-R" => Ok(">".to_string()),
			other => Err(
				CmakeError::unsupported(format!("generator expression `$<{other}:...>` is not supported"))
					.with_help("expressions that need build outputs or properties of other targets are not evaluated"),
			),
		}
	}

	fn artifact_reference(&self, name: &str) -> Result<String> {
		let target = self
			.project
			.target(name)
			.ok_or_else(|| CmakeError::evaluation(format!("$<TARGET_FILE:{name}> names no target")))?;
		let produces_file = crate::usage::is_archive_target(target)
			|| (target.kind == crate::model::TargetKind::Executable && !target.imported);
		if !produces_file {
			return Err(CmakeError::unsupported(format!(
				"$<TARGET_FILE:{name}> needs the file of a {}, which is not supported",
				target.kind.name()
			))
			.with_help("only static libraries and executables that forge builds have a file that commands can consume"));
		}
		Ok(format!("{{artifact:{}}}", target.name))
	}

	fn config_matches(&self, arguments: &[String], has_argument: bool) -> String {
		let config = &self.env.build_type;
		if !has_argument {
			return config.clone();
		}
		let matched = arguments
			.iter()
			.flat_map(|value| split_list(value))
			.any(|candidate| candidate.eq_ignore_ascii_case(config));
		if matched { "1" } else { "0" }.to_string()
	}

	fn id_matches(&self, arguments: &[String], actual: &str, has_argument: bool) -> String {
		if !has_argument {
			return actual.to_string();
		}
		let matched = arguments
			.iter()
			.flat_map(|value| split_list(value))
			.any(|candidate| candidate == actual);
		if matched { "1" } else { "0" }.to_string()
	}
}

fn matching_close(text: &str) -> Option<usize> {
	let bytes = text.as_bytes();
	let mut depth = 1;
	let mut index = 0;
	while index < bytes.len() {
		if bytes[index] == b'$' && bytes.get(index + 1) == Some(&b'<') {
			depth += 1;
			index += 2;
			continue;
		}
		if bytes[index] == b'>' {
			depth -= 1;
			if depth == 0 {
				return Some(index);
			}
		}
		index += 1;
	}
	None
}

fn split_top_level(text: &str, separator: char) -> Option<(&str, &str)> {
	let mut depth = 0usize;
	let bytes = text.as_bytes();
	let mut index = 0;
	while index < bytes.len() {
		if bytes[index] == b'$' && bytes.get(index + 1) == Some(&b'<') {
			depth += 1;
			index += 2;
			continue;
		}
		if bytes[index] == b'>' && depth > 0 {
			depth -= 1;
		}
		if depth == 0 && bytes[index] as char == separator {
			return Some((&text[..index], &text[index + 1..]));
		}
		index += 1;
	}
	None
}

fn split_all_top_level(text: &str, separator: char) -> Vec<&str> {
	let mut parts = Vec::new();
	let mut rest = text;
	while let Some((head, tail)) = split_top_level(rest, separator) {
		parts.push(head);
		rest = tail;
	}
	parts.push(rest);
	parts
}

#[cfg(test)]
mod tests {
	use super::*;

	fn evaluate(text: &str, language: &str) -> Result<String> {
		let mut env = Environment::new(".");
		env.compiler_id = "GNU".to_string();
		env.build_type = "Release".to_string();
		let project = Project::default();
		Genex {
			env: &env,
			project: &project,
			language,
			link_context: false,
			artifacts: false,
		}
		.evaluate(text)
	}

	#[test]
	fn plain_text_passes_through() {
		assert_eq!(evaluate("-Wall", "CXX").unwrap(), "-Wall");
	}

	#[test]
	fn conditionals_select_their_content() {
		assert_eq!(evaluate("$<1:yes>", "CXX").unwrap(), "yes");
		assert_eq!(evaluate("$<0:yes>", "CXX").unwrap(), "");
		assert_eq!(evaluate("$<$<BOOL:ON>:-Werror>", "CXX").unwrap(), "-Werror");
		assert_eq!(evaluate("$<$<BOOL:OFF>:-Werror>", "CXX").unwrap(), "");
		assert_eq!(evaluate("$<IF:$<NOT:0>,a,b>", "CXX").unwrap(), "a");
	}

	#[test]
	fn compiler_config_and_language_queries_use_the_environment() {
		assert_eq!(
			evaluate("$<$<CXX_COMPILER_ID:GNU,Clang>:-fno-rtti>", "CXX").unwrap(),
			"-fno-rtti"
		);
		assert_eq!(evaluate("$<$<CXX_COMPILER_ID:MSVC>:/W4>", "CXX").unwrap(), "");
		assert_eq!(evaluate("$<$<CONFIG:Release>:-O3>", "CXX").unwrap(), "-O3");
		assert_eq!(evaluate("$<$<CONFIG:Debug>:-O0>", "CXX").unwrap(), "");
		assert_eq!(
			evaluate("$<$<COMPILE_LANGUAGE:CXX>:-fcoroutines>", "CXX").unwrap(),
			"-fcoroutines"
		);
		assert_eq!(evaluate("$<$<COMPILE_LANGUAGE:CXX>:-fcoroutines>", "C").unwrap(), "");
	}

	#[test]
	fn interface_wrappers_follow_the_build_tree_view() {
		assert_eq!(evaluate("$<BUILD_INTERFACE:/src/include>", "C").unwrap(), "/src/include");
		assert_eq!(evaluate("$<INSTALL_INTERFACE:include>", "C").unwrap(), "");
	}

	#[test]
	fn nested_expressions_and_separators_resolve() {
		assert_eq!(evaluate("$<JOIN:a;b;c,->", "C").unwrap(), "a-b-c");
		assert_eq!(evaluate("$<STREQUAL:$<LOWER_CASE:ABC>,abc>", "C").unwrap(), "1");
		assert_eq!(evaluate("pre-$<UPPER_CASE:x>-post", "C").unwrap(), "pre-X-post");
	}

	#[test]
	fn expressions_that_need_build_outputs_are_rejected_loudly() {
		let error = evaluate("$<TARGET_FILE:app>", "C").unwrap_err();
		assert!(error.message.contains("$<TARGET_FILE:...>"));
		assert!(evaluate("$<1:unclosed", "C").is_err());
	}
}
