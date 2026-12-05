// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! Creating a device certificate for a Thing (or a bare client ID), with an existing or new
//! IoT policy.
//!
//! Unlike the rest of the app, this module **writes** to the AWS account. It only runs when the
//! user explicitly confirms in the "Create certificate" dialog. It creates resources and
//! attaches them; it never detaches, deactivates, or deletes anything, including on failure.
//! Partial results are reported so the user can finish or clean up.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::Session;
use iot_core::error::AppError;
pub use iot_policy::templates::*;

pub const CERT_FILE: &str = "certificate.pem.crt";
pub const KEY_FILE: &str = "private.pem.key";
pub const PUBLIC_KEY_FILE: &str = "public.pem.key";
pub const MAX_POLICIES: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyChoice {
    Existing(String),
    New { name: String, document: String },
}

impl PolicyChoice {
    pub fn name(&self) -> &str {
        match self {
            PolicyChoice::Existing(n) | PolicyChoice::New { name: n, .. } => n,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProvisionRequest {
    pub identity: Identity,
    pub policy: PolicyChoice,
    /// Root folder for saved credentials (normally [`default_storage_root`]).
    pub storage_root: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedCredentials {
    pub certificate_id: String,
    pub certificate_arn: String,
    pub directory: PathBuf,
    pub cert_path: PathBuf,
    pub key_path: PathBuf,
}

/// Steps completed (in order), what the [`CredentialStore`] saved if the certificate was
/// created, and an error if a step failed.
#[derive(Debug, Clone)]
pub struct ProvisionOutcome<S = SavedCredentials> {
    pub completed: Vec<String>,
    pub saved: Option<S>,
    pub error: Option<AppError>,
}

impl<S> ProvisionOutcome<S> {
    pub fn is_success(&self) -> bool {
        self.error.is_none() && self.saved.is_some()
    }
}

/// `<OS cache dir>/aws-iot-mqtt-client/certificates`, falling back to the temp dir.
/// macOS: `~/Library/Caches/...`, Linux: `~/.cache/...`, Windows: `%LOCALAPPDATA%\...`.
pub fn default_storage_root() -> PathBuf {
    iot_core::paths::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("aws-iot-mqtt-client")
        .join("certificates")
}

/// A certificate and key pair AWS just created. AWS returns the private key only once, so a
/// [`CredentialStore`] must keep it before provisioning continues.
#[derive(Clone, Copy)]
pub struct NewCredentials<'a> {
    pub identity: &'a Identity,
    pub certificate_id: &'a str,
    pub certificate_arn: &'a str,
    pub certificate_pem: &'a str,
    pub private_key_pem: &'a str,
    pub public_key_pem: Option<&'a str>,
}

/// Where [`Session::provision_certificate_with`] keeps a new certificate and its private key.
pub trait CredentialStore: Send + Sync {
    /// What saving returns, such as file paths.
    type Saved: Send;

    fn save(&self, credentials: &NewCredentials<'_>) -> Result<Self::Saved, AppError>;

    /// The completed step, for example "Saved certificate and private key to <folder>".
    fn describe(&self, saved: &Self::Saved) -> String;
}

/// Saves credentials as files under a root folder (see [`save_credentials`]).
#[derive(Debug, Clone)]
pub struct FolderStore {
    pub root: PathBuf,
}

impl CredentialStore for FolderStore {
    type Saved = SavedCredentials;

    fn save(&self, c: &NewCredentials<'_>) -> Result<SavedCredentials, AppError> {
        save_credentials(
            &self.root,
            c.identity,
            c.certificate_id,
            c.certificate_arn,
            c.certificate_pem,
            c.private_key_pem,
            c.public_key_pem,
        )
    }

    fn describe(&self, saved: &SavedCredentials) -> String {
        format!(
            "Saved certificate and private key to {}",
            saved.directory.display()
        )
    }
}

/// A new certificate and its keys, returned to the caller instead of written anywhere.
#[derive(Clone, PartialEq, Eq)]
pub struct KeyMaterial {
    pub certificate_id: String,
    pub certificate_arn: String,
    pub certificate_pem: String,
    pub private_key_pem: String,
    pub public_key_pem: Option<String>,
}

impl std::fmt::Debug for KeyMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyMaterial")
            .field("certificate_id", &self.certificate_id)
            .field("certificate_arn", &self.certificate_arn)
            .field("private_key_pem", &"<redacted>")
            .finish_non_exhaustive()
    }
}

/// Keeps credentials in memory and hands them back in [`ProvisionOutcome::saved`], for
/// callers that store them themselves (for example where there's no file system).
#[derive(Debug, Clone, Copy, Default)]
pub struct MemoryStore;

impl CredentialStore for MemoryStore {
    type Saved = KeyMaterial;

    fn save(&self, c: &NewCredentials<'_>) -> Result<KeyMaterial, AppError> {
        Ok(KeyMaterial {
            certificate_id: c.certificate_id.to_owned(),
            certificate_arn: c.certificate_arn.to_owned(),
            certificate_pem: c.certificate_pem.to_owned(),
            private_key_pem: c.private_key_pem.to_owned(),
            public_key_pem: c.public_key_pem.map(str::to_owned),
        })
    }

    fn describe(&self, _saved: &KeyMaterial) -> String {
        "Kept the certificate and private key in memory (not saved anywhere)".to_owned()
    }
}

/// Folder name under the storage root.
fn storage_folder(identity: &Identity) -> String {
    match identity {
        Identity::Thing(n) => n.clone(),
        Identity::ClientId(n) => format!("client-{n}"),
    }
}

/// Writes the certificate and keys to `<root>/<thing or client-id>/<certificate id>/`. On Unix
/// the folder is `0700` and the private key is `0600`.
pub fn save_credentials(
    root: &Path,
    identity: &Identity,
    certificate_id: &str,
    certificate_arn: &str,
    certificate_pem: &str,
    private_key_pem: &str,
    public_key_pem: Option<&str>,
) -> Result<SavedCredentials, AppError> {
    let safe = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    let directory = root
        .join(safe(&storage_folder(identity)))
        .join(safe(certificate_id));
    let io_err = |what: &str, e: std::io::Error| {
        AppError::configuration(format!("Could not save {what}"))
            .with_details(e.to_string())
            .with_action("Check that the app's cache folder is writable.")
    };

    fs::create_dir_all(&directory).map_err(|e| io_err("certificate folder", e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
            .map_err(|e| io_err("certificate folder", e))?;
    }

    let cert_path = directory.join(CERT_FILE);
    let key_path = directory.join(KEY_FILE);
    write_file(&key_path, private_key_pem, true).map_err(|e| io_err("private key", e))?;
    write_file(&cert_path, certificate_pem, false).map_err(|e| io_err("certificate", e))?;
    if let Some(pub_pem) = public_key_pem {
        write_file(&directory.join(PUBLIC_KEY_FILE), pub_pem, false)
            .map_err(|e| io_err("public key", e))?;
    }

    Ok(SavedCredentials {
        certificate_id: certificate_id.to_owned(),
        certificate_arn: certificate_arn.to_owned(),
        directory,
        cert_path,
        key_path,
    })
}

fn write_file(path: &Path, contents: &str, secret: bool) -> std::io::Result<()> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(if secret { 0o600 } else { 0o644 });
    }
    #[cfg(not(unix))]
    let _ = secret;
    let mut f = opts.open(path)?;
    f.write_all(contents.as_bytes())?;
    f.sync_all()
}

impl Session {
    /// `GetPolicy`: the default version's document for a policy (read-only).
    pub async fn get_policy_document(&self, name: &str) -> Result<String, AppError> {
        let out = self
            .call(
                "GetPolicy",
                format!("policyName={name}"),
                self.client.get_policy().policy_name(name).send(),
                |o| {
                    format!(
                        "defaultVersionId={} document=<{} bytes>",
                        o.default_version_id().unwrap_or("?"),
                        o.policy_document().map(str::len).unwrap_or(0)
                    )
                },
            )
            .await?;
        out.policy_document()
            .map(pretty_json)
            .ok_or_else(|| AppError::network(format!("GetPolicy returned no document for {name}")))
    }

