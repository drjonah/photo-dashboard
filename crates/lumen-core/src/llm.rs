//! Local LLM hook. Implementation lands in a later change.

pub trait Llm {
    fn name(&self) -> &str;
    fn complete(&self, prompt: &str) -> crate::error::Result<String>;
}

pub struct NoLlm;

impl Llm for NoLlm {
    fn name(&self) -> &str {
        "none"
    }
    fn complete(&self, _prompt: &str) -> crate::error::Result<String> {
        Err(crate::error::Error::msg("Local LLM is not enabled in this build."))
    }
}
