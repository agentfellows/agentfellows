//! A connector's manifest and a provider's sign-in, as read from their
//! TOML files, and the check every manifest passes before it is used.
//!
//! A manifest says what an action sends and keeps; it never says how a key
//! is sent. That is the provider's, applied by the transport alone, so no
//! manifest can put a key anywhere but where its provider says.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::template::{self, Reference};

/// How a service is signed in to: one per service, shared by every
/// connector of it.
// Not `deny_unknown_fields`: serde cannot have it with a flattened enum.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Provider {
    pub name: String,
    pub title: String,
    #[serde(flatten)]
    pub sign_in: SignIn,
}

/// Where a provider's key goes on each request.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SignIn {
    /// `Authorization: Bearer <key>`.
    Bearer,
    /// A native connector's program signs in its own way.
    Native,
    /// OAuth 2's authorization code, with PKCE and refresh: a person
    /// approves on the service's own page, and the tokens it returns are
    /// sent as a bearer token.
    #[serde(rename = "oauth2")]
    OAuth2(OAuth2),
    /// The key in a header of the provider's naming, after a fixed
    /// `prefix` when the service wants one, as `Authorization: Key <key>`.
    ApiKey {
        header: String,
        #[serde(default)]
        prefix: String,
    },
    /// The key as a query parameter, for services that take nothing else.
    QueryKey { parameter: String },
}

/// Where a service's OAuth 2 sign-in happens.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct OAuth2 {
    /// The service's page a person approves on.
    pub authorize: String,
    /// Where a code, or a refresh token, is exchanged for tokens.
    pub token: String,
    /// Where tokens are revoked when a connection is removed.
    #[serde(default)]
    pub revoke: Option<String>,
    /// Extra parameters on the approval page's address, such as Google's
    /// `access_type = "offline"` for a refresh token.
    #[serde(default)]
    pub extra_authorize: BTreeMap<String, String>,
    /// The server the tokens are for (RFC 8707), sent with the approval
    /// and every exchange, as MCP's servers ask; none for a service that
    /// takes none.
    #[serde(default)]
    pub resource: Option<String>,
}

/// A provider file: one `[provider]` table.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProviderFile {
    provider: Provider,
}

impl Provider {
    pub fn parse(toml_text: &str) -> Result<Provider, String> {
        toml::from_str::<ProviderFile>(toml_text)
            .map(|f| f.provider)
            .map_err(|e| format!("a provider file: {e}"))
    }
}

/// A connector: the service's hosts and settings, and its actions.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub connector: Header,
    #[serde(default, rename = "setting")]
    pub settings: Vec<Setting>,
    #[serde(default, rename = "action")]
    pub actions: Vec<Action>,
    /// Recorded exchanges the engine is tested against.
    #[serde(default, rename = "test")]
    pub tests: Vec<Recording>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub name: String,
    pub title: String,
    /// What kind of service it is, such as `documents`, `social`,
    /// `developer` or `search`: how an application groups its actions for
    /// people.
    #[serde(default)]
    pub category: Option<String>,
    /// `http`, run by the engine, or `native`, run by a program's own code
    /// where a file cannot say what an action does; native connectors keep
    /// the rest of the manifest.
    #[serde(default)]
    pub kind: Kind,
    /// The piece an `activepieces` connector runs.
    #[serde(default)]
    pub piece: Option<Piece>,
    /// Any one of the keys is enough, the first set used: one engine or
    /// another. Otherwise it needs every one.
    #[serde(default)]
    pub one_key: bool,
    /// The provider it signs in with, by name.
    pub provider: String,
    /// The keys it takes, by the names they are stored under. An OAuth 2
    /// connector's one is its tokens, set only by signing in; the app it
    /// signs in to is its provider's sign-in app.
    pub secrets: Vec<String>,
    /// The scopes an OAuth 2 connector asks for: the least its actions
    /// need.
    #[serde(default)]
    pub scopes: Vec<String>,
    /// The only hosts a request may go to, unless a person set the base.
    /// A native connector's say where its program goes, in words.
    pub hosts: Vec<String>,
    /// Where every path is joined to; none for a native connector.
    #[serde(default)]
    pub base: String,
    /// A setting that replaces `base`, such as an Enterprise server's
    /// address. It must be one only a person may set (`sends_key`).
    #[serde(default)]
    pub base_setting: Option<String>,
    /// Headers on every request, never a key.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub errors: Errors,
    pub limits: Limits,
    /// What the engine does once a person has signed in, for an OAuth 2
    /// connector: such as making the folder its actions are kept to.
    #[serde(default)]
    pub after_sign_in: Option<AfterSignIn>,
    /// A sign-in that also chooses a place at the service, on the
    /// service's own page, such as Google's picker choosing a folder: the
    /// place chosen is kept as a setting, in place of the one
    /// `after_sign_in` makes.
    #[serde(default)]
    pub pick: Option<Pick>,
    /// How a file another connection made is saved into this one (RFC
    /// 0019 step 2), such as an upload into a Drive folder.
    #[serde(default)]
    pub saves: Option<Saves>,
    /// How what changed at the service since a token is listed (RFC
    /// 0020), so a copy of its files is brought up to date without
    /// reading them all.
    #[serde(default)]
    pub changes: Option<Changes>,
}

