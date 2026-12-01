//! Where AWS credentials come from (KEYS.md §2.2), in the order of AWS's own
//! tools: the environment, the profile of the shared files (keys, a
//! `credential_process`, single sign-on, or a role assumed from another
//! profile), a web identity such as that of an EKS pod, the container
//! credentials of ECS, and last the role of an EC2 instance.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;

use crate::aws::{Creds, sign};
use crate::{Result, service};

const NAME: &str = "aws-kms";
/// How long the metadata services of EC2 and ECS may take: they answer at
/// once where they exist, and elsewhere nothing answers.
const LOCAL_TIMEOUT: Duration = Duration::from_secs(2);

/// Reads a setting such as an environment variable.
pub(crate) type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The credentials and, when the profile names one, its region.
pub(crate) fn resolve(get: Lookup<'_>) -> Result<(Creds, Option<String>)> {
    if let Some(access) = get("AWS_ACCESS_KEY_ID") {
        let secret = get("AWS_SECRET_ACCESS_KEY")
            .ok_or_else(|| service(NAME, "AWS_SECRET_ACCESS_KEY is not set"))?;
        let creds = Creds {
            access,
            secret,
            token: get("AWS_SESSION_TOKEN"),
        };
        return Ok((creds, None));
    }
    let files = Files::read(get);
    let chosen = get("AWS_PROFILE");
    let name = chosen.clone().unwrap_or_else(|| "default".to_owned());
    match files.profile(&name) {
        Some(profile) => {
            let region = profile.get("region");
            return Ok((from_profile(get, &files, &name, 0)?, region));
        }
        None if chosen.is_some() => {
            return Err(service(NAME, format!("there is no profile {name:?}")));
        }
        None => {}
    }
    if let (Some(file), Some(role)) = (get("AWS_WEB_IDENTITY_TOKEN_FILE"), get("AWS_ROLE_ARN")) {
        return Ok((web_identity(get, &file, &role, None)?, None));
    }
    if let Some(creds) = container(get)? {
        return Ok((creds, None));
    }
    if get("AWS_EC2_METADATA_DISABLED").is_some_and(|v| v.eq_ignore_ascii_case("true")) {
        return Err(no_credentials());
    }
    instance(get).map(|c| (c, None))
}

fn no_credentials() -> crate::Error {
    service(
        NAME,
        "no credentials: set AWS_ACCESS_KEY_ID, name a profile in AWS_PROFILE, or run on AWS with a role",
    )
}

/// A section of an INI file: its keys in lower case.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Section(Vec<(String, String)>);

impl Section {
    fn get(&self, key: &str) -> Option<String> {
        self.0
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .filter(|v| !v.is_empty())
    }
}

/// The sections of an INI file as AWS writes them. Indented lines belong to
/// a nested setting, such as `s3 =`, and are skipped.
pub(crate) fn parse_ini(text: &str) -> Vec<(String, Section)> {
    let mut sections: Vec<(String, Section)> = Vec::new();
    for line in text.lines() {
        if line.starts_with([' ', '\t']) {
            continue;
        }
        let line = line.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.push((name.trim().to_owned(), Section::default()));
        } else if let (Some((k, v)), Some((_, section))) =
            (line.split_once('='), sections.last_mut())
        {
            section
                .0
                .push((k.trim().to_ascii_lowercase(), v.trim().to_owned()));
        }
    }
    sections
}

/// The shared `config` and `credentials` files.
#[derive(Default)]
struct Files {
    config: Vec<(String, Section)>,
    credentials: Vec<(String, Section)>,
    home: Option<PathBuf>,
}