    /// `ListPolicies`, following pagination up to [`MAX_POLICIES`]. Sorted by name.
    pub async fn list_policies(&self) -> Result<Vec<String>, AppError> {
        let mut names = Vec::new();
        let mut marker: Option<String> = None;
        loop {
            let out = self
                .call(
                    "ListPolicies",
                    format!(
                        "pageSize=250{}",
                        marker.as_ref().map(|_| " marker=…").unwrap_or("")
                    ),
                    self.client
                        .list_policies()
                        .page_size(250)
                        .set_marker(marker.take())
                        .send(),
                    |o| format!("{} policies", o.policies().len()),
                )
                .await?;
            names.extend(
                out.policies()
                    .iter()
                    .filter_map(|p| p.policy_name().map(str::to_owned)),
            );
            marker = out
                .next_marker()
                .filter(|m| !m.is_empty())
                .map(str::to_owned);
            if marker.is_none() || names.len() >= MAX_POLICIES {
                break;
            }
        }
        names.sort_by_key(|n| n.to_lowercase());
        Ok(names)
    }

    /// `CreatePolicy`, after checking the name and document locally. Returns the policy ARN.
    /// Called from the Create certificate dialog and the simulator's Create policy dialog,
    /// both after the user confirms.
    pub async fn create_policy(&self, name: &str, document: &str) -> Result<String, AppError> {
        validate_policy_name(name).map_err(AppError::configuration)?;
        validate_policy_document(document).map_err(AppError::configuration)?;
        let out = self
            .call(
                "CreatePolicy",
                format!(
                    "policyName={name} policyDocument=<{} bytes>",
                    document.len()
                ),
                self.client
                    .create_policy()
                    .policy_name(name)
                    .policy_document(document)
                    .send(),
                |o| format!("policyArn={}", o.policy_arn().unwrap_or("?")),
            )
            .await
            .map_err(|e| {
                if e.message.contains("ResourceAlreadyExistsException") {
                    AppError::configuration(format!("A policy named \"{name}\" already exists"))
                        .with_action("Choose another name.")
                } else {
                    e
                }
            })?;
        Ok(out.policy_arn().unwrap_or_default().to_owned())
    }