/// Saving a file into the connection: one request whose body is the
/// request's JSON, the file's metadata, followed by the file's bytes, as
/// `multipart/related` (Google's uploads). `{{input.name}}` and
/// `{{input.type}}` are the file's name and type.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Saves {
    pub request: Request,
    /// The settings it needs set, or nothing is sent: a folder left unset
    /// must not mean the top of the account.
    pub needs: Vec<String>,
    /// What the saved file is answered with, as JSON pointers into the
    /// service's answer, each kept under its last segment: its id, its
    /// address.
    #[serde(default)]
    pub keep: Vec<String>,
}

/// Listing what changed since a token. `start` answers the token to begin
/// from; `list` is asked with `{{input.token}}` and answers the changes,
/// then either the next page's token or the token to keep for next time.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    pub start: Request,
    /// A JSON pointer to the token in `start`'s answer.
    pub start_token: String,
    pub list: Request,
    /// A JSON pointer to the list of changes in each page.
    pub items: String,
    /// A JSON pointer to the next page's token, when there is one.
    pub next: String,
    /// A JSON pointer to the token to keep, on the last page.
    pub done: String,
    /// What is kept of each change: a name and a JSON pointer in it.
    pub keep: BTreeMap<String, String>,
    /// The most pages read in one listing: more means starting again.
    pub max_pages: u32,
}

/// How a sign-in chooses a place (RFC 0016 in the control plane): the
/// approval page's extra query, and the parameter the service sends the
/// person back with, whose first value fills the setting.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Pick {
    pub setting: String,
    pub query: BTreeMap<String, String>,
    pub returned: String,
}

/// The approval page's own parameters, which a pick never sets.
const OAUTH_PARAMETERS: &[&str] = &[
    "response_type",
    "client_id",
    "redirect_uri",
    "scope",
    "state",
    "code_challenge",
    "code_challenge_method",
];

/// A request made once a person signs in, while the setting it fills is
/// not set yet, its answer kept as that setting: a place of the
/// connection's own at the service, made with the access just granted.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AfterSignIn {
    pub setting: String,
    pub request: Request,
    /// A JSON pointer to the value kept, in the answer.
    pub from: String,
}

/// A guardrail an action passes before its request is sent. The engine
/// asks the service (a GET, with the same rules as any request) and finds
/// what the check names in the answer, such as a file's folders including
/// the connection's folder; otherwise the action is refused. A check that
/// cannot be made refuses too.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub request: Request,
    /// A JSON pointer in the answer: a list that must include the value,
    /// or a value that must equal it.
    pub at: String,
    /// The value: a template, such as `{{setting.folder}}`.
    pub includes: String,
    /// Why it is refused, as the agent is told.
    pub refuse: String,
}

/// Where a service says what went wrong.
/// Who runs a connector's actions.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Http,
    Native,
    /// An Activepieces piece, run by [`crate::pieces`] in a sandbox whose
    /// only way out is the broker's proxy (control-plane RFC 0070, step 5).
    Activepieces,
}

/// The Activepieces piece an `activepieces` connector runs.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Piece {
    /// Its package, such as `@activepieces/piece-slack`.
    pub package: String,
    /// The exact version run, so the code is the code a person chose.
    pub version: String,
    /// How the piece is given its sign-in: the stand-in token, in the
    /// shape the piece's own sign-in takes.
    pub auth: PieceAuth,
}

