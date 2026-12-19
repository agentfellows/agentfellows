//! GitHub. Its actions are the `github` connector's, written as data in
//! agent-armory's catalogue and run by the broker's engine (RFC 0013);
//! here is what is not an action: checking a token against a repository.
//! The token is a `Secret`, used only to set the Authorization header;
//! errors never hold it.

use agent_coffer::Secret;
use serde_json::Value;

/// The repository a connection names: its owner and name, and the API's
/// address (`https://api.github.com`, or a GitHub Enterprise server's).
#[derive(Clone, Debug)]
pub struct Repo {
    pub owner: String,
    pub name: String,
    pub api_url: String,
}

/// The `User-Agent` GitHub requires on every request.
const USER_AGENT: &str = "agentfellows-control-plane";

impl Repo {
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    fn http(&self) -> Result<reqwest::Client, String> {
        reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .map_err(|e| format!("github: {e}"))
    }

    /// Sends one request with the token and reads the JSON answer. A
    /// status other than 2xx is an error with GitHub's message.
    async fn send(&self, token: &Secret, req: reqwest::RequestBuilder) -> Result<Value, String> {
        let resp = req
            .bearer_auth(token.expose())
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|e| format!("github: {}", e.without_url()))?;
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            let message = body["message"].as_str().unwrap_or("no message");
            return Err(format!("github: {status}: {message}"));
        }
        Ok(body)
    }

    /// Reads the repository with the token, to check it works: the
    /// connector's check. Answers whether the token may also write.
    pub async fn check(&self, token: &Secret) -> Result<bool, String> {
        let url = format!("{}/repos/{}/{}", self.api_url, self.owner, self.name);
        let repo = self.send(token, self.http()?.get(url)).await?;
        Ok(repo["permissions"]["push"] == true)
    }
}