    /// Steps, in order:
    /// 1. `CreatePolicy` (new policy only). Runs first so a bad document or a name collision
    ///    fails before a key pair exists.
    /// 2. `CreateKeysAndCertificate` (ACTIVE), then save the files locally right away. AWS
    ///    returns the private key only once.
    /// 3. `AttachPolicy` (policy → certificate)
    /// 4. `AttachThingPrincipal` (certificate → Thing), for a Thing identity only
    ///
    /// The certificate and key are saved as files under `req.storage_root`
    /// ([`FolderStore`]); use [`Session::provision_certificate_with`] to keep them elsewhere.
    pub async fn provision_certificate(&self, req: &ProvisionRequest) -> ProvisionOutcome {
        let store = FolderStore {
            root: req.storage_root.clone(),
        };
        self.provision_certificate_with(&req.identity, &req.policy, &store)
            .await
    }

    /// [`Session::provision_certificate`], keeping the new certificate and key in `store`.
    pub async fn provision_certificate_with<S: CredentialStore>(
        &self,
        identity: &Identity,
        policy: &PolicyChoice,
        store: &S,
    ) -> ProvisionOutcome<S::Saved> {
        let mut outcome = ProvisionOutcome {
            completed: Vec::new(),
            saved: None,
            error: None,
        };
        if let Err(e) = self
            .provision_steps(identity, policy, store, &mut outcome)
            .await
        {
            outcome.error = Some(describe_partial_failure(e, &outcome));
        }
        outcome
    }

