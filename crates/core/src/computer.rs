//! The boundary between deciding and doing.

use std::future::Future;
use std::pin::Pin;

use anyhow::Result;

use crate::action::Action;
use crate::safety::Target;

pub type Pending<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait Computer: Send + Sync {
    /// Do it, and describe what happened for the model.
    fn perform(&self, action: Action) -> Pending<'_, Result<String>>;
    /// What would this action touch? Used by the safety check.
    fn target(&self, action: &Action) -> Pending<'_, Target>;
}