impl Files {
    fn read(get: Lookup<'_>) -> Self {
        let home = get("HOME")
            .or_else(|| get("USERPROFILE"))
            .map(PathBuf::from);
        let path = |var: &str, file: &str| {
            get(var)
                .map(PathBuf::from)
                .or_else(|| home.as_ref().map(|h| h.join(".aws").join(file)))
        };
        let load = |p: Option<PathBuf>| {
            p.and_then(|p| std::fs::read_to_string(p).ok())
                .map(|t| parse_ini(&t))
                .unwrap_or_default()
        };
        Files {
            config: load(path("AWS_CONFIG_FILE", "config")),
            credentials: load(path("AWS_SHARED_CREDENTIALS_FILE", "credentials")),
            home,
        }
    }

    fn section(list: &[(String, Section)], name: &str) -> Option<Section> {
        let found: Vec<&Section> = list
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, s)| s)
            .collect();
        (!found.is_empty()).then(|| Section(found.into_iter().flat_map(|s| s.0.clone()).collect()))
    }

    /// A profile: its `config` section, with what `credentials` says over it.
    fn profile(&self, name: &str) -> Option<Section> {
        let config_name = if name == "default" {
            "default".to_owned()
        } else {
            format!("profile {name}")
        };
        let config = Self::section(&self.config, &config_name).or_else(|| {
            (name == "default")
                .then(|| Self::section(&self.config, "profile default"))
                .flatten()
        });
        let credentials = Self::section(&self.credentials, name);
        if config.is_none() && credentials.is_none() {
            return None;
        }
        let mut merged = config.unwrap_or_default();
        merged.0.extend(credentials.unwrap_or_default().0);
        Some(merged)
    }
}

/// Roles assumed from roles: AWS's tools stop at a few as well.
const MAX_CHAIN: usize = 4;

fn from_profile(get: Lookup<'_>, files: &Files, name: &str, depth: usize) -> Result<Creds> {
    let profile = files
        .profile(name)
        .ok_or_else(|| service(NAME, format!("there is no profile {name:?}")))?;
    let region = profile.get("region").or_else(|| get("AWS_REGION"));
    if let Some(role) = profile.get("role_arn") {
        if depth >= MAX_CHAIN {
            return Err(service(NAME, "too many roles assumed one from another"));
        }
        if let Some(file) = profile.get("web_identity_token_file") {
            return web_identity(get, &file, &role, profile.get("role_session_name"));
        }
        let source = if let Some(source) = profile.get("source_profile") {
            if source == name {
                // A profile may hold its own keys and name itself as source.
                static_keys(&profile).ok_or_else(|| {
                    service(
                        NAME,
                        format!("profile {name:?} names itself but holds no keys"),
                    )
                })?
            } else {
                from_profile(get, files, &source, depth + 1)?
            }
        } else {
            match profile.get("credential_source").as_deref() {
                Some("Environment") => resolve_env(get)?,
                Some("EcsContainer") => container(get)?.ok_or_else(no_credentials)?,
                Some("Ec2InstanceMetadata") => instance(get)?,
                _ => {
                    return Err(service(
                        NAME,
                        format!(
                            "profile {name:?} has role_arn without source_profile or credential_source"
                        ),
                    ));
                }
            }
        };
        let region = region.unwrap_or_else(|| "us-east-1".to_owned());
        return assume_role(get, &source, &role, &profile, &region);
    }
    if let Some(command) = profile.get("credential_process") {
        return credential_process(&command);
    }
    if profile.get("sso_account_id").is_some() {
        return sso(get, files, &profile);
    }
    static_keys(&profile)
        .ok_or_else(|| service(NAME, format!("profile {name:?} holds no credentials")))
}

fn static_keys(profile: &Section) -> Option<Creds> {
    Some(Creds {
        access: profile.get("aws_access_key_id")?,
        secret: profile.get("aws_secret_access_key")?,
        token: profile.get("aws_session_token"),
    })
}

fn resolve_env(get: Lookup<'_>) -> Result<Creds> {
    Ok(Creds {
        access: get("AWS_ACCESS_KEY_ID")
            .ok_or_else(|| service(NAME, "AWS_ACCESS_KEY_ID is not set"))?,
        secret: get("AWS_SECRET_ACCESS_KEY")
            .ok_or_else(|| service(NAME, "AWS_SECRET_ACCESS_KEY is not set"))?,
        token: get("AWS_SESSION_TOKEN"),
    })
}

