//! Google Cloud Key Management Service (KEYS.md §2.3). The key is
//! `projects/<p>/locations/<l>/keyRings/<r>/cryptoKeys/<k>`. The access
//! token comes, as with Google's own libraries, from
//! `GOOGLE_OAUTH_ACCESS_TOKEN`, the credentials file
//! `GOOGLE_APPLICATION_CREDENTIALS` names (a service account's key, or a
//! user's sign-in from `gcloud auth application-default login`), that
//! sign-in at its usual place, the service account of a Compute Engine
//! machine, and last `gcloud auth print-access-token`.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use crate::aws_creds::{Lookup, encode};
use crate::{Result, b64, env, from_b64, post, service};

const NAME: &str = "gcp-kms";
const SCOPE: &str = "https://www.googleapis.com/auth/cloudkms";
const TOKEN_URI: &str = "https://oauth2.googleapis.com/token";

fn token() -> Result<String> {
    token_from(&env)
}

fn token_from(get: Lookup<'_>) -> Result<String> {
    if let Some(token) = get("GOOGLE_OAUTH_ACCESS_TOKEN") {
        return Ok(token);
    }
    if let Some(file) = get("GOOGLE_APPLICATION_CREDENTIALS") {
        return from_file(&PathBuf::from(file));
    }
    let well_known = match get("CLOUDSDK_CONFIG") {
        Some(dir) => Some(PathBuf::from(dir)),
        None if cfg!(windows) => get("APPDATA").map(|d| PathBuf::from(d).join("gcloud")),
        None => get("HOME").map(|h| PathBuf::from(h).join(".config/gcloud")),
    }
    .map(|d| d.join("application_default_credentials.json"));
    if let Some(file) = well_known.filter(|f| f.is_file()) {
        return from_file(&file);
    }
    if let Some(token) = metadata(get) {
        return Ok(token);
    }
    gcloud()
}

/// A token from a credentials file Google's tools write.
fn from_file(file: &std::path::Path) -> Result<String> {
    let text = std::fs::read_to_string(file)
        .map_err(|e| service(NAME, format!("{}: {e}", file.display())))?;
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| service(NAME, format!("{}: {e}", file.display())))?;
    let field = |name: &str| {
        v[name]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| service(NAME, format!("{} has no {name}", file.display())))
    };
    let token_uri = v["token_uri"].as_str().unwrap_or(TOKEN_URI).to_owned();
    let form = match v["type"].as_str() {
        Some("service_account") => {
            let assertion = service_account_jwt(
                &field("client_email")?,
                &field("private_key")?,
                v["private_key_id"].as_str(),
                &token_uri,
                jiff::Timestamp::now().as_second(),
            )?;
            format!(
                "grant_type={}&assertion={assertion}",
                encode("urn:ietf:params:oauth:grant-type:jwt-bearer")
            )
        }
        Some("authorized_user") => format!(
            "grant_type=refresh_token&client_id={}&client_secret={}&refresh_token={}",
            encode(&field("client_id")?),
            encode(&field("client_secret")?),
            encode(&field("refresh_token")?)
        ),
        other => {
            return Err(service(
                NAME,
                format!(
                    "{}: credentials of type {other:?} are not read; use a service account key",
                    file.display()
                ),
            ));
        }
    };
    let answer = request(
        reqwest::Method::POST,
        &token_uri,
        &[(
            "content-type",
            "application/x-www-form-urlencoded".to_owned(),
        )],
        Some(form),
        Duration::from_secs(30),
    )?;
    access_token(&answer)
}

fn access_token(answer: &str) -> Result<String> {
    let v: Value =
        serde_json::from_str(answer).map_err(|e| service(NAME, format!("token answer: {e}")))?;
    v["access_token"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| service(NAME, "the token answer holds no access_token"))
}

fn b64url(bytes: &[u8]) -> String {
    data_encoding::BASE64URL_NOPAD.encode(bytes)
}

/// The signed request for a token of a service account (RFC 7523).
fn service_account_jwt(
    email: &str,
    pem: &str,
    key_id: Option<&str>,
    audience: &str,
    now: i64,
) -> Result<String> {
    let body: String = pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect::<String>();
    let der = data_encoding::BASE64
        .decode(body.trim().as_bytes())
        .map_err(|_| service(NAME, "the private key is not PEM"))?;
    let key = aws_lc_rs::rsa::KeyPair::from_pkcs8(&der)
        .map_err(|_| service(NAME, "the private key is not an RSA key in PKCS#8"))?;
    let mut header = json!({ "alg": "RS256", "typ": "JWT" });
    if let Some(id) = key_id {
        header["kid"] = json!(id);
    }
    let claims = json!({
        "iss": email,
        "scope": SCOPE,
        "aud": audience,
        "iat": now,
        "exp": now + 3600,
    });
    let signed = format!(
        "{}.{}",
        b64url(header.to_string().as_bytes()),
        b64url(claims.to_string().as_bytes())
    );
    let mut signature = vec![0; key.public_modulus_len()];
    key.sign(
        &aws_lc_rs::signature::RSA_PKCS1_SHA256,
        &aws_lc_rs::rand::SystemRandom::new(),
        signed.as_bytes(),
        &mut signature,
    )
    .map_err(|_| service(NAME, "cannot sign with the private key"))?;
    Ok(format!("{signed}.{}", b64url(&signature)))
}

