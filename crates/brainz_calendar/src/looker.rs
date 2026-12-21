use anyhow::{Context as _, Result, bail, ensure};
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    io::{Read as _, Write as _},
    path::PathBuf,
    process::{Command, Stdio},
    sync::Mutex,
};
use url::Url;
use uuid::Uuid;

const SERVICE: &str = "app.brainz.desktop.looker";
const MAX_RESPONSE: u64 = 1_048_576;
static CHANGE: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize)]
struct Credentials {
    origin: String,
    client_id: String,
    client_secret: String,
}

fn origin(input: &str) -> Result<String> {
    let input = input.trim();
    let message = "Use the HTTPS Looker instance URL, including its API port if needed.";
    let url = Url::parse(input).map_err(|_| anyhow::anyhow!(message))?;
    ensure!(
        input.starts_with("https://")
            && !input.contains(['@', '\\'])
            && !input.chars().any(char::is_control)
            && url.domain().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && matches!(url.path(), "/" | "/api/4.0" | "/api/4.0/"),
        message
    );
    Ok(url.origin().ascii_serialization())
}

fn endpoint(tool: &str, arguments: &Value) -> Result<String> {
    let id = |key: &str| -> Result<&str> {
        let value = arguments[key].as_str().context("Missing Looker ID")?;
        ensure!(
            !value.is_empty()
                && value.len() <= 96
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')),
            "Invalid Looker ID"
        );
        Ok(value)
    };
    Ok(match tool {
        "get_looks" | "get_dashboards" => {
            let title = arguments["title"].as_str().context("Enter a title")?.trim();
            ensure!(
                !title.is_empty() && title.len() <= 120 && !title.chars().any(char::is_control),
                "Use a short title"
            );
            let resource = if tool == "get_looks" {
                "looks"
            } else {
                "dashboards"
            };
            let query = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("title", &format!("%{title}%"))
                .finish();
            format!("{resource}/search?fields=id,title&limit=20&{query}")
        }
        "get_dashboard" => format!(
            "dashboards/{}?fields=id,title,dashboard_elements(id,title,look_id,query_id)",
            id("dashboard_id")?
        ),
        "run_look" => format!("looks/{}/run/json?limit=100", id("look_id")?),
        "query" => format!("queries/{}/run/json?limit=100", id("query_id")?),
        _ => bail!("Unknown Looker read"),
    })
}

#[allow(
    clippy::disallowed_methods,
    reason = "Runs only in a background Keychain operation or smol::unblock. Pipe credentials on stdin and bound stdout before parsing."
)]
fn request(url: &str, login: bool, input: &str) -> Result<Value> {
    // Never put either the login form or the bearer credential in process arguments.
    let mut child = Command::new("/usr/bin/curl")
        .env_clear()
        .args([
            "-q",
            "--silent",
            "--globoff",
            "--proto",
            "=https",
            "--connect-timeout",
            "8",
            "--max-time",
            "30",
            "--max-filesize",
            &MAX_RESPONSE.to_string(),
            "--write-out",
            "\n%{http_code}",
            if login { "--data-binary" } else { "--header" },
            "@-",
            "--url",
            url,
        ])
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let written = child
        .stdin
        .take()
        .context("Missing Looker input")?
        .write_all(input.as_bytes());
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .context("Missing Looker response")?
        .take(MAX_RESPONSE + 5)
        .read_to_end(&mut bytes);
    let status = child.wait()?;
    written?;
    read?;
    ensure!(
        bytes.len() <= MAX_RESPONSE as usize + 4 && status.code() != Some(63),
        "Looker result too large. Use a smaller report."
    );
    if matches!(status.code(), Some(6 | 7 | 28 | 52 | 56)) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "Couldn’t reach Looker. Check the network.",
        )
        .into());
    }
    ensure!(
        status.success(),
        "Couldn’t reach Looker. Check the URL and network."
    );
    response(&bytes)
}

fn response(bytes: &[u8]) -> Result<Value> {
    let mut parts = bytes.rsplitn(2, |byte| *byte == b'\n');
    match parts.next() {
        Some(b"200") => serde_json::from_slice(parts.next().unwrap_or_default())
            .map_err(|_| anyhow::anyhow!("Expected Looker API JSON. Check the instance URL.")),
        Some(b"502" | b"503" | b"504") => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "Looker temporarily unavailable",
        )
        .into()),
        Some(b"401" | b"403") => {
            bail!("Looker denied access. Check credentials and report permissions.")
        }
        _ => bail!("Looker request failed. Check the instance URL, port and report ID."),
    }
}