    async fn provision_steps<S: CredentialStore>(
        &self,
        identity: &Identity,
        policy: &PolicyChoice,
        store: &S,
        out: &mut ProvisionOutcome<S::Saved>,
    ) -> Result<(), AppError> {
        let policy_name = policy.name().to_owned();
        validate_policy_name(&policy_name).map_err(AppError::configuration)?;

        if let PolicyChoice::New { name, document } = policy {
            self.create_policy(name, document).await?;
            out.completed.push(format!("Created policy {name}"));
        }

        // The response contains the private key: the log summary must only show the IDs.
        let created = self
            .call(
                "CreateKeysAndCertificate",
                "setAsActive=true",
                self.client
                    .create_keys_and_certificate()
                    .set_as_active(true)
                    .send(),
                |o| {
                    format!(
                        "certificateId={} (private key received, not logged)",
                        o.certificate_id().unwrap_or("?")
                    )
                },
            )
            .await?;
        let missing = |what: &str| {
            AppError::network(format!(
                "CreateKeysAndCertificate response is missing {what}"
            ))
        };
        let cert_id = created
            .certificate_id()
            .ok_or_else(|| missing("the certificate ID"))?;
        let cert_arn = created
            .certificate_arn()
            .ok_or_else(|| missing("the certificate ARN"))?;
        let cert_pem = created
            .certificate_pem()
            .ok_or_else(|| missing("the certificate PEM"))?;
        let key_pair = created.key_pair().ok_or_else(|| missing("the key pair"))?;
        let private_key = key_pair
            .private_key()
            .ok_or_else(|| missing("the private key"))?;
        out.completed
            .push(format!("Created ACTIVE certificate {cert_id}"));

        let saved = store.save(&NewCredentials {
            identity,
            certificate_id: cert_id,
            certificate_arn: cert_arn,
            certificate_pem: cert_pem,
            private_key_pem: private_key,
            public_key_pem: key_pair.public_key(),
        })?;
        out.completed.push(store.describe(&saved));
        out.saved = Some(saved);

        self.call(
            "AttachPolicy",
            format!("policyName={policy_name} target={cert_arn}"),
            self.client
                .attach_policy()
                .policy_name(&policy_name)
                .target(cert_arn)
                .send(),
            |_| String::new(),
        )
        .await?;
        out.completed
            .push(format!("Attached policy {policy_name} to the certificate"));

        if let Identity::Thing(thing) = identity {
            self.call(
                "AttachThingPrincipal",
                format!("thingName={thing} principal={cert_arn}"),
                self.client
                    .attach_thing_principal()
                    .thing_name(thing)
                    .principal(cert_arn)
                    .send(),
                |_| String::new(),
            )
            .await?;
            out.completed
                .push(format!("Attached the certificate to Thing {thing}"));
        }
        Ok(())
    }
}

fn describe_partial_failure<S>(err: AppError, outcome: &ProvisionOutcome<S>) -> AppError {
    if outcome.completed.is_empty() {
        return err;
    }
    let mut details = err.details.clone().unwrap_or_default();
    details.push_str("\n\nAlready done in your account (not rolled back):\n");
    for step in &outcome.completed {
        details.push_str("  ✔ ");
        details.push_str(step);
        details.push('\n');
    }
    let action = if outcome.saved.is_some() {
        "The certificate and key are saved and loaded. Fix the problem (usually an IAM permission) and finish the remaining attachment in the AWS IoT console, or deactivate and delete the certificate if you don't need it."
    } else {
        "Fix the problem and try again. Delete any policy created above if you don't want to keep it."
    };
    AppError {
        details: Some(details),
        action: Some(action.into()),
        ..err
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;

    #[test]
    fn saves_credentials_with_private_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let saved = save_credentials(
            dir.path(),
            &Identity::Thing("my/thing".into()),
            "abc123",
            "arn:x",
            "CERT",
            "KEY",
            Some("PUB"),
        )
        .unwrap();
        assert_eq!(saved.directory, dir.path().join("my_thing").join("abc123"));
        assert_eq!(fs::read_to_string(&saved.cert_path).unwrap(), "CERT");
        assert_eq!(fs::read_to_string(&saved.key_path).unwrap(), "KEY");
        assert_eq!(
            fs::read_to_string(saved.directory.join(PUBLIC_KEY_FILE)).unwrap(),
            "PUB"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&saved.key_path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fs::metadata(&saved.directory).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
    }

    #[test]
    fn client_id_credentials_get_their_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let saved = save_credentials(
            dir.path(),
            &Identity::ClientId("app-1".into()),
            "def456",
            "arn:x",
            "CERT",
            "KEY",
            None,
        )
        .unwrap();
        assert_eq!(
            saved.directory,
            dir.path().join("client-app-1").join("def456")
        );
        assert!(!saved.directory.join(PUBLIC_KEY_FILE).exists());
    }

    #[test]
    fn partial_failure_lists_completed_steps() {
        let outcome: ProvisionOutcome = ProvisionOutcome {
            completed: vec!["Created policy p".into()],
            saved: None,
            error: None,
        };
        let e = describe_partial_failure(AppError::credential("AttachPolicy failed"), &outcome);
        assert!(e.details.unwrap().contains("✔ Created policy p"));
        assert_eq!(e.message, "AttachPolicy failed");
    }
}

/// The AWS side of provisioning, against an in-process fake (no network).
#[cfg(all(test, not(target_family = "wasm")))]
mod session_tests {
    use super::*;
    use crate::test_support::FakeAws;
    use iot_core::error::ErrorCategory;
    use serde_json::json;

