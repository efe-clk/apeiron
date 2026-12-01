> **Türkçe:** [IDENTITY.tr.md](IDENTITY.tr.md)

# Central Identity

> **Status: Done.** This is the design of Stage 5 work item 1 ([ROADMAP.md](ROADMAP.md) §7): users of the web interface ([WEB.md](WEB.md)) sign in with the account of their organization, through an identity provider that speaks OpenID Connect, instead of a password kept by Apeiron. The decision behind it is ADR-031 ([DECISIONS.md](DECISIONS.md)).

An organization already has one place where its people sign in, such as Keycloak, Microsoft Entra ID, Google Workspace, Okta or Authentik. That place checks passwords and second factors, and turns accounts off when people leave. The backup server should use it rather than keep passwords of its own.

## 1. What changes

| Before | With an identity provider |
| --- | --- |
| Every user has a password in `web.json` | A user may have an identity at the provider instead, or both |
| Apeiron checks the password | The provider checks the person, with its own second factors and rules |
| Removing access means removing the user | Turning the account off at the provider also stops new sign-ins |

Roles, backups and folders stay in `web.json` (USERS.md §1): the provider says who someone is, Apeiron says what they may do. A user with a password, such as the first `admin`, can still sign in with it, so the server stays reachable when the provider is down.

## 2. Settings

The provider is set in `web.json` beside the users:

```json
{
  "oidc": {
    "issuer": "https://login.example.com/realms/corp",
    "client_id": "apeiron",
    "client_secret": "…",
    "address": "https://backup.example.com",
    "claim": "email"
  },
  "users": [
    {"name": "efe", "password": "$argon2id$v=19$...", "role": "admin"},
    {"name": "ayse", "role": "member", "oidc": "ayse@example.com",
     "backups": ["backup/ayse-*"], "folders": ["/home/ayse"]}
  ]
}
```

| Field | Meaning |
| --- | --- |
| `issuer` | The provider's issuer URL; its settings are read from `<issuer>/.well-known/openid-configuration` |
| `client_id`, `client_secret` | What the provider gave this server when it was registered there; the secret may be left out for a public client |
| `address` | The address browsers reach this server at; the provider sends them back to `<address>/api/oidc/callback` |
| `claim` | The claim of the ID token that names a user: `email` by default, or `sub`, `preferred_username` and the like |
| A user's `oidc` | The value of that claim for the user; no two users may have the same one |
| A user's `password` | May be left out when the user has an `oidc` identity |

The issuer and the address must use `https`, except on this computer (`localhost`, `127.0.0.1`), for trying it out. E-mail addresses are compared without regard to case; other claims exactly.

### 2.1 Users from groups

Instead of listing every person in `web.json`, an admin can let the provider's groups decide who may sign in and with what rights. Each rule names a group and what its members get:

```json
"oidc": {
  "groups_claim": "groups",
  "groups": [
    {"group": "backup-admins", "role": "admin"},
    {"group": "staff", "role": "member", "backups": ["backup/{user}-*"],
     "folders": ["/srv/home/{user}"]}
  ]
}
```

| Field | Meaning |
| --- | --- |
| `groups_claim` | The claim of the ID token that lists the user's groups, `groups` by default; a list of names or one name. The provider must be set to put it into the token |
| `group` | A group name exactly as the provider sends it |
| `role`, `backups`, `folders` | As for a user (USERS.md §2); `{user}` is replaced by the user's name |

At a sign-in whose identity matches no user listed by hand, the first rule that names one of the token's groups is used: a user is made with a name from the identity (the part before `@`, in lowercase letters, digits, `-` and `_`, with `-2`, `-3` … when taken), no password, and `"from_groups": true`. At every later sign-in its role, backups and folders are set again from the first matching rule, so a change of group at the provider takes effect at the next sign-in; a user in no named group any more is refused and its open sessions end at their usual time. A user listed by hand (without `from_groups`) never changes by groups, and an admin can turn a made user into such a user by removing `from_groups`.

## 3. Signing in