fn read(
    credentials: &Credentials,
    path: &str,
    mut send: impl FnMut(&str, bool, &str) -> Result<Value>,
) -> Result<Value> {
    let base = format!("{}/api/4.0", origin(&credentials.origin)?);
    let form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("client_id", &credentials.client_id)
        .append_pair("client_secret", &credentials.client_secret)
        .finish();
    let login = send(&format!("{base}/login"), true, &form)?;
    let token = login["access_token"]
        .as_str()
        .filter(|token| {
            !token.is_empty() && token.len() <= 4096 && token.bytes().all(|b| b.is_ascii_graphic())
        })
        .context("Invalid Looker login response.")?;
    send(
        &format!("{base}/{path}"),
        false,
        &format!("Authorization: token {token}\n"),
    )
}

// A fresh Keychain account per connection binds pending approvals and watches
// to one credential without unlocking the Keychain to draw the settings UI.
fn marker() -> PathBuf {
    paths::data_dir().join("looker-connection")
}

pub(super) fn revision() -> Option<String> {
    Uuid::parse_str(&fs::read_to_string(marker()).ok()?)
        .ok()
        .map(|id| id.to_string())
}

fn remove(account: &str) -> Result<()> {
    match delete_generic_password(SERVICE, account) {
        Err(error) if error.code() != -25300 => {
            bail!("Unlock Keychain to remove the Looker credential.")
        }
        _ => Ok(()),
    }
}

pub(super) fn change(previous: Option<String>, inputs: Option<[String; 3]>) -> Result<()> {
    let credentials = if let Some([instance, client_id, client_secret]) = inputs {
        let credentials = Credentials {
            origin: origin(&instance)?,
            client_id: client_id.trim().to_owned(),
            client_secret: client_secret.trim().to_owned(),
        };
        ensure!(
            (1..=1024).contains(&credentials.client_id.len())
                && (1..=4096).contains(&credentials.client_secret.len()),
            "Enter both the client ID and client secret."
        );
        let user = read(&credentials, "user?fields=id", request)?;
        ensure!(
            user["id"].is_string() || user["id"].is_number(),
            "Couldn’t verify the Looker account."
        );
        Some(credentials)
    } else {
        None
    };
    let _guard = CHANGE
        .lock()
        .map_err(|_| anyhow::anyhow!("Reopen Brainz."))?;
    ensure!(
        revision() == previous,
        "Looker connection changed. Reopen Connectors."
    );
    if let Some(credentials) = credentials {
        let account = Uuid::new_v4().to_string();
        let mut file = tempfile::NamedTempFile::new_in(paths::data_dir())?;
        file.write_all(account.as_bytes())?;
        set_generic_password(SERVICE, &account, &serde_json::to_vec(&credentials)?)
            .context("Unlock Keychain and try again.")?;
        if file.persist(marker()).is_err() {
            remove(&account)?;
            bail!("Couldn’t save the Looker connection.");
        }
        if let Some(previous) = previous {
            remove(&previous)
                .context("Connected, but the previous key could not be removed from Keychain.")?;
        }
    } else if let Some(previous) = previous {
        remove(&previous)?;
        fs::remove_file(marker())?;
    }
    Ok(())
}