/// Credentials in the JSON a `credential_process` prints.
fn from_json(v: &Value, access: &str, secret: &str, token: &str) -> Option<Creds> {
    Some(Creds {
        access: v[access].as_str()?.to_owned(),
        secret: v[secret].as_str()?.to_owned(),
        token: v[token].as_str().map(str::to_owned),
    })
}

fn credential_process(command: &str) -> Result<Creds> {
    let mut shell = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.arg("/C");
        c
    } else {
        let mut c = Command::new("sh");
        c.arg("-c");
        c
    };
    let output = shell
        .arg(command)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| service(NAME, format!("credential_process: {e}")))?;
    if !output.status.success() {
        return Err(service(
            NAME,
            format!("credential_process failed: {}", output.status),
        ));
    }
    let v: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| service(NAME, format!("credential_process did not print JSON: {e}")))?;
    from_json(&v, "AccessKeyId", "SecretAccessKey", "SessionToken").ok_or_else(|| {
        service(
            NAME,
            "credential_process printed no AccessKeyId or SecretAccessKey",
        )
    })
}

/// Single sign-on: the token `aws sso login` cached, traded for the role's
/// credentials.
fn sso(get: Lookup<'_>, files: &Files, profile: &Section) -> Result<Creds> {
    let missing = |what: &str| service(NAME, format!("the profile has no {what}"));
    let account = profile
        .get("sso_account_id")
        .ok_or_else(|| missing("sso_account_id"))?;
    let role = profile
        .get("sso_role_name")
        .ok_or_else(|| missing("sso_role_name"))?;
    // A named session keeps its settings in a section of its own; older
    // profiles hold them themselves, and their cache is named by the URL.
    let (settings, cache_name) = match profile.get("sso_session") {
        Some(session) => (
            Files::section(&files.config, &format!("sso-session {session}"))
                .ok_or_else(|| service(NAME, format!("there is no sso-session {session:?}")))?,
            session,
        ),
        None => (
            profile.clone(),
            profile
                .get("sso_start_url")
                .ok_or_else(|| missing("sso_start_url"))?,
        ),
    };
    let region = settings
        .get("sso_region")
        .ok_or_else(|| missing("sso_region"))?;
    let digest = aws_lc_rs::digest::digest(
        &aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY,
        cache_name.as_bytes(),
    );
    let hex: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let home = files
        .home
        .as_ref()
        .ok_or_else(|| service(NAME, "no home folder to find the sign-on cache in"))?;
    let cache = home.join(".aws/sso/cache").join(format!("{hex}.json"));
    let login = || service(NAME, "the single sign-on has ended; run `aws sso login`");
    let cached: Value = std::fs::read(&cache)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or_else(login)?;
    let token = cached["accessToken"].as_str().ok_or_else(login)?;
    if let Some(expires) = cached["expiresAt"].as_str()
        && expires
            .parse::<jiff::Timestamp>()
            .is_ok_and(|t| t <= jiff::Timestamp::now())
    {
        return Err(login());
    }
    let portal = get("AWS_ENDPOINT_URL_SSO")
        .unwrap_or_else(|| format!("https://portal.sso.{region}.amazonaws.com"));
    let url = format!(
        "{}/federation/credentials?role_name={}&account_id={}",
        portal.trim_end_matches('/'),
        encode(&role),
        encode(&account)
    );
    let answer = http(
        reqwest::Method::GET,
        &url,
        &[("x-amz-sso_bearer_token", token.to_owned())],
        None,
        Duration::from_secs(30),
    )?;
    let v: Value = serde_json::from_str(&answer)
        .map_err(|e| service(NAME, format!("single sign-on answer: {e}")))?;
    from_json(
        &v["roleCredentials"],
        "accessKeyId",
        "secretAccessKey",
        "sessionToken",
    )
    .ok_or_else(|| service(NAME, "the single sign-on answer holds no credentials"))
}

