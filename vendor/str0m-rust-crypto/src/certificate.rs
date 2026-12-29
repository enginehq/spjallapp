//! The certificate that a side of a connection signs with. Nobody vouches for it: the other side is
//! told its fingerprint over a way that it trusts already.

use std::time::{Duration, SystemTime};

use p256::ecdsa::{DerSignature, SigningKey};
use p256::pkcs8::{EncodePrivateKey, EncodePublicKey};
use x509_cert::TbsCertificate;
use x509_cert::builder::profile::BuilderProfile;
use x509_cert::builder::{Builder, CertificateBuilder};
use x509_cert::der::{Decode, Encode};
use x509_cert::ext::Extension;
use x509_cert::name::Name;
use x509_cert::serial_number::SerialNumber;
use x509_cert::spki::{SubjectPublicKeyInfoOwned, SubjectPublicKeyInfoRef};
use x509_cert::time::{Time, Validity};

const YEAR: Duration = Duration::from_secs(365 * 24 * 60 * 60);

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

struct SelfSigned(Name);

impl BuilderProfile for SelfSigned {
    fn get_issuer(&self, subject: &Name) -> Name {
        subject.clone()
    }

    fn get_subject(&self) -> Name {
        self.0.clone()
    }

    fn build_extensions(
        &self,
        _key: SubjectPublicKeyInfoRef<'_>,
        _issuer_key: SubjectPublicKeyInfoRef<'_>,
        _certificate: &TbsCertificate,
    ) -> x509_cert::builder::Result<Vec<Extension>> {
        Ok(Vec::new())
    }
}

/// The certificate, and the private key for it as PKCS #8, both as DER.
pub fn generate() -> Fallible<(Vec<u8>, Vec<u8>)> {
    // As good as every number is a key; the few that are not are said to be wrong.
    let mut random = [0; 32];
    let key = loop {
        getrandom::fill(&mut random)?;
        if let Ok(key) = SigningKey::from_slice(&random) {
            break key;
        }
    };
    random.fill(0);
    let public = key.verifying_key().to_public_key_der()?;
    let public = SubjectPublicKeyInfoOwned::from_der(public.as_bytes())?;

    // Firefox wants every certificate of everybody to have another number.
    let mut number = [0; 16];
    getrandom::fill(&mut number)?;
    number[0] = number[0] & 0x7f | 0x40;

    let now = SystemTime::now();
    let certificate = CertificateBuilder::new(
        SelfSigned("CN=DTLS Peer,O=DTLS".parse()?),
        SerialNumber::new(&number)?,
        // Somebody's clock may be a little behind.
        Validity::new(
            Time::try_from(now - Duration::from_secs(24 * 60 * 60))?,
            Time::try_from(now + YEAR)?,
        ),
        public,
    )?;
    let certificate = certificate.build::<_, DerSignature>(&key)?;
    Ok((certificate.to_der()?, key.to_pkcs8_der()?.as_bytes().to_vec()))
}
