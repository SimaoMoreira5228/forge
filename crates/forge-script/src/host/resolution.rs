use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use forge_diagnostics::ForgeDiagnostic;

pub const UNRESOLVED_FETCH: &str = "forge:unresolved-fetch";

#[derive(Clone, Default)]
pub struct ResolutionContext {
	pub resolving: bool,
	pub bytes: BTreeMap<String, String>,
	pub requested: Rc<RefCell<Vec<String>>>,
	pub scratch: Rc<RefCell<BTreeMap<String, String>>>,
	pub selected: Rc<RefCell<BTreeMap<String, String>>>,
	pub conflict: String,
}

pub fn unresolved_fetch(error: &ForgeDiagnostic) -> bool {
	error.message.contains(UNRESOLVED_FETCH)
}