/// The token of a Compute Engine machine's service account; `None` where
/// there is no metadata server.
fn metadata(get: Lookup<'_>) -> Option<String> {
    let host = get("GCE_METADATA_HOST").unwrap_or_else(|| "metadata.google.internal".to_owned());
    let base = if host.contains("://") {
        host
    } else {
        format!("http://{host}")
    };
    let answer = request(
        reqwest::Method::GET,
        &format!("{base}/computeMetadata/v1/instance/service-accounts/default/token"),
        &[("metadata-flavor", "Google".to_owned())],
        None,
        Duration::from_secs(2),
    )
    .ok()?;
    access_token(&answer).ok()
}

fn gcloud() -> Result<String> {
    let output = Command::new("gcloud")
        .args(["auth", "print-access-token"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            service(
                NAME,
                format!(
                    "no credentials: set GOOGLE_APPLICATION_CREDENTIALS or install gcloud: {e}"
                ),
            )
        })?;
    if !output.status.success() {
        return Err(service(
            NAME,
            String::from_utf8_lossy(&output.stderr).trim(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn request(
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
    let mut builder = client.request(method, url);
    for (name, value) in headers {
        builder = builder.header(*name, value);
    }
    if let Some(body) = body {
        builder = builder.body(body);
    }
    let response = builder.send().map_err(|e| service(NAME, e))?;
    let status = response.status();
    let text = response.text().map_err(|e| service(NAME, e))?;
    if !status.is_success() {
        return Err(service(NAME, format!("{url}: {status}: {}", text.trim())));
    }
    Ok(text)
}

fn call(key: &str, operation: &str, body: &serde_json::Value) -> Result<serde_json::Value> {
    let endpoint = env("APEIRON_GCP_KMS_ENDPOINT")
        .unwrap_or_else(|| "https://cloudkms.googleapis.com".to_owned());
    let url = format!("{}/v1/{key}:{operation}", endpoint.trim_end_matches('/'));
    let headers = [
        ("Authorization", format!("Bearer {}", token()?)),
        ("Content-Type", "application/json".to_owned()),
    ];
    post(NAME, &url, &headers, body)
}

pub(crate) fn wrap(key: &str, kek: &[u8; 32]) -> Result<String> {
    let answer = call(key, "encrypt", &json!({ "plaintext": b64(kek) }))?;
    answer["ciphertext"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| service(NAME, "no ciphertext in the answer"))
}

pub(crate) fn unwrap(key: &str, wrapped: &str) -> Result<Vec<u8>> {
    let answer = call(key, "decrypt", &json!({ "ciphertext": wrapped }))?;
    let plain = answer["plaintext"]
        .as_str()
        .ok_or_else(|| service(NAME, "no plaintext in the answer"))?;
    from_b64(NAME, plain)
}

#[cfg(test)]
mod tests {
    use aws_lc_rs::encoding::AsDer;
    use aws_lc_rs::signature::KeyPair;

    use super::*;

    #[test]
    fn a_service_account_signs_its_request() {
        let key = aws_lc_rs::rsa::KeyPair::generate(aws_lc_rs::rsa::KeySize::Rsa2048).unwrap();
        let der = key.as_der().unwrap();
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            data_encoding::BASE64.encode(der.as_ref())
        );
        let jwt = service_account_jwt(
            "sa@p.iam.gserviceaccount.com",
            &pem,
            Some("k1"),
            TOKEN_URI,
            1000,
        )
        .unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let claims: Value = serde_json::from_slice(
            &data_encoding::BASE64URL_NOPAD
                .decode(parts[1].as_bytes())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(claims["iss"], "sa@p.iam.gserviceaccount.com");
        assert_eq!(claims["scope"], SCOPE);
        assert_eq!(claims["exp"], 4600);
        let signature = data_encoding::BASE64URL_NOPAD
            .decode(parts[2].as_bytes())
            .unwrap();
        aws_lc_rs::signature::UnparsedPublicKey::new(
            &aws_lc_rs::signature::RSA_PKCS1_2048_8192_SHA256,
            key.public_key().as_ref(),
        )
        .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)
        .unwrap();
        assert!(service_account_jwt("x", "not a key", None, TOKEN_URI, 0).is_err());
    }

    #[test]
    fn an_access_token_in_the_environment_comes_first() {
        let get = |k: &str| (k == "GOOGLE_OAUTH_ACCESS_TOKEN").then(|| "T".to_owned());
        assert_eq!(token_from(&get).unwrap(), "T");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("creds.json");
        std::fs::write(&file, r#"{"type":"external_account"}"#).unwrap();
        let path = file.to_string_lossy().into_owned();
        let get = move |k: &str| (k == "GOOGLE_APPLICATION_CREDENTIALS").then(|| path.clone());
        let e = token_from(&get).unwrap_err().to_string();
        assert!(e.contains("external_account"), "{e}");
    }
}