/// Percent-encodes a value of a query or a form.
pub(crate) fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The text between `<tag>` and `</tag>` of an STS answer.
pub(crate) fn xml_value(xml: &str, tag: &str) -> Option<String> {
    let start = xml.find(&format!("<{tag}>"))? + tag.len() + 2;
    let end = start + xml[start..].find(&format!("</{tag}>"))?;
    Some(
        xml[start..end]
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'"),
    )
}

fn from_sts(xml: &str) -> Result<Creds> {
    Ok(Creds {
        access: xml_value(xml, "AccessKeyId")
            .ok_or_else(|| service(NAME, "STS gave no AccessKeyId"))?,
        secret: xml_value(xml, "SecretAccessKey")
            .ok_or_else(|| service(NAME, "STS gave no SecretAccessKey"))?,
        token: xml_value(xml, "SessionToken"),
    })
}

fn sts_endpoint(get: Lookup<'_>, region: &str) -> String {
    get("AWS_ENDPOINT_URL_STS")
        .or_else(|| get("AWS_ENDPOINT_URL"))
        .unwrap_or_else(|| format!("https://sts.{region}.amazonaws.com"))
        .trim_end_matches('/')
        .to_owned()
}

fn session_name(given: Option<String>) -> String {
    given.unwrap_or_else(|| format!("apeiron-{}", jiff::Timestamp::now().as_second()))
}

fn assume_role(
    get: Lookup<'_>,
    source: &Creds,
    role: &str,
    profile: &Section,
    region: &str,
) -> Result<Creds> {
    let mut body = format!(
        "Action=AssumeRole&Version=2011-06-15&RoleArn={}&RoleSessionName={}",
        encode(role),
        encode(&session_name(profile.get("role_session_name")))
    );
    if let Some(id) = profile.get("external_id") {
        body.push_str(&format!("&ExternalId={}", encode(&id)));
    }
    let endpoint = sts_endpoint(get, region);
    let host = endpoint
        .split_once("://")
        .map_or(endpoint.as_str(), |(_, h)| h)
        .to_owned();
    let headers = sign(
        source,
        "POST",
        &host,
        vec![(
            "content-type",
            "application/x-www-form-urlencoded; charset=utf-8".to_owned(),
        )],
        &body,
        region,
        "sts",
        jiff::Timestamp::now(),
    );
    let answer = http(
        reqwest::Method::POST,
        &format!("{endpoint}/"),
        &headers,
        Some(body),
        Duration::from_secs(30),
    )?;
    from_sts(&answer)
}

fn web_identity(get: Lookup<'_>, file: &str, role: &str, name: Option<String>) -> Result<Creds> {
    let token = std::fs::read_to_string(file)
        .map_err(|e| service(NAME, format!("web identity token {file}: {e}")))?;
    let body = format!(
        "Action=AssumeRoleWithWebIdentity&Version=2011-06-15&RoleArn={}&RoleSessionName={}&WebIdentityToken={}",
        encode(role),
        encode(&session_name(name.or_else(|| get("AWS_ROLE_SESSION_NAME")))),
        encode(token.trim())
    );
    let region = get("AWS_REGION")
        .or_else(|| get("AWS_DEFAULT_REGION"))
        .unwrap_or_else(|| "us-east-1".to_owned());
    let answer = http(
        reqwest::Method::POST,
        &format!("{}/", sts_endpoint(get, &region)),
        &[(
            "content-type",
            "application/x-www-form-urlencoded; charset=utf-8".to_owned(),
        )],
        Some(body),
        Duration::from_secs(30),
    )?;
    from_sts(&answer)
}