/// The shapes of a piece's sign-in the adaptor fills with the stand-in
/// token.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PieceAuth {
    /// A secret text: the token alone.
    SecretText,
    /// OAuth 2: the token as `access_token`.
    #[serde(rename = "oauth2")]
    OAuth2,
    /// Custom fields: the token in the field named.
    Custom(String),
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Errors {
    /// A JSON pointer to the message in an answer whose status is not 2xx.
    #[serde(default)]
    pub message: Option<String>,
    /// A JSON pointer to a message that means failure even with a 2xx
    /// status, as GraphQL's `errors` do.
    #[serde(default)]
    pub in_body: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub per_minute: i64,
    pub per_day: i64,
}

/// One setting a connection takes that is not a secret.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default: Option<String>,
    /// It says where the key is sent, so only a person may set it.
    #[serde(default)]
    pub sends_key: bool,
    /// It keeps actions to a place, such as a folder an action's check
    /// names, so only a person may change it.
    #[serde(default)]
    pub guards: bool,
    /// The value's parts, split at `/`, each named: `owner/name` gives
    /// `setting.repo.owner` and `setting.repo.name`.
    #[serde(default)]
    pub parts: Vec<String>,
}

/// What an action can do.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// It looks and changes nothing.
    Read,
    /// It changes something.
    Write,
    /// It deletes, or cannot be undone.
    Destructive,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub name: String,
    /// Words for people.
    pub about: String,
    /// Words for the model.
    pub description: String,
    pub level: Level,
    /// Its answers carry text from strangers.
    #[serde(default)]
    pub outside: bool,
    /// A call waits for a person whatever the project says, as a public
    /// post does.
    #[serde(default)]
    pub ask_first: bool,
    /// It uses the connection's key; one that does not, such as reading a
    /// public page, needs no grant.
    #[serde(default = "yes")]
    pub uses_key: bool,
    /// What it does reaches people outside the project, as a post, an
    /// email or a comment on a public page does, and cannot be taken back
    /// once they have seen it (RFC 0057).
    #[serde(default)]
    pub public: bool,
    /// JSON Schema of its input.
    pub input: Value,
    /// What the engine sends; none for a native connector's action.
    #[serde(default)]
    pub request: Option<Request>,
    #[serde(default)]
    pub paging: Option<Paging>,
    #[serde(default)]
    pub answer: Answer,
    /// Settings it cannot run without, beyond the connector's required
    /// ones: a setting that keeps it to a place, missing, refuses it.
    #[serde(default)]
    pub needs: Vec<String>,
    /// Guardrails passed before its request, in order.
    #[serde(default, rename = "check")]
    pub checks: Vec<Check>,
    /// Its answer is a file, or files, saved where the connection's
    /// `save_to` says (RFC 0019).
    #[serde(default)]
    pub file: Option<FileAnswer>,
    /// How long it may wait for the service, beyond the usual 20 seconds,
    /// for a service that makes something: at most 300.
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// For an `activepieces` connector: the piece's own name for the
    /// action it runs.
    #[serde(default)]
    pub piece_action: Option<String>,
    /// For an `activepieces` connector: the piece's inputs, as a template
    /// filled from the input and the settings, so a setting can fix one,
    /// such as the channel a message goes to.
    #[serde(default)]
    pub props: Option<Value>,
}

/// The most a file may be, whatever a manifest says.
pub const MAX_FILE_BYTES: usize = 64 << 20;

/// Where an action's file is in what the service answered (RFC 0019).
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FileAnswer {
    pub from: FileFrom,
    /// The file's type, for `body`: such as `audio/mpeg`. A data URI says
    /// its own.
    #[serde(default, rename = "type")]
    pub content_type: Option<String>,
    /// For `data_uri`: a JSON pointer to a list of items, or one item.
    #[serde(default)]
    pub at: Option<String>,
    /// For `data_uri`: the field of each item holding the data URI, taken
    /// out of the answer once read.
    #[serde(default)]
    pub field: Option<String>,
    /// The most bytes read: the file, or for `data_uri` the whole answer.
    pub max_bytes: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FileFrom {
    /// The whole answer is the file.
    Body,
    /// Items in a JSON answer hold files as `data:<type>;base64,<bytes>`.
    DataUri,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub method: Method,
    /// Another base for this action, one of the connector's hosts, for a
    /// service whose APIs live on more than one host.
    #[serde(default)]
    pub base: Option<String>,
    /// Joined to the base; each template in it fills one encoded segment.
    pub path: String,
    #[serde(default)]
    pub query: BTreeMap<String, String>,
    /// A JSON body, as a template.
    #[serde(default)]
    pub json: Option<Value>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
        }
    }
}

