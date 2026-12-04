use crate::BrowserEngine;
use crate::desktop::{ApiTransport, ArdiaEngineApi, DesktopEngine};
use crate::error::{EngineError, EngineResult};
use crate::types::EngineBackend;

pub type WindowsEngine = DesktopEngine<ApiTransport>;

#[allow(clippy::missing_safety_doc)]
pub unsafe fn from_api(api: *const ArdiaEngineApi) -> EngineResult<WindowsEngine> {
    let engine = DesktopEngine::new(unsafe { ApiTransport::new(api, EngineBackend::Windows) }?)?;
    match engine.set_page_script(Some(crate::PAGE_SCRIPT)) {
        Ok(()) | Err(EngineError::Unsupported(_)) => Ok(engine),
        Err(error) => Err(error),
    }
}