```mermaid
sequenceDiagram
    participant B as Browser
    participant S as Apeiron server
    participant P as Identity provider
    B->>S: GET /api/oidc/start
    S->>S: new state, nonce and PKCE verifier, kept 10 minutes
    S-->>B: 302 to the provider, cookie apeiron_oidc=state
    B->>P: sign in (password, second factor…)
    P-->>B: 302 to /api/oidc/callback?code&state
    B->>S: GET /api/oidc/callback, with the cookie
    S->>S: state matches the cookie and is used once
    S->>P: POST token endpoint: code, PKCE verifier, client secret
    P-->>S: ID token
    S->>S: check signature, issuer, audience, expiry, nonce
    S->>S: find the user whose oidc is the claim's value
    S-->>B: 302 to /, session cookie
```

The server accepts an ID token only when all of these hold:

| Check | Detail |
| --- | --- |
| Signature | RS256 or ES256, with a key the provider publishes at its `jwks_uri`; tokens with `none` or a shared secret are refused. Keys are read again when a token names an unknown key, at most once a minute |
| Issuer | `iss` is the provider's issuer |
| Audience | `aud` holds the client id; when it holds others too, `azp` is the client id |
| Time | `exp` has not passed, give or take one minute |
| This sign-in | `nonce` is the one sent for this sign-in, and the state came back to the browser that started it |
| E-mail | With the claim `email`, the provider has not marked it unverified (`email_verified: false`) |

The session that follows is the same as after a password (WEB.md §5); it ends when the user's identity, password or entry in `web.json` changes. An account turned off at the provider therefore keeps a session already open until the session ends or the user is removed from `web.json`. A sign-in that fails returns the browser to the sign-in screen with a message; the reason is in the audit log.

## 4. In the pages, the JSON API and the CLI

| Where | What |
| --- | --- |
| Sign-in screen | A "Sign in with your organization" button when a provider is set |
| `GET /api/session` | `"oidc": true` when signed out and a provider is set |
| `GET /api/oidc/start` | Sends the browser to the provider |
| `GET /api/oidc/callback` | Where the provider sends it back; on failure to `/#oidc_error=<kind>` |
| `POST /api/logout` | Ends the session; after a sign-in through the provider the reply holds `provider_sign_out`, the provider's `end_session_endpoint` with the ID token as `id_token_hint`, the client id and `<address>/` as `post_logout_redirect_uri`, and the pages send the browser there, so the user is signed out at the provider too and comes back to the sign-in screen. A provider without that endpoint, or one that cannot be reached, leaves the user signed in there |
| `apeiron web oidc set --issuer <url> --client-id <id> --address <url> [--claim <claim>] [--client-secret-file <path>]` | Sets the provider; asks for the client secret; prints the redirect address and the address after signing out (`<address>/`) to register at the provider |
| `apeiron web oidc group <group> --role <role> [--backup <pattern>]... [--folder <path>]...`, `oidc ungroup <group>` | Adds or changes the rule of a group (§2.1), or removes it; `oidc set … [--groups-claim <claim>]` keeps the rules |
| `apeiron web oidc show`, `check`, `remove` | Shows the settings without the secret; reads the provider's settings and keys to see it answers; turns it off |
| `apeiron web user add <name> --role <role> --oidc <identity>` | Adds a user who signs in through the provider, without a password |
| `apeiron web user change <name> [--oidc <identity>] [--no-password]` | Gives a user an identity, or takes its password away |
| `apeiron web user second-factor <name> [--off]` | A second step for a password user: signing in then also needs the six-digit code of an authenticator app (TOTP, RFC 6238: HMAC-SHA1, 30 seconds); prints the secret and an `otpauth://` address to enter in the app |
| `POST /api/login` with `code` | For such a user the right password alone is answered with `"second_factor": true` and starts no session; the pages then ask for the code. A code is accepted one step before or after the current one, for clocks that differ, and only once; a wrong code counts as a wrong password for the pause (WEB.md). The secret is kept in `web.json`, readable only by its owner |

## 5. In the audit log