/// Following a cursor: `{{page.cursor}}` in the request is the last
/// answer's cursor, absent on the first page.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Paging {
    /// A JSON pointer to the next page's cursor.
    pub cursor: String,
    /// A JSON pointer to whether there is a next page.
    pub more: String,
    pub max_pages: u32,
}

/// What an action answers, cut from what the service said.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    /// A JSON pointer to a list, gathered across pages; empty when the
    /// answer is the list itself.
    #[serde(default)]
    pub items: Option<String>,
    /// The name the list is answered under.
    #[serde(default, rename = "as")]
    pub list_as: Option<String>,
    /// The fields kept, as JSON pointers, of each item or of the answer;
    /// each kept under its last segment.
    #[serde(default)]
    pub keep: Vec<String>,
    /// An answer built from the input and the service's answer
    /// (`{{answer.id}}`), for services that answer more than is wanted.
    #[serde(default)]
    pub json: Option<Value>,
    /// The most bytes of the service's answer read.
    #[serde(default = "default_max_bytes")]
    pub max_bytes: usize,
}

fn yes() -> bool {
    true
}

pub(crate) fn default_max_bytes() -> usize {
    4 << 20
}

// By hand: an action with no `answer` table takes the same limit as one
// that leaves `max_bytes` out.
impl Default for Answer {
    fn default() -> Answer {
        Answer {
            items: None,
            list_as: None,
            keep: Vec::new(),
            json: None,
            max_bytes: default_max_bytes(),
        }
    }
}

/// A recorded call: the input, every exchange the engine must make, and
/// what the action must answer.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Recording {
    pub action: String,
    /// Its request or answer was made from the API description's schemas,
    /// with no example of the service's own (RFC 0059): it proves less.
    #[serde(default)]
    pub made_up: bool,
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
    pub input: Value,
    /// None when the action is refused before anything is sent.
    #[serde(default, rename = "exchange")]
    pub exchanges: Vec<Exchange>,
    /// The answer, or `{ error = "words it contains" }`.
    pub expect: Value,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Exchange {
    pub method: Method,
    pub url: String,
    #[serde(default)]
    pub json: Option<Value>,
    pub status: u16,
    #[serde(default)]
    pub answer: Value,
    /// An answer that is a file, its bytes in base64 (RFC 0019).
    #[serde(default)]
    pub answer_base64: Option<String>,
}

impl Manifest {
    /// Reads a manifest. It is not usable until `check` passes.
    pub fn parse(toml_text: &str) -> Result<Manifest, String> {
        toml::from_str(toml_text).map_err(|e| format!("a connector file: {e}"))
    }

    /// The action named `name`, without the connector's prefix.
    pub fn action(&self, name: &str) -> Option<&Action> {
        self.actions.iter().find(|a| a.name == name)
    }

    /// The setting named `name`.
    pub fn setting(&self, name: &str) -> Option<&Setting> {
        self.settings.iter().find(|s| s.name == name)
    }