    const CERT_ARN: &str = "arn:aws:iot:us-east-1:123456789012:cert/abc123";
    const PRIVATE_KEY: &str =
        "-----BEGIN RSA PRIVATE KEY-----\nNOT-A-REAL-KEY\n-----END RSA PRIVATE KEY-----\n";

    fn created_cert() -> serde_json::Value {
        json!({
            "certificateArn": CERT_ARN,
            "certificateId": "abc123",
            "certificatePem": "-----BEGIN CERTIFICATE-----\nTEST\n-----END CERTIFICATE-----\n",
            "keyPair": { "PublicKey": "PUBLIC", "PrivateKey": PRIVATE_KEY },
        })
    }

    fn request(identity: Identity, policy: PolicyChoice, root: &Path) -> ProvisionRequest {
        ProvisionRequest {
            identity,
            policy,
            storage_root: root.to_owned(),
        }
    }

    fn new_policy(identity: &Identity) -> PolicyChoice {
        PolicyChoice::New {
            name: "dev-policy".into(),
            document: default_policy_document(identity, &ArnScope::new("aws", "us-east-1", None)),
        }
    }

    #[tokio::test]
    async fn reads_and_pretty_prints_a_policy() {
        let fake = FakeAws::new().json(
            "GET",
            "/policies/dev-policy",
            json!({
                "policyName": "dev-policy",
                "defaultVersionId": "1",
                "policyDocument": "{\"Version\":\"2012-10-17\",\"Statement\":[]}",
            }),
        );
        let (session, log) = fake.session().await;
        let doc = session.get_policy_document("dev-policy").await.unwrap();
        assert!(doc.contains("\n  \"Statement\""), "{doc}");
        assert!(
            log.text().contains("defaultVersionId=1 document=<"),
            "{}",
            log.text()
        );
    }

    #[tokio::test]
    async fn a_policy_without_a_document_is_an_error() {
        let fake = FakeAws::new().json("GET", "/policies/empty", json!({ "policyName": "empty" }));
        let (session, _) = fake.session().await;
        let err = session.get_policy_document("empty").await.unwrap_err();
        assert_eq!(err.category, ErrorCategory::Network);
    }

    #[tokio::test]
    async fn lists_policies_across_pages_sorted() {
        let fake = FakeAws::new()
            .json_once(
                "GET",
                "/policies",
                json!({ "policies": [{ "policyName": "zeta" }], "nextMarker": "m2" }),
            )
            .json(
                "GET",
                "/policies",
                json!({ "policies": [{ "policyName": "Alpha" }, { "policyArn": "no-name" }] }),
            );
        let (session, _) = fake.session().await;
        assert_eq!(session.list_policies().await.unwrap(), ["Alpha", "zeta"]);
        let pages = fake.requests_to("GET", "/policies");
        assert_eq!(pages.len(), 2);
        assert!(pages[1].query.contains("marker=m2"), "{}", pages[1].query);
    }

