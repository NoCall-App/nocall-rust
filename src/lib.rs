//! Blocking client for the NoCall API.

use std::{env, fmt, thread, time::Duration};

pub use serde_json::{json, Value};

const MAX_WAIT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub enum Error {
    /// An error answer of the API.
    Api(Box<ApiError>),
    /// The API could not be reached, or its answer could not be read.
    Network(String),
    /// Wrong use of the client: no key or an invalid tool name.
    Config(String),
}

#[derive(Debug)]
pub struct ApiError {
    pub status: u16,
    pub code: String,
    pub message: String,
    pub request_id: Option<String>,
    pub details: Value,
    pub retry_after: Option<Duration>,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Api(e) => write!(f, "{} ({}): {}", e.code, e.status, e.message),
            Error::Network(message) | Error::Config(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug)]
pub struct Response {
    pub result: Value,
    pub meta: Value,
}

pub struct Client {
    api_key: String,
    base_url: String,
    max_retries: u32,
    agent: ureq::Agent,
}

impl Client {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            base_url: "https://api.nocall.io".into(),
            max_retries: 2,
            agent: agent(Duration::from_secs(30)),
        }
    }

    /// Reads the key from `NOCALL_API_KEY`.
    pub fn from_env() -> Result<Self, Error> {
        match env::var("NOCALL_API_KEY") {
            Ok(key) if !key.is_empty() => Ok(Self::new(key)),
            _ => Err(Error::Config("set NOCALL_API_KEY".into())),
        }
    }

    pub fn base_url(mut self, url: &str) -> Self {
        self.base_url = url.trim_end_matches('/').into();
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.agent = agent(timeout);
        self
    }

    pub fn max_retries(mut self, retries: u32) -> Self {
        self.max_retries = retries;
        self
    }

    /// Runs any tool, for example `client.call("sms-check", json!({"message": text}))`.
    pub fn call(&self, tool: &str, input: Value) -> Result<Response, Error> {
        self.call_with_key(tool, input, &uuid::Uuid::new_v4().to_string())
    }

    /// Like [`Client::call`] with your own idempotency key.
    pub fn call_with_key(&self, tool: &str, input: Value, key: &str) -> Result<Response, Error> {
        let valid = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if tool.is_empty() || !tool.chars().all(valid) {
            return Err(Error::Config(format!("invalid tool: {tool}")));
        }
        let mut response = self.request(&format!("/v2/{tool}"), Some((&input, key)))?;
        response.result = response.result["result"].take();
        Ok(response)
    }

    /// Who is calling: risk, reports and verified business of a number.
    pub fn who_calls(&self, phone: &str, country: Option<&str>) -> Result<Response, Error> {
        let mut input = json!({ "phone": phone });
        if let Some(country) = country {
            input["country"] = country.into();
        }
        self.call("who-calls", input)
    }

    /// Up to 50 inputs like `{"phone": "...", "country": "US"}`. Each item has its own data or error.
    pub fn bulk(&self, product: &str, inputs: Vec<Value>) -> Result<Response, Error> {
        let input = json!({ "product": product, "inputs": inputs });
        let key = uuid::Uuid::new_v4().to_string();
        self.request("/v1/data/bulk-lookups", Some((&input, &key)))
    }

    /// Credits and key status. Free.
    pub fn account(&self) -> Result<Response, Error> {
        self.request("/v1/data/account", None)
    }

    // The key stays the same in every retry, so a lookup is never charged twice.
    fn request(&self, path: &str, post: Option<(&Value, &str)>) -> Result<Response, Error> {
        let mut attempt = 0;
        loop {
            let error = match self.send(path, post) {
                Ok(response) => return Ok(response),
                Err(error) => error,
            };
            let backoff = Duration::from_millis(500) * 2u32.saturating_pow(attempt);
            let (retryable, wait) = match &error {
                Error::Network(_) => (true, backoff),
                Error::Config(_) => (false, backoff),
                Error::Api(e) => (
                    e.status >= 500 || (matches!(e.status, 409 | 429) && e.retry_after.is_some()),
                    e.retry_after.unwrap_or(backoff),
                ),
            };
            if !retryable || attempt >= self.max_retries || wait > MAX_WAIT {
                return Err(error);
            }
            thread::sleep(wait);
            attempt += 1;
        }
    }

    fn send(&self, path: &str, post: Option<(&Value, &str)>) -> Result<Response, Error> {
        let method = if post.is_some() { "POST" } else { "GET" };
        let request = self
            .agent
            .request(method, &format!("{}{path}", self.base_url))
            .set("Authorization", &format!("Bearer {}", self.api_key))
            .set("Accept", "application/json")
            .set("User-Agent", concat!("nocall-rust/", env!("CARGO_PKG_VERSION")));
        let answer = match post {
            Some((body, key)) => request.set("Idempotency-Key", key).send_json(body),
            None => request.call(),
        };
        let response = match answer {
            Ok(response) | Err(ureq::Error::Status(_, response)) => response,
            Err(ureq::Error::Transport(error)) => return Err(Error::Network(error.to_string())),
        };
        let status = response.status();
        let retry_after = response.header("Retry-After").and_then(|v| v.parse().ok()).map(Duration::from_secs);
        let text = response.into_string().map_err(|e| Error::Network(e.to_string()))?;
        let mut body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if (200..300).contains(&status) && body.is_object() {
            return Ok(Response { result: body["data"].take(), meta: body["meta"].take() });
        }
        let error = &body["error"];
        Err(Error::Api(Box::new(ApiError {
            status,
            code: error["code"].as_str().unwrap_or("http_error").into(),
            message: error["message"].as_str().map_or_else(|| format!("HTTP {status}"), Into::into),
            request_id: error["requestId"].as_str().map(Into::into),
            details: error["details"].clone(),
            retry_after,
        })))
    }
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(timeout).redirects(0).build()
}
