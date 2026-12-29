//! The certificate, which browsers and the app ask for. It is got by itself, and got again long
//! before it runs out: with ACME (RFC 8555), as Let's Encrypt has it. To see that the domain is
//! ours, they connect to it and are shown another certificate that only we can make (RFC 8737).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, ChallengeType, Identifier, NewAccount,
    NewOrder, OrderStatus, RetryPolicy,
};
use rcgen::{CertificateParams, CustomExtension, KeyPair};
use rustls::client::verify_server_name;
use rustls::crypto::aws_lc_rs::sign::any_supported_type;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::server::{ClientHello, ParsedCertificate, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use serde::Deserialize;
use x509_cert::der::Decode;

/// Who comes with this wants to see that other certificate.
pub const CHALLENGE: &[u8] = b"acme-tls/1";

pub fn is_check(hello: &ClientHello<'_>) -> bool {
    hello.alpn().is_some_and(|mut all| all.any(|protocol| protocol == CHALLENGE))
}

/// How long until it is tried again, which gets longer each time. They let somebody fail five times
/// in an hour.
const AGAIN: [u64; 5] = [60, 5 * 60, 15 * 60, 30 * 60, 60 * 60];

/// Who gives out certificates.
#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Authority {
    pub directory: String,
    /// The file with a certificate that vouches for them, when the usual ones do not.
    pub root: Option<PathBuf>,
    /// Nobody is asked: somebody else puts `certificate.pem` in our folder, with the key and the
    /// whole chain in it, and puts another one there in time. They have to when port 443 of the
    /// domain is not ours, as that is where Let's Encrypt looks.
    pub elsewhere: bool,
}

impl Default for Authority {
    fn default() -> Self {
        Self {
            directory: instant_acme::LetsEncrypt::Production.url().into(),
            root: None,
            elsewhere: false,
        }
    }
}

struct One {
    key: Arc<CertifiedKey>,
    from: SystemTime,
    until: SystemTime,
}

impl One {
    fn is_for(&self, domain: &str) -> bool {
        let name = ServerName::try_from(domain).ok();
        let first =
            self.key.end_entity_cert().ok().and_then(|it| ParsedCertificate::try_from(it).ok());
        name.zip(first).is_some_and(|(name, first)| verify_server_name(&first, &name).is_ok())
    }
}

/// What there is of certificates.
#[derive(Default)]
struct Have {
    good: Option<One>,
    /// What could not be written yet.
    unwritten: Option<String>,
    challenge: Option<Arc<CertifiedKey>>,
}

pub struct Kept {
    domain: String,
    folder: PathBuf,
    have: RwLock<Have>,
}

impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Kept")
    }
}

impl ResolvesServerCert for Kept {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        // Whoever only goes through all addresses there are does not even hear what is here.
        hello.server_name().filter(|name| name.eq_ignore_ascii_case(&self.domain))?;
        let have = self.have.read().unwrap();
        if is_check(&hello) {
            return have.challenge.clone();
        }
        have.good.as_ref().map(|one| one.key.clone())
    }
}

