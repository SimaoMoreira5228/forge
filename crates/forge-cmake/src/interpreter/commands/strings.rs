use std::collections::HashMap;

use crate::error::{CmakeError, Result};
use crate::expand::join_list;

use super::lists::cmake_replacement;
use super::{Handler, Invocation};
use crate::interpreter::Interpreter;

pub fn register(table: &mut HashMap<&'static str, Handler>) {
	table.insert("string", string);
}

fn string(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(2)?;
	let subcommand = invocation.args[0].as_str();
	let rest = &invocation.args[1..];

	match subcommand {
		"LENGTH" => {
			let [input, output] = expect(rest, "LENGTH")?;
			interpreter.vars.set(output, input.chars().count().to_string());
		}
		"TOLOWER" => {
			let [input, output] = expect(rest, "TOLOWER")?;
			interpreter.vars.set(output, input.to_lowercase());
		}
		"TOUPPER" => {
			let [input, output] = expect(rest, "TOUPPER")?;
			interpreter.vars.set(output, input.to_uppercase());
		}
		"STRIP" => {
			let [input, output] = expect(rest, "STRIP")?;
			interpreter.vars.set(output, input.trim().to_string());
		}
		"APPEND" | "PREPEND" => {
			let (variable, values) = rest.split_first().expect("require(2) guarantees a variable");
			let existing = interpreter.vars.get(variable).unwrap_or_default().to_string();
			let addition = values.concat();
			let combined = if subcommand == "APPEND" {
				format!("{existing}{addition}")
			} else {
				format!("{addition}{existing}")
			};
			interpreter.vars.set(variable, combined);
		}
		"CONCAT" => {
			let (output, values) = rest.split_first().expect("require(2) guarantees an output");
			interpreter.vars.set(output, values.concat());
		}
		"JOIN" => {
			let (glue, remainder) = rest.split_first().expect("require(2) guarantees a separator");
			let (output, values) = remainder
				.split_first()
				.ok_or_else(|| CmakeError::evaluation("string(JOIN) needs an output variable"))?;
			interpreter.vars.set(output, values.join(glue));
		}
		"SUBSTRING" => substring(interpreter, rest)?,
		"REPLACE" => {
			let [needle, replacement, output, input @ ..] = rest else {
				return Err(wrong("REPLACE"));
			};
			interpreter
				.vars
				.set(output, input.concat().replace(needle.as_str(), replacement));
		}
		"FIND" => find(interpreter, rest)?,
		"COMPARE" => compare(interpreter, rest)?,
		"REGEX" => regex(interpreter, rest)?,
		"REPEAT" => {
			let [input, count, output] = expect(rest, "REPEAT")?;
			let count: usize = count
				.parse()
				.map_err(|_| CmakeError::evaluation("string(REPEAT) count must be a number"))?;
			interpreter.vars.set(output, input.repeat(count));
		}
		"MAKE_C_IDENTIFIER" => {
			let [input, output] = expect(rest, "MAKE_C_IDENTIFIER")?;
			interpreter.vars.set(output, make_c_identifier(input));
		}
		"MD5" | "SHA1" | "SHA224" | "SHA256" | "SHA384" | "SHA512" => {
			let [output, input] = expect(rest, subcommand)?;
			interpreter.vars.set(output, digest(subcommand, input));
		}
		other => {
			return Err(CmakeError::unsupported(format!("string({other}) is not supported")));
		}
	}
	Ok(())
}

fn digest(algorithm: &str, input: &str) -> String {
	use md5::Md5;
	use sha1::Sha1;
	use sha2::{Digest, Sha224, Sha256, Sha384, Sha512};

	let bytes = input.as_bytes();
	let raw: Vec<u8> = match algorithm {
		"MD5" => Md5::digest(bytes).to_vec(),
		"SHA1" => Sha1::digest(bytes).to_vec(),
		"SHA224" => Sha224::digest(bytes).to_vec(),
		"SHA256" => Sha256::digest(bytes).to_vec(),
		"SHA384" => Sha384::digest(bytes).to_vec(),
		_ => Sha512::digest(bytes).to_vec(),
	};
	raw.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn wrong(subcommand: &str) -> CmakeError {
	CmakeError::evaluation(format!("string({subcommand}) has the wrong number of arguments"))
}

fn expect<'a, const N: usize>(arguments: &'a [String], subcommand: &str) -> Result<&'a [String; N]> {
	arguments.try_into().map_err(|_| wrong(subcommand))
}

