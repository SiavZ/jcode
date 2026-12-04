//! Purpose: send correlated reasoning and service tier settings to the server.
use super::*;

impl RemoteConnection {
    pub async fn set_reasoning_effort(&mut self, effort: &str) -> Result<u64> {
        let id = self.next_request_id;
        let request = Request::SetReasoningEffort {
            id: self.next_request_id,
            effort: effort.to_string(),
            target_session_id: None,
        };
        self.next_request_id += 1;
        self.send_request(request).await?;
        Ok(id)
    }
    pub async fn set_service_tier(&mut self, service_tier: &str) -> Result<()> {
        let request = Request::SetServiceTier {
            id: self.next_request_id,
            service_tier: service_tier.to_string(),
        };
        self.next_request_id += 1;
        self.send_request(request).await
    }
}
