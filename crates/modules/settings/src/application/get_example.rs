//! `GetExample`, the example use case.

use std::sync::Arc;

use crate::domain::errors::SettingsError;
use crate::ports::ExampleSource;

/// What `GetExample` answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetExampleOutput {
    pub text: String,
}

/// Reads the example's text from its source.
pub struct GetExample {
    source: Arc<dyn ExampleSource>,
}

impl GetExample {
    pub fn new(source: Arc<dyn ExampleSource>) -> Self {
        Self { source }
    }

    pub async fn execute(&self) -> Result<GetExampleOutput, SettingsError> {
        let text = self.source.text().await?;
        Ok(GetExampleOutput { text })
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use barras_kernel::AppError;

    use super::*;

    /// A source that answers its text, or fails when it has none.
    struct FixedSource(Option<&'static str>);

    #[async_trait]
    impl ExampleSource for FixedSource {
        async fn text(&self) -> Result<String, SettingsError> {
            self.0
                .map(str::to_owned)
                .ok_or_else(|| SettingsError::Unavailable("no text".into()))
        }
    }

    fn use_case(source: FixedSource) -> GetExample {
        GetExample::new(Arc::new(source))
    }

    #[tokio::test]
    async fn it_answers_the_text_of_its_source() {
        let output = use_case(FixedSource(Some("text"))).execute().await;
        assert_eq!(output.unwrap().text, "text");
    }

    #[tokio::test]
    async fn it_passes_on_the_failure_of_its_source() {
        let error = use_case(FixedSource(None)).execute().await.unwrap_err();
        assert_eq!(error.code(), "SETTINGS_UNAVAILABLE");
    }
}