/// The credentials ECS gives a task, when it runs in one.
fn container(get: Lookup<'_>) -> Result<Option<Creds>> {
    let url = match (
        get("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI"),
        get("AWS_CONTAINER_CREDENTIALS_FULL_URI"),
    ) {
        (Some(relative), _) => format!("http://169.254.170.2{relative}"),
        (None, Some(full)) => full,
        (None, None) => return Ok(None),
    };
    let mut headers = Vec::new();
    let token = match get("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE") {
        Some(file) => Some(
            std::fs::read_to_string(&file)
                .map_err(|e| service(NAME, format!("{file}: {e}")))?
                .trim()
                .to_owned(),
        ),
        None => get("AWS_CONTAINER_AUTHORIZATION_TOKEN"),
    };
    if let Some(token) = token {
        headers.push(("authorization", token));
    }
    let answer = http(reqwest::Method::GET, &url, &headers, None, LOCAL_TIMEOUT)?;
    let v: Value = serde_json::from_str(&answer)
        .map_err(|e| service(NAME, format!("container credentials: {e}")))?;
    from_json(&v, "AccessKeyId", "SecretAccessKey", "Token")
        .map(Some)
        .ok_or_else(|| service(NAME, "the container credentials are incomplete"))
}

/// The role of the EC2 instance, through its metadata service (IMDSv2).
fn instance(get: Lookup<'_>) -> Result<Creds> {
    let base = get("AWS_EC2_METADATA_SERVICE_ENDPOINT")
        .unwrap_or_else(|| "http://169.254.169.254".to_owned());
    let base = base.trim_end_matches('/');
    let token = http(
        reqwest::Method::PUT,
        &format!("{base}/latest/api/token"),
        &[("x-aws-ec2-metadata-token-ttl-seconds", "21600".to_owned())],
        None,
        LOCAL_TIMEOUT,
    )
    .map_err(|_| no_credentials())?;
    let auth = [("x-aws-ec2-metadata-token", token.trim().to_owned())];
    let path = format!("{base}/latest/meta-data/iam/security-credentials/");
    let roles = http(reqwest::Method::GET, &path, &auth, None, LOCAL_TIMEOUT)
        .map_err(|_| service(NAME, "this EC2 instance has no role"))?;
    let role = roles
        .lines()
        .next()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .ok_or_else(|| service(NAME, "this EC2 instance has no role"))?;
    let answer = http(
        reqwest::Method::GET,
        &format!("{path}{role}"),
        &auth,
        None,
        LOCAL_TIMEOUT,
    )?;
    let v: Value = serde_json::from_str(&answer)
        .map_err(|e| service(NAME, format!("instance credentials: {e}")))?;
    from_json(&v, "AccessKeyId", "SecretAccessKey", "Token")
        .ok_or_else(|| service(NAME, "the instance credentials are incomplete"))
}

