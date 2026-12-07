use crate::error::{CmakeError, Result};
use crate::expand::join_list;

use super::Invocation;
use crate::interpreter::Interpreter;

pub fn set_property(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(3)?;
	let scope = invocation.args[0].as_str();
	let property_at = invocation
		.args
		.iter()
		.position(|word| word == "PROPERTY")
		.ok_or_else(|| CmakeError::evaluation("set_property needs PROPERTY <name> [values]"))?;

	let mut items: Vec<String> = invocation.args[1..property_at].to_vec();
	let append = items.iter().any(|word| word == "APPEND" || word == "APPEND_STRING");
	items.retain(|word| !matches!(word.as_str(), "APPEND" | "APPEND_STRING"));
	let name = invocation
		.args
		.get(property_at + 1)
		.ok_or_else(|| CmakeError::evaluation("set_property PROPERTY needs a name"))?;
	let values = &invocation.args[property_at + 2..];
	let value = join_list(values);

	match scope {
		"GLOBAL" => {
			let stored = interpreter.global_properties.entry(name.clone()).or_default();
			if append && !stored.is_empty() {
				stored.push(';');
			}
			if !append {
				stored.clear();
			}
			stored.push_str(&value);
		}
		"TARGET" => {
			for target in &items {
				interpreter.set_target_property(target, name, values, append)?;
			}
		}
		"SOURCE" => {
			for source in &items {
				interpreter.set_source_property(source, name, values)?;
			}
		}
		"DIRECTORY" | "TEST" | "CACHE" | "INSTALL" => interpreter.note_ignored(invocation),
		other => {
			return Err(CmakeError::unsupported(format!("set_property({other}) is not supported")));
		}
	}
	Ok(())
}

pub fn get_property(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(4)?;
	let variable = &invocation.args[0];
	let scope = invocation.args[1].as_str();
	let property_at = invocation
		.args
		.iter()
		.position(|word| word == "PROPERTY")
		.ok_or_else(|| CmakeError::evaluation("get_property needs PROPERTY <name>"))?;
	let name = invocation
		.args
		.get(property_at + 1)
		.ok_or_else(|| CmakeError::evaluation("get_property PROPERTY needs a name"))?;
	let item = invocation.args.get(2).filter(|_| property_at > 2);

	let value = match scope {
		"GLOBAL" => interpreter.global_property(name),
		"TARGET" => {
			let target = item.ok_or_else(|| CmakeError::evaluation("get_property(TARGET) needs a target"))?;
			interpreter.target_property(target, name)
		}
		"DIRECTORY" | "SOURCE" | "TEST" | "CACHE" | "VARIABLE" => None,
		other => {
			return Err(CmakeError::unsupported(format!("get_property({other}) is not supported")));
		}
	};

	match value {
		Some(text) => interpreter.vars.set(variable, text),
		None => interpreter.vars.unset(variable),
	}
	Ok(())
}

pub fn get_directory_property(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(2)?;
	let variable = &invocation.args[0];
	let property = invocation.args.last().expect("require(2) guarantees arguments");
	let value = match property.as_str() {
		"PARENT_DIRECTORY" => {
			let count = interpreter.directories.len();
			match count {
				0 | 1 => String::new(),
				_ => interpreter.absolute(&interpreter.directories[count - 2].source),
			}
		}
		"COMPILE_DEFINITIONS" => join_list(&interpreter.directory().state.definitions),
		"COMPILE_OPTIONS" => join_list(&interpreter.directory().state.options),
		other => {
			return Err(CmakeError::unsupported(format!(
				"get_directory_property({other}) is not supported"
			)));
		}
	};
	interpreter.vars.set(variable, value);
	Ok(())
}
