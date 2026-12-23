//! Talks to Cloak.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use ureq::Agent;
use ureq::tls::{PemItem, RootCerts, TlsConfig, parse_pem};

use crate::project::{Environment, Place, Project};

const DEFAULT_URL: &str = "https://cloakapp.dev";

/// What Cloak said no to. Codes are its own, like `forbidden`.
#[derive(Debug)]
pub struct Refused {
    pub code: String,
    /// Which Cloak said so.
    pub url: String,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.code == "signed_out" {
            let url = &self.url;
            return write!(f, "You are not signed in to {url}. Run `cloak login`.");
        }
        if self.code == "blocked" {
            let url = &self.url;
            return write!(
                f,
                "Permission denied: a sandbox or proxy blocked the connection to {url}. Allow \
                 it, then try again."
            );
        }
        if self.code == "is_agent" {
            let url = &self.url;
            return write!(
                f,
                "An AI started this, so it cannot use your login. Connect the AI to Cloak at \
                 {url}/mcp, where you choose what it can use. It then runs programs with \
                 `cloak run --pass`."
            );
        }
        f.write_str(match self.code.as_str() {
            "forbidden" => "You do not have access to do this. Contact a workspace owner or admin.",
            "not_found" => "Not found. Run `cloak setup` if you are no longer in this workspace.",
            "suspended" => {
                "Access to this workspace is suspended. Contact the workspace owner to restore it."
            }
            "passkey_required" => {
                "This workspace requires a passkey. Add one on the website, then try again."
            }
            "secret_limit" => "The Free plan includes 20 secrets. Upgrade to Pro to add more.",
            "invalid" => {
                "Names can contain letters, numbers and underscores, and cannot start with a \
                 number. Values can be up to 64 KB, and an import up to 500 secrets."
            }
            "too_large" => "This is too large. Import up to 1 MB at a time.",
            "too_many" => "Too many attempts. Try again later.",
            "request_gone" => "The request was denied or has expired. Run `cloak login` again.",
            "access_ended" => {
                "This AI's access has ended or was revoked. Sign in to Cloak again from the AI."
            }
            "pass_gone" => {
                "This pass was already used or has expired. Call run_with_secrets again for a \
                 new one."
            }
            _ => "An unexpected error occurred. Try again.",
        })
    }
}

impl std::error::Error for Refused {}

#[derive(Deserialize)]
pub struct Me {
    pub email: String,
    pub workspaces: Vec<Workspace>,
}

#[derive(Deserialize)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub suspended: bool,
    /// Which they can start programs with. An older Cloak doesn't say.
    environments: Option<Vec<String>>,
}

impl Workspace {
    pub fn has(&self, environment: Environment) -> bool {
        self.environments
            .as_ref()
            .is_none_or(|open| open.contains(&environment.to_string()))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignIn {
    pub code: String,
    pub secret: String,
    pub url: String,
    pub expires_in: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Secret {
    pub id: String,
    pub name: String,
    /// Without one, a value that's set is a shared one, seen among someone's own.
    pub version: Option<u32>,
    pub is_set: bool,
    #[serde(default)]
    pub is_own: bool,
}

/// What setting values came to.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    /// How many are different now.
    pub changed: usize,
    /// Whether they're only theirs. On Read that's so in development too.
    #[serde(default)]
    pub is_personal: bool,
}

pub struct Api {
    agent: Agent,
    pub url: String,
    token: Option<String>,
}

impl Api {
    pub fn new(token: Option<String>) -> Result<Self> {
        let agent = Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            // The API never redirects. Following one could send a login somewhere else.
            .max_redirects(0)
            .tls_config(
                TlsConfig::builder()
                    .root_certs(trusted(std::env::var_os("SSL_CERT_FILE").as_deref()))
                    .build(),
            )
            .user_agent(concat!("cloak-cli/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Ok(Self {
            agent,
            url: base_url()?,
            token,
        })
    }

    pub fn with_token(self, token: String) -> Self {
        Self {
            token: Some(token),
            ..self
        }
    }

    fn send<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<T> {
        let mut request = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}/api{path}", self.url));
        if let Some(token) = &self.token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let sent = match body {
            Some(json) => self.agent.run(
                request
                    .header("content-type", "application/json")
                    .body(json.to_string())?,
            ),
            None => self.agent.run(request.body(())?),
        };
        let mut response = sent.with_context(|| {
            format!(
                "Could not connect to {}. Check your network and try again",
                self.url
            )
        })?;
        let status = response.status();
        let text = response
            .body_mut()
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_to_string()
            .context("The connection to Cloak was interrupted")?;
        if status.is_success() {
            // Without the reason, as it can quote what was received.
            return serde_json::from_str(&text)
                .map_err(|_| anyhow::anyhow!("Cloak sent an unexpected reply. Update `cloak`."));
        }
        let code = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|reply| Some(reply.get("error")?.as_str()?.to_owned()));
        // Cloak always says why. Without that, it was something on the way there.
        let on_the_way = if status == 403 { "blocked" } else { "" };
        Err(self.refused(code.as_deref().unwrap_or(on_the_way)))
    }

    pub fn refused(&self, code: &str) -> anyhow::Error {
        Refused {
            code: code.to_owned(),
            url: self.url.clone(),
        }
        .into()
    }

    pub fn start_sign_in(&self, name: &str) -> Result<SignIn> {
        self.send("POST", "/computer-sign-in", Some(&json!({ "name": name })))
    }