| Event | Detail |
| --- | --- |
| `sign_in` | `"via": "oidc"`, the identity from the token, and on failure the reason; the user when it worked |
| `oidc_set`, `oidc_remove` | The settings, never the secret |
| `oidc_group`, `oidc_ungroup` | The rule, or the group whose rule was removed |
| `user_add`, `user_change` | A user made from a group, or changed at sign-in to follow its rule, with the group; no user is recorded as the one who did it |

## 6. SAML

An organization whose provider speaks only SAML 2.0, or that prefers it, sets up SAML instead of OpenID Connect; a server has one provider or the other. The roles, backups, folders, group rules and the audit log work as above: the provider names the user, Apeiron says what the user may do.

| Step | What happens |
| --- | --- |
| Setting up | `apeiron web saml set --metadata <idp.xml> --address <url>` reads the provider's metadata from a file the admin downloaded, so it is trusted as given, and makes this server's signing key: an RSA key of 2048 bits and a self-signed certificate, kept in `web.json`, readable only by its owner. Setting it again keeps the key |
| At the provider | Register this server with its metadata, `<address>/api/saml/metadata` or `apeiron web saml show`: its entity id is that address, its assertion consumer service `<address>/api/saml/acs` (HTTP-POST), its single logout service `<address>/api/saml/slo` (HTTP-Redirect), and its sign-in and logout requests are signed with the key above |
| Signing in | The button sends the browser to the provider with a signed `AuthnRequest` (HTTP-Redirect) and a cookie `apeiron_saml` that ties the answer to this browser (`SameSite=None`, because the provider posts it from its own site, for ten minutes). The provider posts back a signed response |
| Checking | `saml-rs` checks the signature against the provider's metadata, the issuer, the audience, the destination, the recipient, the time window, that the response answers this request (`InResponseTo` and `RelayState`), and that the assertion was not used before (kept in memory, so only until the server restarts) |
| The user | The subject's `NameID`, or the attribute `--attribute <name>`, is the user's identity, compared exactly with the users' `--identity` (`--oidc`); the attribute `--groups-attribute` (default `groups`) is used by the group rules of `apeiron web saml group` (§2.1) |
| Signing out | Ends the session here and, when the provider's metadata has a single logout service, sends the browser there with a signed `LogoutRequest` naming the user and the session; the provider's signed answer comes back to `/api/saml/slo` and the browser to the sign-in screen. A provider whose user signs out elsewhere sends a signed `LogoutRequest` to `/api/saml/slo`: every session of that user from that sign-in ends here, the audit log records a `sign_out`, and the browser goes back with a signed answer. A message changed on the way, or an answer to a request not made here, is refused |

`saml-rs` is a pure Rust library without C code, with protection against signature wrapping and XML external entities. It is young and, as its authors say, has had no external security audit yet, which is why OpenID Connect stays the first choice where a provider offers both (ADR-050). The tests check a signed answer, a replayed one, one from another browser and one changed on the way; the setup was also tried with Keycloak 26.

| Command | What it does |
| --- | --- |
| `apeiron web saml set --metadata <file> --address <url> [--attribute <name>] [--groups-attribute <name>]` | Sets up the provider |
| `apeiron web saml group <group> --role <role> [--backup <pattern>]... [--folder <path>]...`, `saml ungroup <group>` | Group rules, as for OpenID Connect |
| `apeiron web saml show`, `saml remove` | The settings and this server's metadata, without the key; turns SAML off |

The audit log records `sign_in` with `"via": "saml"`, `sign_out` with it when the provider ends a session, and `saml_set`, `saml_group`, `saml_ungroup` and `saml_remove`.

## 7. Not part of this work item

| Item | Where |
| --- | --- |
| LDAP and Active Directory directly | Not planned; providers such as Keycloak and Entra ID put a directory behind OpenID Connect |

## 8. Crates

| Crate | Role | Status |
| --- | --- | --- |
| `apeiron-server` | Provider settings, the sign-in flow, token checks, SAML, the sign-in screen | Done |
| `apeiron-cli` | `apeiron web oidc`, `--oidc` and `--no-password` for users | Done |