    /// Every problem with the manifest, against its provider; none means
    /// it may be used.
    pub fn check(&self, provider: &Provider) -> Vec<String> {
        let mut problems = Vec::new();
        let c = &self.connector;
        if !valid_name(&c.name) {
            problems.push(format!(
                "the name {:?} is lower-case letters, digits and _",
                c.name
            ));
        }
        if let Some(cat) = &c.category
            && !valid_name(cat)
        {
            problems.push(format!(
                "the category {cat:?} is lower-case letters, digits and _"
            ));
        }
        if c.provider != provider.name {
            problems.push(format!(
                "it signs in with {}, not {}",
                c.provider, provider.name
            ));
        }
        if c.kind == Kind::Native {
            self.check_native(provider, &mut problems);
            return problems;
        }
        if c.kind == Kind::Activepieces {
            self.check_piece(provider, &mut problems);
            return problems;
        }
        let oauth = matches!(provider.sign_in, SignIn::OAuth2(_));
        if c.secrets.len() != 1 || c.one_key {
            problems.push(if oauth {
                // The app signed in to is the provider's, set once for the
                // deployment or the project, never a connection's.
                "it takes one key, its tokens".into()
            } else {
                "it takes one key, which its provider sends".into()
            });
        }
        if oauth && c.scopes.is_empty() {
            problems.push("an OAuth 2 connector asks for its scopes".into());
        }
        match base_host(&c.base) {
            Some(host) if c.hosts.contains(&host) => {}
            Some(host) => problems.push(format!("its base's host {host} is not one of its hosts")),
            None => problems.push(format!("its base {:?} is not an https address", c.base)),
        }
        if let Some(name) = &c.base_setting {
            match self.setting(name) {
                Some(s) if s.sends_key => {}
                Some(_) => problems.push(format!(
                    "the setting {name} replaces the base, so only a person may set it: sends_key"
                )),
                None => problems.push(format!("the base setting {name} is not a setting")),
            }
        }
        if let Some(after) = &c.after_sign_in {
            if !oauth {
                problems.push("only an OAuth 2 connector does something after sign-in".into());
            }
            if self.setting(&after.setting).is_none() {
                problems.push(format!(
                    "after sign-in fills {}, which is not a setting",
                    after.setting
                ));
            }
            let none = BTreeSet::new();
            let scope = Scope {
                input: &none,
                manifest: self,
                page: false,
                answer: false,
            };
            let at = |what: &str| format!("after sign-in: {what}");
            self.check_request(&after.request, &scope, &at, &mut problems);
            check_pointer(&after.from, "after sign-in's value", &mut problems);
        }
        if let Some(saves) = &c.saves {
            let file: BTreeSet<String> = ["name", "type"].map(String::from).into();
            let scope = Scope {
                input: &file,
                manifest: self,
                page: false,
                answer: false,
            };
            let at = |what: &str| format!("saving a file: {what}");
            self.check_request(&saves.request, &scope, &at, &mut problems);
            if saves.request.method == Method::Get || saves.request.json.is_none() {
                problems.push(at("it sends the file's metadata as JSON, not with GET"));
            }
            for p in &saves.keep {
                check_pointer(p, "a kept field of a saved file", &mut problems);
            }
            for n in &saves.needs {
                if self.setting(n).is_none() {
                    problems.push(at(&format!("it needs {n}, which is not a setting")));
                }
            }
        }
        if let Some(ch) = &c.changes {
            let none = BTreeSet::new();
            let token: BTreeSet<String> = ["token".to_string()].into();
            let (start, list) = (
                Scope {
                    input: &none,
                    manifest: self,
                    page: false,
                    answer: false,
                },
                Scope {
                    input: &token,
                    manifest: self,
                    page: false,
                    answer: false,
                },
            );
            let at = |what: &str| format!("listing changes: {what}");
            self.check_request(&ch.start, &start, &at, &mut problems);
            self.check_request(&ch.list, &list, &at, &mut problems);
            if ch.start.method != Method::Get || ch.list.method != Method::Get {
                problems.push(at("it only reads: GET"));
            }
            for p in [&ch.start_token, &ch.items, &ch.next, &ch.done] {
                check_pointer(p, "a pointer of listing changes", &mut problems);
            }
            for (name, p) in &ch.keep {
                if !valid_name(name) {
                    problems.push(at(&format!("{name:?} is not a name to keep a field under")));
                }
                check_pointer(p, "a kept field of a change", &mut problems);
            }
            if !(1..=100).contains(&ch.max_pages) {
                problems.push(at("it reads 1 to 100 pages"));
            }
        }
        if let Some(pick) = &c.pick {
            if !oauth {
                problems.push("only an OAuth 2 connector chooses a place at sign-in".into());
            }
            if self.setting(&pick.setting).is_none() {
                problems.push(format!(
                    "the pick fills {}, which is not a setting",
                    pick.setting
                ));
            }
            if pick.returned.is_empty() {
                problems.push("the pick names the parameter it comes back in".into());
            }
            for k in pick.query.keys() {
                if OAUTH_PARAMETERS.contains(&k.as_str()) {
                    problems.push(format!("the pick may not set {k}, the sign-in's own"));
                }
            }
        }
        for header in c.headers.keys() {
            let lower = header.to_ascii_lowercase();
            if lower == "authorization" || lower == "cookie" {
                problems.push(format!("the header {header} is the provider's to send"));
            }
        }
        for p in [&c.errors.message, &c.errors.in_body].into_iter().flatten() {
            check_pointer(p, "an error pointer", &mut problems);
        }
        let mut seen = BTreeSet::new();
        for s in &self.settings {
            if !valid_name(&s.name) || !seen.insert(s.name.as_str()) {
                problems.push(format!("the setting {:?} is not a unique name", s.name));
            }
        }
        let mut seen = BTreeSet::new();
        for a in &self.actions {
            if !valid_name(&a.name) || !seen.insert(a.name.as_str()) {
                problems.push(format!("the action {:?} is not a unique name", a.name));
            }
            self.check_action(a, &mut problems);
        }
        for t in &self.tests {
            if self.action(&t.action).is_none() {
                problems.push(format!("a test calls {}, which is not an action", t.action));
            }
        }
        problems
    }