    #[tokio::test]
    async fn creates_policy_certificate_and_attachments_for_a_thing() {
        let dir = tempfile::tempdir().unwrap();
        let identity = Identity::Thing("sensor-1".into());
        let fake = FakeAws::new()
            .json(
                "POST",
                "/policies/dev-policy",
                json!({ "policyArn": "arn:policy" }),
            )
            .json("POST", "/keys-and-certificate", created_cert())
            .json("PUT", "/target-policies/dev-policy", json!({}))
            .json("PUT", "/things/sensor-1/principals", json!({}));
        let (session, log) = fake.session().await;
        let req = request(identity.clone(), new_policy(&identity), dir.path());
        let outcome = session.provision_certificate(&req).await;

        assert!(outcome.is_success(), "{:?}", outcome.error);
        assert_eq!(outcome.completed.len(), 5, "{:?}", outcome.completed);
        let saved = outcome.saved.unwrap();
        assert_eq!(saved.certificate_id, "abc123");
        assert_eq!(saved.certificate_arn, CERT_ARN);
        assert_eq!(fs::read_to_string(&saved.key_path).unwrap(), PRIVATE_KEY);
        assert!(saved.directory.starts_with(dir.path().join("sensor-1")));
        assert!(saved.directory.join(PUBLIC_KEY_FILE).is_file());

        let order: Vec<_> = fake.requests().iter().map(|r| r.path.clone()).collect();
        let pos = |p: &str| order.iter().position(|o| o == p).unwrap();
        assert!(pos("/policies/dev-policy") < pos("/keys-and-certificate"));
        assert!(pos("/keys-and-certificate") < pos("/target-policies/dev-policy"));
        assert!(pos("/target-policies/dev-policy") < pos("/things/sensor-1/principals"));

        let created = &fake.requests_to("POST", "/policies/dev-policy")[0];
        assert!(
            created.body.contains("Thing.IsAttached"),
            "{}",
            created.body
        );
        let attach = &fake.requests_to("PUT", "/target-policies/dev-policy")[0];
        assert!(attach.body.contains(CERT_ARN), "{}", attach.body);

        let text = log.text();
        assert!(
            !text.contains("NOT-A-REAL-KEY"),
            "private key logged: {text}"
        );
        assert!(text.contains("private key received, not logged"), "{text}");
    }

    #[tokio::test]
    async fn existing_policy_for_a_client_id_skips_create_and_thing_attach() {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeAws::new()
            .json("POST", "/keys-and-certificate", created_cert())
            .json("PUT", "/target-policies/shared", json!({}));
        let (session, _) = fake.session().await;
        let req = request(
            Identity::ClientId("tester".into()),
            PolicyChoice::Existing("shared".into()),
            dir.path(),
        );
        let outcome = session.provision_certificate(&req).await;
        assert!(outcome.is_success(), "{:?}", outcome.error);
        assert_eq!(outcome.completed.len(), 3, "{:?}", outcome.completed);
        assert!(outcome
            .saved
            .unwrap()
            .directory
            .starts_with(dir.path().join("client-tester")));
        let paths: Vec<_> = fake.requests().iter().map(|r| r.path.clone()).collect();
        assert!(
            !paths.iter().any(|p| p.starts_with("/policies")),
            "{paths:?}"
        );
        assert!(!paths.iter().any(|p| p.starts_with("/things")), "{paths:?}");
    }

    #[tokio::test]
    async fn a_memory_store_returns_the_keys_instead_of_writing_files() {
        let fake = FakeAws::new()
            .json("POST", "/keys-and-certificate", created_cert())
            .json("PUT", "/target-policies/shared", json!({}))
            .json("PUT", "/things/t/principals", json!({}));
        let (session, log) = fake.session().await;
        let outcome = session
            .provision_certificate_with(
                &Identity::Thing("t".into()),
                &PolicyChoice::Existing("shared".into()),
                &MemoryStore,
            )
            .await;
        assert!(outcome.is_success(), "{:?}", outcome.error);
        assert!(
            outcome.completed[1].contains("in memory"),
            "{:?}",
            outcome.completed
        );
        let keys = outcome.saved.unwrap();
        assert_eq!(keys.certificate_id, "abc123");
        assert_eq!(keys.certificate_arn, CERT_ARN);
        assert_eq!(keys.private_key_pem, PRIVATE_KEY);
        assert_eq!(keys.public_key_pem.as_deref(), Some("PUBLIC"));
        // The key stays out of Debug output and the API log.
        assert!(!format!("{keys:?}").contains(PRIVATE_KEY));
        assert!(!log.text().contains(PRIVATE_KEY));
    }

