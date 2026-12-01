//! AWS Key Management Service (KEYS.md §2.2), signed with Signature
//! Version 4. The key is a key id, an ARN or an alias; the credentials come
//! from where AWS's own tools find them ([`crate::aws_creds`]), the region
//! from the ARN, `AWS_REGION` or the profile, and `AWS_ENDPOINT_URL_KMS` or
//! `AWS_ENDPOINT_URL` names another endpoint.

use hmac::{Hmac, KeyInit, Mac};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Result, b64, env, from_b64, post, service};

const NAME: &str = "aws-kms";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    // HMAC takes a key of any length.
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).unwrap_or_else(|_| unreachable!());
    mac.update(data.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

/// Credentials to sign with.
pub(crate) struct Creds {
    pub(crate) access: String,
    pub(crate) secret: String,
    pub(crate) token: Option<String>,
}

fn region(key: &str, profile: Option<String>) -> Result<String> {
    if let Some(rest) = key.strip_prefix("arn:")
        && let Some(r) = rest.split(':').nth(2).filter(|r| !r.is_empty())
    {
        return Ok(r.to_owned());
    }
    env("AWS_REGION")
        .or_else(|| env("AWS_DEFAULT_REGION"))
        .or(profile)
        .ok_or_else(|| service(NAME, "name the region in AWS_REGION or use a key ARN"))
}

/// Signs a POST to `/` of `host` with Signature Version 4: the headers to
/// send, `host` left out as the client sets it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sign(
    creds: &Creds,
    method: &str,
    host: &str,
    mut headers: Vec<(&'static str, String)>,
    payload: &str,
    region: &str,
    service_name: &str,
    now: jiff::Timestamp,
) -> Vec<(&'static str, String)> {
    let amz_date = now.strftime("%Y%m%dT%H%M%SZ").to_string();
    let date = &amz_date[..8];
    headers.push(("host", host.to_owned()));
    headers.push(("x-amz-date", amz_date.clone()));
    if let Some(token) = &creds.token {
        headers.push(("x-amz-security-token", token.clone()));
    }
    headers.sort_by(|a, b| a.0.cmp(b.0));
    let canonical_headers: String = headers
        .iter()
        .map(|(k, v)| format!("{k}:{}\n", v.trim()))
        .collect();
    let signed: Vec<&str> = headers.iter().map(|(k, _)| *k).collect();
    let signed = signed.join(";");
    let canonical = format!(
        "{method}\n/\n\n{canonical_headers}\n{signed}\n{}",
        hex(&Sha256::digest(payload.as_bytes()))
    );
    let scope = format!("{date}/{region}/{service_name}/aws4_request");
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex(&Sha256::digest(canonical.as_bytes()))
    );
    let k_date = hmac(format!("AWS4{}", creds.secret).as_bytes(), date);
    let k_region = hmac(&k_date, region);
    let k_service = hmac(&k_region, service_name);
    let k_signing = hmac(&k_service, "aws4_request");
    let signature = hex(&hmac(&k_signing, &to_sign));
    headers.push((
        "authorization",
        format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={signature}",
            creds.access
        ),
    ));
    headers.retain(|(k, _)| *k != "host");
    headers
}

/// Calls the KMS operation `target`, such as `Encrypt`.
fn call(key: &str, target: &str, body: &Value) -> Result<Value> {
    let (creds, profile_region) = crate::aws_creds::resolve(&env)?;
    let region = region(key, profile_region)?;
    let endpoint = env("AWS_ENDPOINT_URL_KMS")
        .or_else(|| env("AWS_ENDPOINT_URL"))
        .unwrap_or_else(|| format!("https://kms.{region}.amazonaws.com"));
    let endpoint = endpoint.trim_end_matches('/').to_owned();
    let host = endpoint
        .split_once("://")
        .map_or(endpoint.as_str(), |(_, h)| h)
        .to_owned();
    let headers = sign(
        &creds,
        "POST",
        &host,
        vec![
            ("content-type", "application/x-amz-json-1.1".to_owned()),
            ("x-amz-target", format!("TrentService.{target}")),
        ],
        &body.to_string(),
        &region,
        "kms",
        jiff::Timestamp::now(),
    );
    post(NAME, &format!("{endpoint}/"), &headers, body)
}

pub(crate) fn wrap(key: &str, kek: &[u8; 32]) -> Result<String> {
    let answer = call(
        key,
        "Encrypt",
        &json!({ "KeyId": key, "Plaintext": b64(kek) }),
    )?;
    answer["CiphertextBlob"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| service(NAME, "no CiphertextBlob in the answer"))
}

pub(crate) fn unwrap(key: &str, wrapped: &str) -> Result<Vec<u8>> {
    let answer = call(
        key,
        "Decrypt",
        &json!({ "KeyId": key, "CiphertextBlob": wrapped }),
    )?;
    let plain = answer["Plaintext"]
        .as_str()
        .ok_or_else(|| service(NAME, "no Plaintext in the answer"))?;
    from_b64(NAME, plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The key derivation of AWS's own example (Signature Version 4,
    /// "Deriving the signing key").
    #[test]
    fn the_signing_key_is_derived_as_aws_does() {
        let k = hmac(b"AWS4wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY", "20120215");
        let k = hmac(&k, "us-east-1");
        let k = hmac(&k, "iam");
        let k = hmac(&k, "aws4_request");
        assert_eq!(
            hex(&k),
            "f4780e2d9f65fa895f9c67b32ce1baf0b0d8a43505a000a1a9e090d414db404d"
        );
        assert_eq!(
            region("arn:aws:kms:eu-west-1:1:key/x", None).unwrap(),
            "eu-west-1"
        );
    }
}