impl Kept {
    /// With the one from the last time, if there is one.
    pub fn open(folder: &Path, domain: &str) -> Result<Self> {
        let kept = Self { domain: domain.into(), folder: folder.into(), have: RwLock::default() };
        match std::fs::read(kept.file()) {
            Ok(pem) => {
                if let Err(error) = kept.take(&pem) {
                    log::error!("the certificate that is there is not used: {error:#}");
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).with_context(|| format!("reading {:?}", kept.file())),
        }
        Ok(kept)
    }

    fn take(&self, pem: &[u8]) -> Result<()> {
        let one = read(pem)?;
        ensure!(one.is_for(&self.domain), "it is for another domain");
        self.have.write().unwrap().good = Some(one);
        Ok(())
    }

    fn file(&self) -> PathBuf {
        self.folder.join("certificate.pem")
    }

    pub fn is_good(&self) -> bool {
        let have = self.have.read().unwrap();
        have.good.as_ref().is_some_and(|one| one.until > SystemTime::now())
    }

    /// Without that, another one would be asked for with every start, and they give only a few in a
    /// week. It is in use all the same.
    fn write(&self) -> Result<()> {
        let mut have = self.have.write().unwrap();
        if let Some(pem) = &have.unwritten {
            write(&self.file(), pem.as_bytes())?;
            have.unwritten = None;
        }
        Ok(())
    }

    /// How long until it is time for another: when a third of it is left.
    fn wait(&self) -> Duration {
        let have = self.have.read().unwrap();
        have.good.as_ref().map_or(Duration::ZERO, |one| {
            let lasts = one.until.duration_since(one.from).unwrap_or_default();
            let when = one.until - lasts / 3;
            when.duration_since(SystemTime::now()).unwrap_or_default()
        })
    }
}

/// How long getting one may take, and how long until another is asked for, whatever its dates say.
/// They give only a few in a week.
const PATIENCE: Duration = Duration::from_secs(5 * 60);
const HOUR: Duration = Duration::from_secs(60 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// How often it is seen whether somebody put another one there.
const LOOK: Duration = Duration::from_secs(5);

/// Sees to it that there is always one.
pub async fn keep(kept: Arc<Kept>, authority: Authority) {
    if authority.elsewhere {
        return look_for_another(&kept).await;
    }
    let mut failed = 0;
    let mut got: Option<Instant> = None;
    loop {
        let mut look = HOUR;
        if let Err(error) = kept.write() {
            log::error!("the new certificate is in use, but cannot be written: {error:#}");
            look = Duration::from_secs(60);
        }
        let mut wait = kept.wait();
        if let Some(got) = got {
            wait = wait.max(HOUR.saturating_sub(got.elapsed()));
        }
        if !wait.is_zero() {
            // By the clock of the machine, which may be set or have slept.
            tokio::time::sleep(wait.min(look)).await;
            continue;
        }
        let one = tokio::time::timeout(PATIENCE, get(&kept, &authority)).await;
        match one.unwrap_or_else(|_| Err(anyhow::anyhow!("it takes too long"))) {
            Ok(()) => (failed, got) = (0, Some(Instant::now())),
            Err(error) => {
                let again = AGAIN[failed.min(AGAIN.len() - 1)];
                failed += 1;
                log::error!("no certificate, trying again in {} min: {error:#}", again / 60);
                tokio::time::sleep(Duration::from_secs(again)).await;
            }
        }
        kept.have.write().unwrap().challenge = None;
    }
}

/// When somebody else puts it there.
async fn look_for_another(kept: &Kept) {
    let changed = || std::fs::metadata(kept.file()).and_then(|file| file.modified()).ok();
    // Also the one from the start, which may have come while that was read.
    let mut last = None;
    let mut said: Option<Instant> = None;
    loop {
        let now = changed();
        if now.is_some() && now != last {
            let pem = std::fs::read(kept.file()).map_err(Into::into);
            if let Err(error) = pem.and_then(|pem| kept.take(&pem)) {
                log::error!("the certificate that was put there is not used: {error:#}");
            }
        }
        last = now;
        if kept.wait().is_zero() && said.is_none_or(|said| said.elapsed() >= DAY) {
            log::error!("somebody has to put a new certificate at {:?}", kept.file());
            said = Some(Instant::now());
        }
        tokio::time::sleep(LOOK).await;
    }
}

async fn get(kept: &Kept, authority: &Authority) -> Result<()> {
    let account = account(kept, authority).await?;
    let us = [Identifier::Dns(kept.domain.clone())];
    let mut order = account.new_order(&NewOrder::new(&us)).await.context("asking for one")?;
    let mut all = order.authorizations();
    while let Some(one) = all.next().await {
        let mut one = one?;
        match one.status {
            AuthorizationStatus::Valid => continue,
            AuthorizationStatus::Pending => {}
            other => bail!("they do not believe that the domain is ours: {other:?}"),
        }
        let mut challenge =
            one.challenge(ChallengeType::TlsAlpn01).context("they want proof of another kind")?;
        let proof = proof(&kept.domain, challenge.key_authorization().digest().as_ref())?;
        kept.have.write().unwrap().challenge = Some(proof);
        challenge.set_ready().await?;
    }
    let patience = RetryPolicy::default().timeout(Duration::from_secs(90));
    match order.poll_ready(&patience).await.context("showing that the domain is ours")? {
        OrderStatus::Ready => {}
        _ => {
            // They say why with the proof, not with the order.
            let mut why = "they do not say why".to_owned();
            let mut all = order.authorizations();
            while let Some(Ok(one)) = all.next().await {
                let said = one.challenges.iter().find_map(|one| one.error.as_ref()?.detail.clone());
                why = said.unwrap_or(why);
            }
            bail!(
                "they could not see that {} is this server. Is the DNS record right, and port 443 \
                 open? They say: {why}",
                kept.domain
            );
        }
    }
    let key = KeyPair::generate()?;
    let mut wanted = CertificateParams::new(vec![kept.domain.clone()])?;
    wanted.distinguished_name = Default::default();
    order.finalize_csr(wanted.serialize_request(&key)?.der()).await?;
    let chain = order.poll_certificate(&patience).await.context("fetching it")?;
    let pem = format!("{}{chain}", key.serialize_pem());
    let one = read(pem.as_bytes())?;
    let mut have = kept.have.write().unwrap();
    (have.good, have.unwritten) = (Some(one), Some(pem));
    Ok(())
}

/// Who we are to them. It is a key that was made the first time.
async fn account(kept: &Kept, authority: &Authority) -> Result<Account> {
    let file = kept.folder.join("account.json");
    let client = || -> Result<_> {
        let provider = rustls::crypto::aws_lc_rs::default_provider();
        let tls = match &authority.root {
            None => hyper_rustls::HttpsConnectorBuilder::new()
                .with_provider_and_webpki_roots(provider)?,
            Some(root) => {
                let mut roots = rustls::RootCertStore::empty();
                roots.add(CertificateDer::from_pem_file(root)?)?;
                let provider = Arc::new(provider);
                let config = rustls::ClientConfig::builder_with_provider(provider)
                    .with_safe_default_protocol_versions()?
                    .with_root_certificates(roots)
                    .with_no_client_auth();
                hyper_rustls::HttpsConnectorBuilder::new().with_tls_config(config)
            }
        };
        let connector = tls.https_only().enable_http1().build();
        let client = Client::builder(TokioExecutor::new()).build(connector);
        Ok(Account::builder_with_http(Box::new(client)))
    };
    match std::fs::read(&file) {
        Ok(text) => {
            // Somebody may have changed who gives out certificates since.
            let there: serde_json::Value = serde_json::from_slice(&text).unwrap_or_default();
            if there["directory"] == authority.directory.as_str()
                && let Ok(ours) = serde_json::from_value::<AccountCredentials>(there)
            {
                return client()?.from_credentials(ours).await.context("reaching them");
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).with_context(|| format!("reading {file:?}")),
    }
    let us =
        NewAccount { contact: &[], terms_of_service_agreed: true, only_return_existing: false };
    let (account, ours) = client()?
        .create(&us, authority.directory.clone(), None)
        .await
        .context("getting to know them")?;
    write(&file, &serde_json::to_vec(&ours)?)?;
    Ok(account)
}

/// The certificate that only somebody can show who knows what they told us.
fn proof(domain: &str, digest: &[u8]) -> Result<Arc<CertifiedKey>> {
    let key = KeyPair::generate()?;
    let mut shown = CertificateParams::new(vec![domain.to_owned()])?;
    shown.custom_extensions = vec![CustomExtension::new_acme_identifier(digest)];
    let shown = shown.self_signed(&key)?;
    let key = PrivateKeyDer::try_from(key.serialize_der()).map_err(anyhow::Error::msg)?;
    Ok(Arc::new(CertifiedKey::new(vec![shown.der().clone()], any_supported_type(&key)?)))
}

fn read(pem: &[u8]) -> Result<One> {
    let key = PrivateKeyDer::from_pem_slice(pem).context("the key")?;
    let chain = CertificateDer::pem_slice_iter(pem).collect::<Result<Vec<_>, _>>()?;
    let first = chain.first().context("no certificate is in it")?;
    let times = x509_cert::Certificate::from_der(first)?.tbs_certificate().validity().to_owned();
    let key = CertifiedKey::new(chain, any_supported_type(&key)?);
    key.keys_match()?;
    Ok(One {
        key: Arc::new(key),
        from: UNIX_EPOCH + times.not_before.to_unix_duration(),
        until: UNIX_EPOCH + times.not_after.to_unix_duration(),
    })
}

/// All of it or nothing, and for nobody else to read.
fn write(file: &Path, bytes: &[u8]) -> Result<()> {
    let new = file.with_extension("new");
    let write = || -> std::io::Result<()> {
        let _ = std::fs::remove_file(&new);
        let mut options = std::fs::File::options();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut to = options.open(&new)?;
        to.write_all(bytes)?;
        to.sync_all()?;
        std::fs::rename(&new, file)
    };
    write().with_context(|| format!("writing {file:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_could_not_be_written_is_written_later() {
        let folder = tempfile::tempdir().unwrap();
        let state = folder.path().join("state");
        let kept = Kept::open(&state, "example.org").unwrap();
        kept.have.write().unwrap().unwritten = Some("it".into());
        assert!(kept.write().is_err(), "there is no such folder");
        std::fs::create_dir(&state).unwrap();
        kept.write().unwrap();
        assert_eq!(std::fs::read_to_string(kept.file()).unwrap(), "it");
        std::fs::remove_file(kept.file()).unwrap();
        kept.write().unwrap();
        assert!(!kept.file().exists(), "once is enough");
    }
}
