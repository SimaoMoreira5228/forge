pub fn json_decode(text: &str) -> Result<serde_json::Value, String> {
	serde_json::from_str(text).map_err(|e| format!("json_decode: {e}"))
}

pub fn json_encode(value: &serde_json::Value) -> Result<String, String> {
	serde_json::to_string(value).map_err(|e| format!("json_encode: {e}"))
}

pub fn toml_decode(text: &str) -> Result<toml::Table, String> {
	let value: toml::Value = toml::from_str(text).map_err(|e| format!("toml_decode: {e}"))?;
	match value {
		toml::Value::Table(table) => Ok(table),
		_ => Err("toml top level must be a table".to_string()),
	}
}
