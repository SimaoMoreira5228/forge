use forge_diagnostics::ForgeDiagnostic;

pub fn canonical(text: &str) -> Result<String, ForgeDiagnostic> {
	let mut doc: toml_edit::DocumentMut = text
		.parse()
		.map_err(|e| ForgeDiagnostic::error(101, format!("invalid TOML: {e}")))?;
	format_table(doc.as_table_mut());
	Ok(doc.to_string())
}

fn format_table(table: &mut toml_edit::Table) {
	table.fmt();
	for (_key, item) in table.iter_mut() {
		if let Some(inner) = item.as_table_mut() {
			format_table(inner);
		} else if let Some(inline) = item.as_inline_table_mut() {
			inline.fmt();
		}
		if let Some(array) = item.as_array_mut() {
			array.fmt();
		} else if let Some(value) = item.as_value_mut() {
			if let Some(array) = value.as_array_mut() {
				array.fmt();
			}
			value.decor_mut().clear();
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn normalizes_ragged_whitespace_and_is_idempotent() {
		let ugly = "[library.math]\nsrcs = [ \"a.c\" ]\nhdrs   =    [ \"b.h\" ]\n\n[binary.app]\ndeps=[\"math\"]\n\n[binary.app.target.\"os=linux\"]\ndefines     =      [ \"LINUX\" ]\n";
		let once = canonical(ugly).unwrap();
		assert_eq!(
			once,
			"[library.math]\nsrcs = [\"a.c\"]\nhdrs = [\"b.h\"]\n\n[binary.app]\ndeps = [\"math\"]\n\n[binary.app.target.\"os=linux\"]\ndefines = [\"LINUX\"]\n"
		);

		let twice = canonical(&once).unwrap();
		assert_eq!(once, twice);
	}

	#[test]
	fn already_canonical_is_untouched() {
		let clean = "[binary.app]\nsrcs = [\"main.c\"]\ncompiler = \"gcc\"\n";
		assert_eq!(canonical(clean).unwrap(), clean);
	}
}
