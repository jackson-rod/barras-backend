//! A certificate authority made for one test, and the certificates it signs for the servers of
//! that test's containers, so that no key is ever committed.

use std::fs;
use std::path::Path;

use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose,
};
use tempfile::NamedTempFile;

/// A certificate authority that one test makes, and the file that holds its certificate, for a
/// client that reads its root from a path, as a database URL's `sslrootcert` names it. Each test
/// makes its own, so a server another test's authority signed is one this one never trusts.
///
/// Dropping it removes the file, also while a failed test unwinds.
#[derive(Debug)]
pub struct TestAuthority {
    issuer: Issuer<'static, KeyPair>,
    root: NamedTempFile,
}

impl TestAuthority {
    /// A new authority, its certificate written in PEM to a file of its own in `parent`, which is
    /// the test target's `env!("CARGO_TARGET_TMPDIR")`: an absolute path that cargo sets while it
    /// compiles a test target, so this crate reads no environment variable to find a folder.
    pub fn new(parent: impl AsRef<Path>) -> Self {
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        params.distinguished_name = named("Barras test authority");
        let key = generate_key();
        let certificate = params
            .self_signed(&key)
            .unwrap_or_else(|error| panic!("cannot sign the authority's certificate: {error}"));
        let root = tempfile::Builder::new()
            .prefix("test-authority-")
            .suffix(".pem")
            .tempfile_in(parent.as_ref())
            .unwrap_or_else(|error| panic!("cannot make the authority's file: {error}"));
        fs::write(root.path(), certificate.pem())
            .unwrap_or_else(|error| panic!("cannot write the authority's file: {error}"));
        Self {
            issuer: Issuer::new(params, key),
            root,
        }
    }

    /// The file that holds the authority's certificate in PEM.
    pub fn root_path(&self) -> &Path {
        self.root.path()
    }

    /// A certificate for a server that a client reaches at `127.0.0.1` or `localhost`, as it
    /// reaches a container's published port.
    pub fn server_certificate(&self) -> ServerCertificate {
        self.certificate_for(&["127.0.0.1", "localhost"])
    }

    /// A certificate for a server named `name` alone, such as `db.example`: one that a client
    /// reaching it at `127.0.0.1` must refuse, since it names another host.
    pub fn server_certificate_for(&self, name: &str) -> ServerCertificate {
        self.certificate_for(&[name])
    }

    fn certificate_for(&self, names: &[&str]) -> ServerCertificate {
        let names: Vec<String> = names.iter().map(|&name| name.to_owned()).collect();
        let mut params = CertificateParams::new(names)
            .unwrap_or_else(|error| panic!("cannot name a server's certificate: {error}"));
        params.distinguished_name = named("Barras test server");
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let key = generate_key();
        let certificate = params
            .signed_by(&key, &self.issuer)
            .unwrap_or_else(|error| panic!("cannot sign a server's certificate: {error}"));
        ServerCertificate {
            certificate: certificate.pem(),
            key: key.serialize_pem(),
        }
    }
}

/// A server's certificate, which a [`TestAuthority`] signed, and its private key, both in PEM,
/// for a container of the testkit to serve TLS with.
#[derive(Debug, Clone)]
pub struct ServerCertificate {
    certificate: String,
    key: String,
}

impl ServerCertificate {
    /// The certificate, in PEM.
    pub fn certificate_pem(&self) -> &str {
        &self.certificate
    }

    /// The private key, in PEM.
    pub fn key_pem(&self) -> &str {
        &self.key
    }
}

fn named(common_name: &str) -> DistinguishedName {
    let mut name = DistinguishedName::new();
    name.push(DnType::CommonName, common_name);
    name
}

fn generate_key() -> KeyPair {
    KeyPair::generate().unwrap_or_else(|error| panic!("cannot make a key: {error}"))
}
