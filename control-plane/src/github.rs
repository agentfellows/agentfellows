//! A GitHub client for a repository whose issues are an application's
//! work. It reads every issue with one GraphQL query, parent and "blocked by"
//! included, and writes only what the sync decides: a status comment, and
//! an issue closed or reopened. The token is a `Secret`, used only to set
//! the Authorization header; errors never hold it.

use agent_coffer::Secret;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

/// The repository work is written in: its owner and name, the API's
/// address (`https://api.github.com`, or a GitHub Enterprise server's),
/// and `author`, the login whose issues become work.
#[derive(Clone, Debug)]
pub struct Repo {
    pub owner: String,
    pub name: String,
    pub api_url: String,
    pub author: String,
}

/// One issue, as the sync needs it.
#[derive(Clone, Debug)]
pub struct Issue {
    pub number: i64,
    pub title: String,
    pub body: String,
    pub open: bool,
    /// `COMPLETED` or `NOT_PLANNED` once closed.
    pub state_reason: Option<String>,
    pub updated_at: DateTime<Utc>,
    pub author: String,
    pub labels: Vec<String>,
    pub parent: Option<i64>,
    pub blocked_by: Vec<i64>,
}

const QUERY: &str = "query($owner: String!, $name: String!, $after: String) {
  repository(owner: $owner, name: $name) {
    issues(first: 100, after: $after, orderBy: {field: CREATED_AT, direction: ASC}) {
      pageInfo { hasNextPage endCursor }
      nodes {
        number title body state stateReason updatedAt
        author { login }
        labels(first: 20) { nodes { name } }
        parent { number }
        blockedBy(first: 20) { nodes { number } }
        comments(first: 100) { nodes { databaseId body author { login } } }
      }
    }
  }
}";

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
    /// connector's check. Answers whether the token may
    /// also write, which the sync needs to comment and close issues.
    pub async fn check(&self, token: &Secret) -> Result<bool, String> {
        let url = format!("{}/repos/{}/{}", self.api_url, self.owner, self.name);
        let repo = self.send(token, self.http()?.get(url)).await?;
        Ok(repo["permissions"]["push"] == true)
    }

    /// Every issue in the repository, open and closed, oldest first, as
    /// GitHub's nodes: a broker may read them, and `issue_from`
    /// turns each into an `Issue` where the sync runs.
    pub async fn issue_nodes(&self, token: &Secret) -> Result<Vec<Value>, String> {
        let http = self.http()?;
        let mut all = Vec::new();
        let mut after: Option<String> = None;
        loop {
            let body = json!({
                "query": QUERY,
                "variables": { "owner": self.owner, "name": self.name, "after": after },
            });
            let answer = self
                .send(
                    token,
                    http.post(format!("{}/graphql", self.api_url)).json(&body),
                )
                .await?;
            if let Some(errors) = answer["errors"].as_array() {
                let first = errors[0]["message"].as_str().unwrap_or("an error");
                return Err(format!("github: {first}"));
            }
            let page = &answer["data"]["repository"]["issues"];
            all.extend(page["nodes"].as_array().cloned().unwrap_or_default());
            if page["pageInfo"]["hasNextPage"] != true {
                break;
            }
            after = page["pageInfo"]["endCursor"].as_str().map(String::from);
        }
        Ok(all)
    }

    /// Posts a comment on an issue. Returns its id.
    pub async fn comment(&self, token: &Secret, number: i64, body: &str) -> Result<i64, String> {
        let url = format!(
            "{}/repos/{}/{}/issues/{number}/comments",
            self.api_url, self.owner, self.name
        );
        let answer = self
            .send(token, self.http()?.post(url).json(&json!({ "body": body })))
            .await?;
        answer["id"]
            .as_i64()
            .ok_or_else(|| "github: a comment without an id".to_string())
    }

    /// Replaces the text of a comment the sync posted.
    pub async fn edit_comment(&self, token: &Secret, id: i64, body: &str) -> Result<(), String> {
        let url = format!(
            "{}/repos/{}/{}/issues/comments/{id}",
            self.api_url, self.owner, self.name
        );
        self.send(
            token,
            self.http()?.patch(url).json(&json!({ "body": body })),
        )
        .await?;
        Ok(())
    }

    /// Closes an issue as `completed` or `not_planned`, or reopens it.
    pub async fn set_state(
        &self,
        token: &Secret,
        number: i64,
        closed_as: Option<&str>,
    ) -> Result<(), String> {
        let url = format!(
            "{}/repos/{}/{}/issues/{number}",
            self.api_url, self.owner, self.name
        );
        let body = match closed_as {
            Some(reason) => json!({ "state": "closed", "state_reason": reason }),
            None => json!({ "state": "open" }),
        };
        self.send(token, self.http()?.patch(url).json(&body))
            .await?;
        Ok(())
    }
}

/// One issue, from the node GitHub answered.
pub fn issue_from(node: &Value) -> Result<Issue, String> {
    let names = |list: &Value, field: &str| -> Vec<Value> {
        list["nodes"]
            .as_array()
            .map(|n| n.iter().map(|x| x[field].clone()).collect())
            .unwrap_or_default()
    };
    let updated = node["updatedAt"].as_str().unwrap_or_default();
    Ok(Issue {
        number: node["number"]
            .as_i64()
            .ok_or("github: an issue without a number")?,
        title: node["title"].as_str().unwrap_or_default().to_string(),
        body: node["body"].as_str().unwrap_or_default().to_string(),
        open: node["state"] == "OPEN",
        state_reason: node["stateReason"].as_str().map(String::from),
        updated_at: DateTime::parse_from_rfc3339(updated)
            .map_err(|e| format!("github: an issue's time: {e}"))?
            .with_timezone(&Utc),
        author: node["author"]["login"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        labels: names(&node["labels"], "name")
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect(),
        parent: node["parent"]["number"].as_i64(),
        blocked_by: names(&node["blockedBy"], "number")
            .iter()
            .filter_map(Value::as_i64)
            .collect(),
    })
}