fn substring(interpreter: &mut Interpreter, rest: &[String]) -> Result<()> {
	let [input, begin, length, output] = expect(rest, "SUBSTRING")?;
	let chars: Vec<char> = input.chars().collect();
	let begin: usize = begin
		.parse()
		.map_err(|_| CmakeError::evaluation("string(SUBSTRING) begin must be a number"))?;
	let length: i64 = length
		.parse()
		.map_err(|_| CmakeError::evaluation("string(SUBSTRING) length must be a number"))?;
	let begin = begin.min(chars.len());
	let end = if length < 0 {
		chars.len()
	} else {
		(begin + length as usize).min(chars.len())
	};
	interpreter.vars.set(output, chars[begin..end].iter().collect::<String>());
	Ok(())
}

fn find(interpreter: &mut Interpreter, rest: &[String]) -> Result<()> {
	let [input, needle, output, flags @ ..] = rest else {
		return Err(wrong("FIND"));
	};
	let reverse = flags.iter().any(|flag| flag == "REVERSE");
	let position = if reverse {
		input.rfind(needle.as_str())
	} else {
		input.find(needle.as_str())
	};
	interpreter
		.vars
		.set(output, position.map_or("-1".to_string(), |p| p.to_string()));
	Ok(())
}

fn compare(interpreter: &mut Interpreter, rest: &[String]) -> Result<()> {
	let [operation, a, b, output] = expect(rest, "COMPARE")?;
	let result = match operation.as_str() {
		"EQUAL" => a == b,
		"NOTEQUAL" => a != b,
		"LESS" => a < b,
		"GREATER" => a > b,
		"LESS_EQUAL" => a <= b,
		"GREATER_EQUAL" => a >= b,
		other => return Err(CmakeError::unsupported(format!("string(COMPARE {other}) is not supported"))),
	};
	interpreter.vars.set(output, if result { "1" } else { "0" });
	Ok(())
}

fn regex(interpreter: &mut Interpreter, rest: &[String]) -> Result<()> {
	let (mode, arguments) = rest.split_first().ok_or_else(|| wrong("REGEX"))?;
	match mode.as_str() {
		"MATCH" => {
			let [pattern, output, input @ ..] = arguments else {
				return Err(wrong("REGEX MATCH"));
			};
			let regex = crate::pattern::compile(pattern)?;
			let text = input.concat();
			match regex.captures(&text) {
				Some(captures) => {
					let groups: Vec<String> = captures
						.iter()
						.map(|group| group.map(|m| m.as_str().to_string()).unwrap_or_default())
						.collect();
					interpreter.vars.set(output, groups[0].clone());
					for (index, group) in groups.iter().enumerate() {
						interpreter.vars.set(&format!("CMAKE_MATCH_{index}"), group.clone());
					}
					interpreter.vars.set("CMAKE_MATCH_COUNT", (groups.len() - 1).to_string());
				}
				None => interpreter.vars.set(output, ""),
			}
		}
		"MATCHALL" => {
			let [pattern, output, input @ ..] = arguments else {
				return Err(wrong("REGEX MATCHALL"));
			};
			let regex = crate::pattern::compile(pattern)?;
			let text = input.concat();
			let matches: Vec<String> = regex.find_iter(&text).map(|m| m.as_str().to_string()).collect();
			interpreter.vars.set(output, join_list(&matches));
		}
		"REPLACE" => {
			let [pattern, replacement, output, input @ ..] = arguments else {
				return Err(wrong("REGEX REPLACE"));
			};
			let regex = crate::pattern::compile(pattern)?;
			let text = input.concat();
			interpreter.vars.set(
				output,
				regex.replace_all(&text, cmake_replacement(replacement).as_str()).into_owned(),
			);
		}
		other => {
			return Err(CmakeError::unsupported(format!("string(REGEX {other}) is not supported")));
		}
	}
	Ok(())
}

fn make_c_identifier(input: &str) -> String {
	let mut identifier: String = input
		.chars()
		.map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
		.collect();
	if identifier.chars().next().is_some_and(|ch| ch.is_ascii_digit()) {
		identifier.insert(0, '_');
	}
	identifier
}