fn http(
    method: reqwest::Method,
    url: &str,
    headers: &[(&str, String)],
    body: Option<String>,
    timeout: Duration,
) -> Result<String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|e| service(NAME, e))?;
    let mut request = client.request(method, url);
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    if let Some(body) = body {
        request = request.body(body);
    }
    let response = request.send().map_err(|e| service(NAME, e))?;
    let status = response.status();
    let text = response.text().map_err(|e| service(NAME, e))?;
    if !status.is_success() {
        return Err(service(NAME, format!("{url}: {status}: {}", text.trim())));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    use super::*;

    fn lookup(vars: &[(&str, String)]) -> impl Fn(&str) -> Option<String> + use<> {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect();
        move |k| map.get(k).cloned()
    }

    /// Answers each request with the body `answer` gives for its method and
    /// path, as the metadata services do; the requests it saw are returned
    /// through the thread.
    fn serve(
        answer: fn(&str, &str) -> (u16, String),
        requests: usize,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for stream in listener.incoming().take(requests) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                    if line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let mut parts = head.split_whitespace();
                let (method, path) = (parts.next().unwrap(), parts.next().unwrap());
                let (status, text) = answer(method, path);
                seen.push(head.clone() + &String::from_utf8_lossy(&body));
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                    text.len()
                )
                .unwrap();
            }
            seen
        });
        (url, handle)
    }

    #[test]
    fn ini_files_are_read_as_aws_writes_them() {
        let text = "# comment\n[default]\nregion = eu-west-1\ns3 =\n  max_concurrent_requests = 2\n\n[profile dev]\nAWS_Access_Key_Id=AK\naws_secret_access_key = SK ; not a comment\n";
        let sections = parse_ini(text);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].1.get("region").as_deref(), Some("eu-west-1"));
        assert_eq!(sections[0].1.get("max_concurrent_requests"), None);
        assert_eq!(sections[1].0, "profile dev");
        assert_eq!(
            sections[1].1.get("aws_access_key_id").as_deref(),
            Some("AK")
        );
    }

    #[test]
    fn profiles_give_keys_processes_and_regions() {
        let dir = tempfile::tempdir().unwrap();
        let aws = dir.path().join(".aws");
        std::fs::create_dir(&aws).unwrap();
        std::fs::write(
            aws.join("config"),
            "[default]\nregion = eu-central-1\n[profile tool]\ncredential_process = printf '{\"Version\":1,\"AccessKeyId\":\"PK\",\"SecretAccessKey\":\"PS\",\"SessionToken\":\"PT\"}'\n",
        )
        .unwrap();
        std::fs::write(
            aws.join("credentials"),
            "[default]\naws_access_key_id = DK\naws_secret_access_key = DS\n",
        )
        .unwrap();
        let home = dir.path().to_string_lossy().into_owned();
        let get = lookup(&[("HOME", home.clone())]);
        let (creds, region) = resolve(&get).unwrap();
        assert_eq!((creds.access.as_str(), creds.secret.as_str()), ("DK", "DS"));
        assert_eq!(region.as_deref(), Some("eu-central-1"));

        #[cfg(unix)]
        {
            let get = lookup(&[("HOME", home.clone()), ("AWS_PROFILE", "tool".to_owned())]);
            let (creds, _) = resolve(&get).unwrap();
            assert_eq!(creds.access, "PK");
            assert_eq!(creds.token.as_deref(), Some("PT"));
        }

        let get = lookup(&[("HOME", home), ("AWS_PROFILE", "none".to_owned())]);
        assert!(resolve(&get).is_err());

        // The environment comes first.
        let get = lookup(&[
            ("AWS_ACCESS_KEY_ID", "EK".to_owned()),
            ("AWS_SECRET_ACCESS_KEY", "ES".to_owned()),
        ]);
        assert_eq!(resolve(&get).unwrap().0.access, "EK");
    }

    #[test]
    fn single_sign_on_trades_the_cached_token() {
        let (url, server) = serve(
            |_, path| {
                assert!(
                    path.contains("role_name=Backup&account_id=111122223333"),
                    "{path}"
                );
                (
                    200,
                    r#"{"roleCredentials":{"accessKeyId":"SK","secretAccessKey":"SS","sessionToken":"ST","expiration":1}}"#.to_owned(),
                )
            },
            1,
        );
        let dir = tempfile::tempdir().unwrap();
        let aws = dir.path().join(".aws");
        std::fs::create_dir_all(aws.join("sso/cache")).unwrap();
        std::fs::write(
            aws.join("config"),
            "[profile work]\nsso_session = corp\nsso_account_id = 111122223333\nsso_role_name = Backup\n[sso-session corp]\nsso_region = eu-west-1\nsso_start_url = https://corp.awsapps.com/start\n",
        )
        .unwrap();
        let get = lookup(&[
            ("HOME", dir.path().to_string_lossy().into_owned()),
            ("AWS_PROFILE", "work".to_owned()),
            ("AWS_ENDPOINT_URL_SSO", url),
        ]);
        let Err(e) = resolve(&get) else {
            panic!("no token is cached")
        };
        assert!(e.to_string().contains("aws sso login"), "{e}");

        // The cache is named by the SHA-1 of the session's name.
        let digest =
            aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY, b"corp");
        let hex: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        let cache = aws.join(format!("sso/cache/{hex}.json"));
        std::fs::write(
            &cache,
            r#"{"accessToken":"old","expiresAt":"2020-01-01T00:00:00Z"}"#,
        )
        .unwrap();
        assert!(resolve(&get).is_err(), "an ended sign-on is not used");
        std::fs::write(
            &cache,
            r#"{"accessToken":"BEARER","expiresAt":"2999-01-01T00:00:00Z"}"#,
        )
        .unwrap();
        let (creds, _) = resolve(&get).unwrap();
        assert_eq!(creds.access, "SK");
        assert_eq!(creds.token.as_deref(), Some("ST"));
        let seen = server.join().unwrap();
        assert!(
            seen[0]
                .to_ascii_lowercase()
                .contains("x-amz-sso_bearer_token: bearer")
        );
    }

    #[test]
    fn an_instance_role_comes_from_the_metadata_service() {
        let (url, server) = serve(
            |method, path| match (method, path) {
                ("PUT", "/latest/api/token") => (200, "TOKEN".to_owned()),
                ("GET", "/latest/meta-data/iam/security-credentials/") => {
                    (200, "backup-role\n".to_owned())
                }
                ("GET", "/latest/meta-data/iam/security-credentials/backup-role") => (
                    200,
                    r#"{"Code":"Success","AccessKeyId":"IK","SecretAccessKey":"IS","Token":"IT"}"#
                        .to_owned(),
                ),
                _ => (404, String::new()),
            },
            3,
        );
        let get = lookup(&[
            ("HOME", "/nonexistent".to_owned()),
            ("AWS_EC2_METADATA_SERVICE_ENDPOINT", url),
        ]);
        let (creds, _) = resolve(&get).unwrap();
        assert_eq!(creds.access, "IK");
        assert_eq!(creds.token.as_deref(), Some("IT"));
        let seen = server.join().unwrap();
        assert!(
            seen[1]
                .to_ascii_lowercase()
                .contains("x-aws-ec2-metadata-token: token")
        );
    }

    #[test]
    fn a_role_is_assumed_with_the_source_profile() {
        let (url, server) = serve(
            |_, _| {
                (
                    200,
                    "<AssumeRoleResponse><AssumeRoleResult><Credentials><AccessKeyId>RK</AccessKeyId><SecretAccessKey>R&amp;S</SecretAccessKey><SessionToken>RT</SessionToken></Credentials></AssumeRoleResult></AssumeRoleResponse>".to_owned(),
                )
            },
            1,
        );
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".aws")).unwrap();
        std::fs::write(
            dir.path().join(".aws/config"),
            "[profile base]\naws_access_key_id = BK\naws_secret_access_key = BS\n[profile admin]\nrole_arn = arn:aws:iam::1:role/Admin\nsource_profile = base\nregion = eu-west-1\n",
        )
        .unwrap();
        let get = lookup(&[
            ("HOME", dir.path().to_string_lossy().into_owned()),
            ("AWS_PROFILE", "admin".to_owned()),
            ("AWS_ENDPOINT_URL_STS", url),
        ]);
        let (creds, region) = resolve(&get).unwrap();
        assert_eq!(
            (creds.access.as_str(), creds.secret.as_str()),
            ("RK", "R&S")
        );
        assert_eq!(region.as_deref(), Some("eu-west-1"));
        let seen = server.join().unwrap();
        assert!(seen[0].contains("Credential=BK/"), "{}", seen[0]);
        assert!(seen[0].contains("/eu-west-1/sts/aws4_request"));
        assert!(seen[0].contains("RoleArn=arn%3Aaws%3Aiam%3A%3A1%3Arole%2FAdmin"));
    }
}
