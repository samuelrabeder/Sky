use std::sync::Arc;

use crate::{Provider, ProviderError, ProviderInfo};

/// Ordered set of configured providers, addressed by [`ProviderInfo::id`].
#[derive(Default, Clone)]
pub struct ProviderRegistry {
    providers: Vec<Arc<dyn Provider>>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a provider. A provider with the same id is replaced in place.
    pub fn register(&mut self, provider: Arc<dyn Provider>) {
        let id = provider.info().id;
        match self.providers.iter().position(|p| p.info().id == id) {
            Some(i) => self.providers[i] = provider,
            None => self.providers.push(provider),
        }
    }

    /// Removes the provider with `id`. Returns whether it was registered.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.providers.len();
        self.providers.retain(|p| p.info().id != id);
        self.providers.len() != before
    }

    pub fn get(&self, id: &str) -> Result<Arc<dyn Provider>, ProviderError> {
        self.providers
            .iter()
            .find(|p| p.info().id == id)
            .cloned()
            .ok_or_else(|| ProviderError::UnknownProvider(id.to_owned()))
    }

    pub fn list(&self) -> Vec<ProviderInfo> {
        self.providers.iter().map(|p| p.info()).collect()
    }
}