    /// The login once someone approved it, or `None` while they haven't.
    pub fn finish_sign_in(&self, secret: &str) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct Reply {
            token: Option<String>,
        }
        let reply: Reply = self.send(
            "POST",
            "/computer-sign-in/finish",
            Some(&json!({ "secret": secret })),
        )?;
        Ok(reply.token)
    }

    pub fn sign_out(&self) -> Result<()> {
        self.send("DELETE", "/computers/current", None)
            .map(|_: Value| ())
    }

    pub fn me(&self) -> Result<Me> {
        self.send("GET", "/me", None)
    }

    pub fn values(&self, project: &Project) -> Result<BTreeMap<String, String>> {
        #[derive(Deserialize)]
        struct Reply {
            values: BTreeMap<String, String>,
        }
        let path = secrets_path(project, &project.environment.to_string());
        let reply: Reply = self.send("GET", &format!("{path}/values"), None)?;
        Ok(reply.values)
    }

    /// What an AI was given for one program. The pass is all it takes, and works once.
    pub fn values_for(&self, pass: &str) -> Result<BTreeMap<String, String>> {
        #[derive(Deserialize)]
        struct Reply {
            values: BTreeMap<String, String>,
        }
        let reply: Reply = self
            .send("POST", "/ai/run", Some(&json!({ "pass": pass })))
            .map_err(|error| match error.downcast_ref::<Refused>() {
                // Not about the person's own login, which has no part in this.
                Some(refused) if refused.code == "signed_out" => self.refused("access_ended"),
                _ => error,
            })?;
        Ok(reply.values)
    }

    pub fn secrets(&self, place: &Place) -> Result<Vec<Secret>> {
        #[derive(Deserialize)]
        struct Reply {
            secrets: Option<Vec<Secret>>,
        }
        let path = secrets_path(&place.project, &place.name());
        let reply: Reply = self.send("GET", &path, None)?;
        // It answers without a list when there's no access to the environment.
        reply.secrets.ok_or_else(|| self.refused("forbidden"))
    }

    pub fn value(&self, place: &Place, secret: &Secret, version: u32) -> Result<String> {
        #[derive(Deserialize)]
        struct Reply {
            value: String,
        }
        let path = secrets_path(
            &place.project,
            &format!("secrets/{}/{}/versions/{version}", secret.id, place.name()),
        );
        let reply: Reply = self.send("GET", &path, None)?;
        Ok(reply.value)
    }

    pub fn set(&self, place: &Place, values: &[(String, String)]) -> Result<Saved> {
        let values: Vec<Value> = values
            .iter()
            .map(|(name, value)| json!({ "name": name, "value": value }))
            .collect();
        self.send(
            "POST",
            &secrets_path(&place.project, &place.name()),
            Some(&json!({ "values": values, "replace": true })),
        )
    }
}

fn secrets_path(Project { workspace, .. }: &Project, rest: &str) -> String {
    format!("/workspaces/{workspace}/projects/main/{rest}")
}

/// Sandboxes and company networks that look into connections sign them with a certificate of
/// their own, and name it here, like for most other tools. Without one it's the usual list.
/// Whoever can set this could set `CLOAK_URL` too, so it gives nobody more than they had.
fn trusted(file: Option<&OsStr>) -> RootCerts {
    let text = file.and_then(|file| std::fs::read(file).ok());
    let found: Vec<_> = parse_pem(&text.unwrap_or_default())
        .filter_map(|item| match item {
            Ok(PemItem::Certificate(certificate)) => Some(certificate),
            _ => None,
        })
        .collect();
    if found.is_empty() {
        RootCerts::WebPki
    } else {
        found.into()
    }
}

/// Which Cloak to use. Only from the person's own environment, never from a folder's
/// `cloak.toml`: a downloaded project could send their login somewhere else.
fn base_url() -> Result<String> {
    let url = std::env::var("CLOAK_URL").unwrap_or_else(|_| DEFAULT_URL.into());
    let url = url.trim_end_matches('/');
    if !is_safe(url) {
        bail!("CLOAK_URL must start with https://, except for this computer");
    }
    Ok(url.to_owned())
}

fn is_safe(url: &str) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or_default();
    let (host, port) = host.rsplit_once(':').unwrap_or((host, "80"));
    matches!(host, "localhost" | "127.0.0.1" | "[::1]") && port.parse::<u16>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::{is_safe, trusted};
    use ureq::tls::RootCerts;

    #[test]
    fn trusts_what_the_environment_names() {
        let file = std::env::temp_dir().join(format!("cloak-certs-{}.pem", std::process::id()));
        let count = |text: &str| {
            std::fs::write(&file, text).unwrap();
            match trusted(Some(file.as_os_str())) {
                RootCerts::Specific(all) => all.len(),
                _ => 0,
            }
        };
        let one = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
        assert_eq!(count(&format!("# a comment\n{one}{one}")), 2);
        // Never nothing at all, and never less careful: then it's the usual list.
        assert_eq!(count("not a certificate"), 0);
        std::fs::remove_file(&file).unwrap();
        assert!(matches!(trusted(Some(file.as_os_str())), RootCerts::WebPki));
        assert!(matches!(trusted(None), RootCerts::WebPki));
    }

    #[test]
    fn only_this_computer_goes_without_https() {
        for url in [
            "https://cloakapp.dev",
            "http://localhost:3000",
            "http://127.0.0.1",
            "http://[::1]:8787",
        ] {
            assert!(is_safe(url), "{url}");
        }
        for url in [
            "http://cloakapp.dev",
            "http://localhost.evil.example",
            "http://localhost:3000@evil.example",
            "http://localhost@evil.example:80",
            "ftp://localhost",
            "cloakapp.dev",
            "",
        ] {
            assert!(!is_safe(url), "{url}");
        }
    }
}