    /// A native connector: its program runs the actions, so the manifest
    /// says what they are, not what they send.
    fn check_native(&self, provider: &Provider, problems: &mut Vec<String>) {
        if provider.sign_in != SignIn::Native {
            problems.push("a native connector's provider is native".into());
        }
        if self.connector.secrets.is_empty() {
            problems.push("it names the keys its program uses".into());
        }
        let mut seen = BTreeSet::new();
        for a in &self.actions {
            if !valid_name(&a.name) || !seen.insert(a.name.as_str()) {
                problems.push(format!("the action {:?} is not a unique name", a.name));
            }
            if a.request.is_some() || a.paging.is_some() {
                problems.push(format!("{}: a native action's program sends it", a.name));
            }
            if a.input.get("type").and_then(Value::as_str) != Some("object") {
                problems.push(format!("{}: its input is an object schema", a.name));
            }
        }
        if !self.tests.is_empty() {
            problems.push("a native connector is tested by its program's tests".into());
        }
    }

    /// An Activepieces piece: its package and version exact, its hosts real,
    /// and each action naming the piece's action and filling its inputs
    /// from what there is. The piece sends its own requests, through the
    /// proxy, so an action says nothing of them.
    fn check_piece(&self, provider: &Provider, problems: &mut Vec<String>) {
        let c = &self.connector;
        match &c.piece {
            None => problems.push("an Activepieces connector names its piece".into()),
            Some(p) => {
                let named = p
                    .package
                    .strip_prefix("@activepieces/piece-")
                    .is_some_and(|n| {
                        !n.is_empty()
                            && n.chars().all(|ch| {
                                ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-'
                            })
                    });
                if !named {
                    problems.push(format!(
                        "{:?} is not an Activepieces piece: @activepieces/piece-<name>",
                        p.package
                    ));
                }
                let exact = p.version.split('.').count() == 3
                    && p.version
                        .split('.')
                        .all(|n| !n.is_empty() && n.chars().all(|ch| ch.is_ascii_digit()));
                if !exact {
                    problems.push(format!(
                        "the piece's version {:?} is exact, as 1.2.3",
                        p.version
                    ));
                }
                if let PieceAuth::Custom(field) = &p.auth
                    && field.is_empty()
                {
                    problems.push("a custom sign-in names its field".into());
                }
            }
        }
        if matches!(provider.sign_in, SignIn::Native) {
            problems.push("a piece is given a token, which a native provider has not".into());
        }
        if c.secrets.len() != 1 || c.one_key {
            problems.push("it takes one key, which the proxy puts in".into());
        }
        match base_host(&c.base) {
            Some(host) if c.hosts.contains(&host) => {}
            Some(host) => problems.push(format!("its base's host {host} is not one of its hosts")),
            None => problems.push(format!("its base {:?} is not an https address", c.base)),
        }
        if let Some(name) = &c.base_setting
            && !self.setting(name).is_some_and(|s| s.sends_key)
        {
            problems.push(format!(
                "the setting {name} replaces the base, so only a person may set it: sends_key"
            ));
        }
        let mut seen = BTreeSet::new();
        for a in &self.actions {
            let at = |what: &str| format!("{}: {what}", a.name);
            if !valid_name(&a.name) || !seen.insert(a.name.as_str()) {
                problems.push(format!("the action {:?} is not a unique name", a.name));
            }
            if a.piece_action.as_deref().is_none_or(str::is_empty) {
                problems.push(at("it names the piece's action: piece_action"));
            }
            if a.request.is_some() || a.paging.is_some() || !a.checks.is_empty() || a.file.is_some()
            {
                problems.push(at("a piece's action sends its own requests"));
            }
            if a.input.get("type").and_then(Value::as_str) != Some("object") {
                problems.push(at("its input is an object schema"));
            }
            for n in &a.needs {
                if self.setting(n).is_none() {
                    problems.push(at(&format!("it needs {n}, which is not a setting")));
                }
            }
            let properties: BTreeSet<String> = a
                .input
                .get("properties")
                .and_then(Value::as_object)
                .map(|p| p.keys().cloned().collect())
                .unwrap_or_default();
            let scope = Scope {
                input: &properties,
                manifest: self,
                page: false,
                answer: false,
            };
            match &a.props {
                Some(Value::Object(_)) => {
                    let mut texts = Vec::new();
                    strings_in(a.props.as_ref().unwrap_or(&Value::Null), &mut texts);
                    for text in texts {
                        check_templates(text, &scope, &at, problems);
                    }
                }
                Some(_) => problems.push(at("its props are an object")),
                None => {}
            }
            for k in &a.answer.keep {
                check_pointer(k, &at("a kept field"), problems);
            }
        }
        if !self.tests.is_empty() {
            problems.push("an Activepieces connector is tried by running its piece".into());
        }
    }

