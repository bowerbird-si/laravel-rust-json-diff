//! Laravel service provider registering [`crate::JsonDiffConfig`] and [`crate::JsonDiffService`].

use crate::config::JsonDiffConfig;
use crate::service::JsonDiffService;
use laravel::{
    config::{Config, Env},
    container::{Container, Registrar},
    foundation::ServiceProvider,
};

/// Registers [`JsonDiffConfig`] and the [`JsonDiffService`] singleton in a Laravel for Rust
/// application.
///
/// ```
/// use laravel::Application;
/// use laravel_rust_json_diff::JsonDiffServiceProvider;
///
/// let _builder = Application::configure().with_providers(|providers| {
///     providers.add(JsonDiffServiceProvider::new());
/// });
/// ```
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct JsonDiffServiceProvider;

impl JsonDiffServiceProvider {
    /// Creates a new `JsonDiffServiceProvider`.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl ServiceProvider for JsonDiffServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.singleton(|app: Container| async move {
            let config = app.config().section::<JsonDiffConfig>().clone();
            Ok(JsonDiffService::new(config))
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        app.config()
            .section::<JsonDiffConfig>()
            .validate()
            .map_err(|error| laravel::abort_with(500, error.to_string()))?;
        app.resolve::<JsonDiffService>().await?;
        Ok(())
    }
}
