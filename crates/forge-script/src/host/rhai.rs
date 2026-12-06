use rhai::{Dynamic, EvalAltResult, Map};
use serde_json::Value as Json;

use super::data;

type FileReader = Box<dyn Fn(&str) -> Result<String, String>>;
type Globber = Box<dyn Fn(&str) -> Result<Vec<String>, String>>;

#[derive(Clone, Copy)]
pub enum CallStyle {
	Free,
	Method,
}

pub fn register_data(engine: &mut rhai::Engine) {
	engine.register_fn("json_decode", |text: &str| -> Result<Dynamic, Box<EvalAltResult>> {
		data::json_decode(text).map(json_to_dynamic).map_err(Into::into)
	});
	engine.register_fn("json_encode", |value: Dynamic| -> Result<String, Box<EvalAltResult>> {
		data::json_encode(&dynamic_to_json(value)?).map_err(Into::into)
	});
	engine.register_fn("toml_decode", |text: &str| -> Result<Map, Box<EvalAltResult>> {
		let table = data::toml_decode(text)?;
		let mut map = Map::new();
		for (key, value) in table {
			map.insert(key.into(), toml_to_dynamic(value)?);
		}
		Ok(map)
	});
}

pub fn register_workspace_files(engine: &mut rhai::Engine, read_file: FileReader, glob: Globber, style: CallStyle) {
	match style {
		CallStyle::Free => {
			engine.register_fn("read_file", move |path: &str| -> Result<String, Box<EvalAltResult>> {
				read_file(path).map_err(Into::into)
			});
			engine.register_fn("glob", move |pattern: &str| -> Result<rhai::Array, Box<EvalAltResult>> {
				Ok(glob(pattern)?.into_iter().map(Dynamic::from).collect())
			});
		}
		CallStyle::Method => {
			engine.register_fn(
				"read_file",
				move |_ctx: &mut Map, path: &str| -> Result<String, Box<EvalAltResult>> {
					read_file(path).map_err(Into::into)
				},
			);
			engine.register_fn(
				"glob",
				move |_ctx: &mut Map, pattern: &str| -> Result<rhai::Array, Box<EvalAltResult>> {
					Ok(glob(pattern)?.into_iter().map(Dynamic::from).collect())
				},
			);
		}
	}
}

pub fn dynamic_to_json(value: Dynamic) -> Result<Json, String> {
	if value.is::<rhai::Map>() {
		let map = value.cast::<rhai::Map>();
		return map
			.into_iter()
			.map(|(key, value)| Ok((key.to_string(), dynamic_to_json(value)?)))
			.collect::<Result<serde_json::Map<String, Json>, String>>()
			.map(Json::Object);
	}
	if value.is::<rhai::Array>() {
		return value
			.cast::<rhai::Array>()
			.into_iter()
			.map(dynamic_to_json)
			.collect::<Result<Vec<Json>, String>>()
			.map(Json::Array);
	}
	if value.is_unit() {
		return Ok(Json::Null);
	}
	if let Ok(text) = value.clone().into_string() {
		return Ok(Json::String(text));
	}
	if let Ok(flag) = value.as_bool() {
		return Ok(Json::Bool(flag));
	}
	if let Ok(integer) = value.as_int() {
		return Ok(Json::Number(integer.into()));
	}
	if let Ok(float) = value.as_float() {
		return serde_json::Number::from_f64(float)
			.map(Json::Number)
			.ok_or_else(|| "json_encode: number is not finite".to_string());
	}
	Err("json_encode: values must be strings, numbers, booleans, arrays, maps, or ()".to_string())
}

pub fn json_to_dynamic(value: serde_json::Value) -> Dynamic {
	match value {
		Json::Null => Dynamic::UNIT,
		Json::Bool(b) => Dynamic::from(b),
		Json::Number(n) => {
			if let Some(i) = n.as_i64() {
				Dynamic::from(i)
			} else {
				Dynamic::from(n.as_f64().unwrap_or_default())
			}
		}
		Json::String(s) => Dynamic::from(s),
		Json::Array(items) => Dynamic::from(items.into_iter().map(json_to_dynamic).collect::<rhai::Array>()),
		Json::Object(fields) => {
			let mut map = rhai::Map::new();
			for (k, v) in fields {
				map.insert(k.into(), json_to_dynamic(v));
			}
			Dynamic::from(map)
		}
	}
}

pub fn toml_to_dynamic(value: toml::Value) -> Result<Dynamic, String> {
	Ok(match value {
		toml::Value::String(s) => Dynamic::from(s),
		toml::Value::Integer(i) => Dynamic::from(i),
		toml::Value::Float(f) => Dynamic::from(f),
		toml::Value::Boolean(b) => Dynamic::from(b),
		toml::Value::Datetime(d) => Dynamic::from(d.to_string()),
		toml::Value::Array(arr) => {
			let items: Result<rhai::Array, String> = arr.into_iter().map(toml_to_dynamic).collect();
			Dynamic::from(items?)
		}
		toml::Value::Table(table) => {
			let mut map = Map::new();
			for (k, v) in table {
				map.insert(k.into(), toml_to_dynamic(v)?);
			}
			Dynamic::from(map)
		}
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn json_decode_maps_json_scalars_into_rhai() {
		let text = r#"{"rules": [{"logical-name": "math.core", "n": 2}], "ok": true}"#;
		let doc = json_to_dynamic(data::json_decode(text).unwrap());
		let map = doc.clone_cast::<Map>();
		assert_eq!(map.len(), 2);
		let rules = map["rules"].clone_cast::<rhai::Array>();
		assert_eq!(rules.len(), 1);
		let rule = rules[0].clone_cast::<Map>();
		assert_eq!(rule["logical-name"].to_string(), "math.core");
		assert_eq!(map["ok"].to_string(), "true");
		assert!(data::json_decode("not json").is_err());
	}

	#[test]
	fn json_encode_accepts_scalars_and_rejects_opaque_values() {
		assert!(dynamic_to_json(Dynamic::UNIT).is_ok());
		assert!(dynamic_to_json(Dynamic::from(1.5)).is_ok());
		assert!(dynamic_to_json(Dynamic::from(rhai::FnPtr::new("f").unwrap())).is_err());
	}

	#[test]
	fn toml_tables_keep_integer_and_string_types() {
		let table = data::toml_decode("name = \"demo\"\ncount = 3\n").unwrap();
		let map = toml_to_dynamic(toml::Value::Table(table)).unwrap().clone_cast::<Map>();
		assert_eq!(map["name"].clone().into_string().unwrap(), "demo");
		assert_eq!(map["count"].as_int().unwrap(), 3);
	}

	#[test]
	fn workspace_file_bindings_follow_the_requested_call_style() {
		let mut free = rhai::Engine::new();
		register_workspace_files(
			&mut free,
			Box::new(|path| Ok(format!("read:{path}"))),
			Box::new(|pattern| Ok(vec![pattern.to_string()])),
			CallStyle::Free,
		);
		assert_eq!(free.eval::<String>(r#"read_file("a")"#).unwrap(), "read:a");

		let mut method = rhai::Engine::new();
		register_workspace_files(
			&mut method,
			Box::new(|path| Ok(format!("read:{path}"))),
			Box::new(|pattern| Ok(vec![pattern.to_string()])),
			CallStyle::Method,
		);
		assert_eq!(
			method.eval::<String>(r#"let ctx = #{}; ctx.read_file("b")"#).unwrap(),
			"read:b"
		);
		assert!(method.eval::<String>(r#"read_file("b")"#).is_err());
	}
}