pub(super) async fn run(account: String, tool: &str, arguments: &Value) -> Result<Value> {
    let path = endpoint(tool, arguments)?;
    smol::unblock(move || {
        let bytes = get_generic_password(SERVICE, &account)
            .context("Unlock Keychain or reconnect Looker.")?;
        let credentials = serde_json::from_slice(&bytes).context("Reconnect Looker.")?;
        ensure!(
            revision().as_ref() == Some(&account),
            "Looker connection changed."
        );
        let data = read(&credentials, &path, request)?;
        ensure!(
            revision().as_ref() == Some(&account),
            "Looker connection changed."
        );
        ensure!(
            if path.starts_with("dashboards/") && !path.starts_with("dashboards/search?") {
                data["id"].is_string() || data["id"].is_number()
            } else {
                data.is_array()
            },
            "Unexpected Looker response."
        );
        Ok(data)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn login_and_reads_keep_credentials_out_of_urls() -> Result<()> {
        let credentials = Credentials {
            origin: "https://acme.looker.com:19999/api/4.0/".into(),
            client_id: "client +".into(),
            client_secret: "private&=".into(),
        };
        let mut calls = 0;
        let data = read(
            &credentials,
            &endpoint("run_look", &json!({"look_id":"123"}))?,
            |url, login, input| {
                calls += 1;
                if login {
                    assert_eq!(url, "https://acme.looker.com:19999/api/4.0/login");
                    assert_eq!(input, "client_id=client+%2B&client_secret=private%26%3D");
                    Ok(json!({"access_token":"token123"}))
                } else {
                    assert_eq!(
                        url,
                        "https://acme.looker.com:19999/api/4.0/looks/123/run/json?limit=100"
                    );
                    assert_eq!(input, "Authorization: token token123\n");
                    Ok(json!([{"users":53}]))
                }
            },
        )?;
        assert_eq!(calls, 2);
        assert_eq!(data, json!([{"users":53}]));
        assert!(
            read(&credentials, "user", |_, _, _| Ok(
                json!({"access_token":"token\nInjected"})
            ))
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn reject_untrusted_urls_redirects_and_unbounded_reads() -> Result<()> {
        for input in [
            "http://example.com",
            "https://host@evil.test",
            "https://host/path",
            "https://host?secret",
            "https://host#test",
            "https://host\\@example.com",
        ] {
            assert!(origin(input).is_err());
        }
        for input in ["../x", "7?limit=-1", "foo/bar", "1#", ""] {
            assert!(endpoint("query", &json!({"query_id":input})).is_err());
        }
        assert!(endpoint("query", &json!({"sql":"select 1"})).is_err());
        assert!(endpoint("create_look", &json!({})).is_err());
        assert!(
            endpoint("get_looks", &json!({"title":"hello&limit=-1"}))?
                .ends_with("title=%25hello%26limit%3D-1%25")
        );
        for status in ["302", "401", "500"] {
            let error =
                response(format!("private data\n{status}").as_bytes()).expect_err("fail closed");
            assert!(!error.to_string().contains("private data"));
        }
        Ok(())
    }
}

// A notification is scoped to an immutable saved query. Reject table results,
// changed filters, and connection changes before returning a single number.
pub(super) async fn watch_read(
    account: String,
    input: &Value,
    url: String,
    prior: Option<String>,
) -> Result<Value> {
    let path = endpoint("run_look", input)?;
    let id = input["look_id"].as_str().context("Missing ID")?.to_owned();
    smol::unblock(move || {
        let credentials:Credentials=serde_json::from_slice(&get_generic_password(SERVICE,&account)?)?;
        ensure!(revision().as_ref()==Some(&account)&&url==format!("{}/looks/{id}",credentials.origin),"Different Looker connection");
        let meta=read(&credentials,&format!("looks/{id}?fields=id,query_id,query(fields,filters,filter_expression,query_timezone,model,view,dynamic_fields)"),request)?;
        let query=&meta["query"];
        let qid=meta["query_id"].as_str().context("Missing saved query")?;
        let fields=query["fields"].as_array().context("No fields")?;
        ensure!(fields.len()==1 && query["filters"].is_object() && query["query_timezone"].is_string() && query["filter_expression"].as_str().unwrap_or("").is_empty() && query["dynamic_fields"].as_str().unwrap_or("").is_empty(),"Use one stable saved metric");
        let field=fields[0].as_str().context("Missing metric")?;
        let binding=format!("{account}/{qid}/{field}");
        ensure!(prior.as_ref().is_none_or(|a|a==&binding),"Saved query changed");
        let description=format!("{} · {} · {} · filters {}",credentials.origin,field,query["query_timezone"],query["filters"]);
        ensure!(description.len()<=480,"Review this complex Look directly");
        let data=read(&credentials,&path,request)?;
        ensure!(data.as_array().is_some_and(|v|v.len()==1) && data[0].as_object().is_some_and(|row|row.len()==1) && data[0][field].is_number(),"Expected one numeric aggregate");
        ensure!(revision().as_ref()==Some(&account),"Connection changed");
        let after=read(&credentials,&format!("looks/{id}?fields=query_id"),request)?;
        ensure!(after["query_id"]==qid,"Look changed");
        Ok(serde_json::json!({"value":data[0][field],"definition":description,"account":binding}))
    })
    .await
}