    /// A request besides an action's own: on one of the connector's hosts,
    /// its templates naming what there is.
    fn check_request(
        &self,
        r: &Request,
        scope: &Scope,
        at: &dyn Fn(&str) -> String,
        problems: &mut Vec<String>,
    ) {
        if let Some(base) = &r.base {
            match base_host(base) {
                Some(host) if self.connector.hosts.contains(&host) => {}
                _ => problems.push(at("its base is an https address on one of its hosts")),
            }
        }
        if !r.path.starts_with('/') {
            problems.push(at("its path starts with /"));
        }
        let mut texts: Vec<&str> = vec![r.path.as_str()];
        texts.extend(r.query.values().map(String::as_str));
        if let Some(body) = &r.json {
            strings_in(body, &mut texts);
        }
        for text in texts {
            check_templates(text, scope, at, problems);
        }
    }

    fn check_action(&self, a: &Action, problems: &mut Vec<String>) {
        let at = |what: &str| format!("{}: {what}", a.name);
        let Some(request) = &a.request else {
            problems.push(at("it says what it sends: request"));
            return;
        };
        if a.input.get("type").and_then(Value::as_str) != Some("object") {
            problems.push(at("its input is an object schema"));
        }
        if let Some(base) = &request.base {
            match base_host(base) {
                Some(host) if self.connector.hosts.contains(&host) => {}
                _ => problems.push(at("its own base is an https address on one of its hosts")),
            }
        }
        if !request.path.starts_with('/') {
            problems.push(at("its path starts with /"));
        }
        for n in &a.needs {
            if self.setting(n).is_none() {
                problems.push(at(&format!("it needs {n}, which is not a setting")));
            }
        }
        if a.level == Level::Read && request.method != Method::Get && request.json.is_none() {
            problems.push(at("a read that is not a GET sends a query in its body"));
        }
        let properties: BTreeSet<String> = a
            .input
            .get("properties")
            .and_then(Value::as_object)
            .map(|p| p.keys().cloned().collect())
            .unwrap_or_default();
        let request_scope = Scope {
            input: &properties,
            manifest: self,
            page: a.paging.is_some(),
            answer: false,
        };
        let mut texts: Vec<&str> = vec![request.path.as_str()];
        texts.extend(request.query.values().map(String::as_str));
        if let Some(body) = &request.json {
            strings_in(body, &mut texts);
        }
        for text in texts {
            check_templates(text, &request_scope, &at, problems);
        }
        for c in &a.checks {
            // A check only looks.
            if c.request.method != Method::Get {
                problems.push(at("a check is a GET"));
            }
            self.check_request(&c.request, &request_scope, &at, problems);
            check_pointer(&c.at, &at("a check's place"), problems);
            check_templates(&c.includes, &request_scope, &at, problems);
            if c.refuse.trim().is_empty() {
                problems.push(at("a check says why it refuses"));
            }
        }
        if let Some(p) = &a.paging {
            check_pointer(&p.cursor, &at("its paging cursor"), problems);
            check_pointer(&p.more, &at("its paging flag"), problems);
            if p.max_pages == 0 {
                problems.push(at("it reads at least one page"));
            }
        }
        if let Some(items) = &a.answer.items {
            // Empty is the whole answer, for a service that answers a bare list.
            if !items.is_empty() {
                check_pointer(items, &at("its answer's items"), problems);
            }
            if a.answer.list_as.is_none() {
                problems.push(at("a list is answered under a name: as"));
            }
        } else if a.paging.is_some() {
            problems.push(at("a paged action gathers its items"));
        }
        for k in &a.answer.keep {
            check_pointer(k, &at("a kept field"), problems);
        }
        if let Some(t) = a.timeout_secs
            && !(1..=300).contains(&t)
        {
            problems.push(at("it waits 1 to 300 seconds"));
        }
        if let Some(f) = &a.file {
            self.check_file(a, f, &at, problems);
        }
        if let Some(json) = &a.answer.json {
            if !a.answer.keep.is_empty() || a.answer.items.is_some() {
                problems.push(at("an answer is built or cut, not both"));
            }
            let answer_scope = Scope {
                answer: true,
                page: false,
                ..request_scope
            };
            let mut texts = Vec::new();
            strings_in(json, &mut texts);
            for text in texts {
                check_templates(text, &answer_scope, &at, problems);
            }
        }
    }

