use std::ffi::c_char;

use serde_json::Value;

use super::{call_json, ensure_bridge_host, ffi};
use crate::error::{EngineError, EngineResult};
pub use crate::menu::*;

impl MenuBar {
    pub fn install(&self) -> EngineResult<()> {
        ensure_bridge_host()?;
        call_json(
            |json: *const c_char, _| unsafe { ffi::ardia_bridge_menu_install(json) },
            self,
            false,
            || EngineError::NotStarted,
        )
        .map(|_| ())
    }

    pub fn build_and_describe(&self) -> EngineResult<Value> {
        call_json(
            |json: *const c_char, out| unsafe { ffi::ardia_bridge_menu_build_describe(json, out) },
            self,
            false,
            || EngineError::NotStarted,
        )
    }
}