    /// A store that refuses, like a full disk: provisioning stops before attaching anything.
    #[tokio::test]
    async fn a_failing_store_stops_before_attaching() {
        struct Refuse;
        impl CredentialStore for Refuse {
            type Saved = ();
            fn save(&self, _: &NewCredentials<'_>) -> Result<(), AppError> {
                Err(AppError::configuration("Could not save the private key"))
            }
            fn describe(&self, _: &()) -> String {
                String::new()
            }
        }
        let fake = FakeAws::new().json("POST", "/keys-and-certificate", created_cert());
        let (session, _) = fake.session().await;
        let outcome = session
            .provision_certificate_with(
                &Identity::Thing("t".into()),
                &PolicyChoice::Existing("shared".into()),
                &Refuse,
            )
            .await;
        let err = outcome.error.unwrap();
        assert_eq!(err.message, "Could not save the private key");
        assert!(err
            .details
            .unwrap()
            .contains("Created ACTIVE certificate abc123"));
        assert!(fake
            .requests_to("PUT", "/target-policies/shared")
            .is_empty());
    }

    #[tokio::test]
    async fn invalid_input_fails_before_any_aws_call() {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeAws::new();
        let (session, _) = fake.session().await;
        let before = fake.requests().len();

        let bad_name = request(
            Identity::Thing("t".into()),
            PolicyChoice::Existing("has space".into()),
            dir.path(),
        );
        let outcome = session.provision_certificate(&bad_name).await;
        assert_eq!(
            outcome.error.unwrap().category,
            ErrorCategory::Configuration
        );

        let bad_doc = request(
            Identity::Thing("t".into()),
            PolicyChoice::New {
                name: "ok".into(),
                document: "{".into(),
            },
            dir.path(),
        );
        let outcome = session.provision_certificate(&bad_doc).await;
        assert!(outcome.error.unwrap().message.contains("Invalid JSON"));
        assert!(outcome.completed.is_empty());
        assert_eq!(
            fake.requests().len(),
            before,
            "no AWS calls for invalid input"
        );
    }

    #[tokio::test]
    async fn create_policy_failure_stops_before_a_certificate_exists() {
        let dir = tempfile::tempdir().unwrap();
        let identity = Identity::Thing("t".into());
        let fake = FakeAws::new().error(
            "POST",
            "/policies/dev-policy",
            409,
            "ResourceAlreadyExistsException",
        );
        let (session, _) = fake.session().await;
        let outcome = session
            .provision_certificate(&request(
                identity.clone(),
                new_policy(&identity),
                dir.path(),
            ))
            .await;
        let err = outcome.error.unwrap();
        assert!(err.message.contains("already exists"), "{}", err.message);
        assert!(outcome.saved.is_none());
        assert!(fake.requests_to("POST", "/keys-and-certificate").is_empty());
        assert!(
            !err.details.unwrap_or_default().contains("not rolled back"),
            "nothing was done, so there's nothing to list"
        );
    }

    #[tokio::test]
    async fn attach_failure_keeps_the_saved_key_and_lists_what_was_done() {
        let dir = tempfile::tempdir().unwrap();
        let identity = Identity::Thing("t".into());
        let fake = FakeAws::new()
            .json("POST", "/policies/dev-policy", json!({}))
            .json("POST", "/keys-and-certificate", created_cert())
            .json("PUT", "/target-policies/dev-policy", json!({}))
            .error("PUT", "/things/t/principals", 403, "AccessDeniedException");
        let (session, _) = fake.session().await;
        let outcome = session
            .provision_certificate(&request(
                identity.clone(),
                new_policy(&identity),
                dir.path(),
            ))
            .await;
        assert!(!outcome.is_success());
        assert!(outcome.saved.as_ref().unwrap().key_path.is_file());
        let err = outcome.error.unwrap();
        let details = err.details.unwrap();
        assert!(details.contains("not rolled back"), "{details}");
        assert!(details.contains("Created policy dev-policy"), "{details}");
        assert!(err.action.unwrap().contains("saved and loaded"));
        assert_eq!(fake.requests_to("DELETE", "/policies/dev-policy").len(), 0);
    }

    #[tokio::test]
    async fn a_response_without_a_key_pair_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut cert = created_cert();
        cert.as_object_mut().unwrap().remove("keyPair");
        let fake = FakeAws::new().json("POST", "/keys-and-certificate", cert);
        let (session, _) = fake.session().await;
        let outcome = session
            .provision_certificate(&request(
                Identity::ClientId("c".into()),
                PolicyChoice::Existing("p".into()),
                dir.path(),
            ))
            .await;
        let err = outcome.error.unwrap();
        assert!(
            err.message.contains("missing the key pair"),
            "{}",
            err.message
        );
        assert!(outcome.saved.is_none());
    }
}