    /// A file action's rules (RFC 0019): a place to save it that only a
    /// person sets, a type for a whole answer, and a bound.
    fn check_file(
        &self,
        a: &Action,
        f: &FileAnswer,
        at: &dyn Fn(&str) -> String,
        problems: &mut Vec<String>,
    ) {
        match self.setting("save_to") {
            Some(s) if s.guards => {}
            _ => problems.push(at(
                "an action that answers files needs a setting save_to that guards",
            )),
        }
        if f.max_bytes == 0 || f.max_bytes > MAX_FILE_BYTES {
            problems.push(at(&format!("a file is 1 to {MAX_FILE_BYTES} bytes")));
        }
        if a.paging.is_some() {
            problems.push(at("an action that answers files reads one page"));
        }
        match f.from {
            FileFrom::Body => {
                if f.content_type.as_deref().is_none_or(|t| !t.contains('/')) {
                    problems.push(at("a whole answer that is a file names its type"));
                }
                if f.at.is_some() || f.field.is_some() {
                    problems.push(at("a whole answer that is a file has no place in it"));
                }
                if a.answer.items.is_some() || !a.answer.keep.is_empty() {
                    problems.push(at("a whole answer that is a file has nothing else to keep"));
                }
            }
            FileFrom::DataUri => {
                match &f.at {
                    Some(p) => check_pointer(p, &at("its files' place"), problems),
                    None => problems.push(at("data URIs are found at a place: at")),
                }
                if f.field
                    .as_deref()
                    .is_none_or(|n| n.is_empty() || n.contains('/'))
                {
                    problems.push(at("data URIs are in a field of each item, by its name"));
                }
                if f.content_type.is_some() {
                    problems.push(at("a data URI names its own type"));
                }
            }
        }
    }
}

/// What a template may name where it is.
#[derive(Clone, Copy)]
struct Scope<'a> {
    input: &'a BTreeSet<String>,
    manifest: &'a Manifest,
    page: bool,
    answer: bool,
}

fn check_templates(
    text: &str,
    scope: &Scope,
    at: &dyn Fn(&str) -> String,
    problems: &mut Vec<String>,
) {
    let parsed = match template::parse(text) {
        Ok(parsed) => parsed,
        Err(e) => {
            problems.push(at(&e));
            return;
        }
    };
    for r in parsed.references() {
        let fine = match r {
            Reference::Input(path) => path.first().is_none_or(|p| scope.input.contains(p)),
            Reference::Setting { name, part } => match scope.manifest.setting(name) {
                Some(s) => part.as_ref().is_none_or(|p| s.parts.contains(p)),
                None => false,
            },
            Reference::PageCursor => scope.page,
            Reference::Answer(_) => scope.answer,
        };
        if !fine {
            problems.push(at(&format!("{r} cannot be named here")));
        }
    }
}

/// Every string in a JSON value, where templates are.
fn strings_in<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Array(a) => a.iter().for_each(|x| strings_in(x, out)),
        Value::Object(o) => o.values().for_each(|x| strings_in(x, out)),
        _ => {}
    }
}

fn check_pointer(p: &str, what: &str, problems: &mut Vec<String>) {
    if !p.starts_with('/') {
        problems.push(format!("{what} {p:?} is a JSON pointer, starting with /"));
    }
}

/// The host of an https address.
pub(crate) fn base_host(base: &str) -> Option<String> {
    let url = reqwest::Url::parse(base).ok()?;
    (url.scheme() == "https").then(|| url.host_str().map(String::from))?
}

/// Lower-case letters, digits and `_`, starting with a letter.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}
