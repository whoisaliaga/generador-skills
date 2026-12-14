//! Adapt the existing engines (which take an `ask: impl Fn(&str,&str) -> Result<String,String>`)
//! to the classified [`EngineError`] the API needs, without ever exposing a secret: the engine
//! error text is provider text only.
use crate::web::engine::EngineError;
use crate::web::http::ApiError;
use std::cell::RefCell;

/// Run `run` with an asker backed by `ask`; the first classified failure is preserved so the
/// response can be `503 not_configured`, `502 provider_error` or `500 internal`.
pub fn run_engine<T>(
    run: impl FnOnce(&dyn Fn(&str, &str) -> Result<String, String>) -> Result<T, String>,
    ask: &dyn Fn(&str, &str) -> Result<String, EngineError>,
) -> Result<T, ApiError> {
    let captured: RefCell<Option<EngineError>> = RefCell::new(None);
    let wrapper = |system: &str, user: &str| match ask(system, user) {
        Ok(reply) => Ok(reply),
        Err(e) => {
            *captured.borrow_mut() = Some(e.clone());
            Err(e.message().to_string())
        }
    };
    match run(&wrapper) {
        Ok(value) => Ok(value),
        Err(message) => {
            let error = captured
                .into_inner()
                .unwrap_or(EngineError::Provider(message));
            Err(error.into_api())
        }
    }
}
