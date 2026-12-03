//! Running a flow: one iteration (or setup, or teardown) of its script for one user.

use super::*;

impl<'p> User<'p> {
    /// Runs one phase of the flow's script for this user, with its background branches beside
    /// it.
    pub async fn iteration(&self, flow: &'p JsFlow) -> Result<(), Abort> {
        self.with_branches(Box::pin(self.js_flow(flow, None))).await
    }
}
