// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::path::{Path, PathBuf};

use pigeon_client::tls::TlsRoots;
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
};

/// A CA made for one run and the proxy's `localhost` certificate signed by
/// it. The files live in the run's temporary directory and die with it.
pub struct ThrowawayCa {
    pub root_pem: PathBuf,
    pub leaf_pem: PathBuf,
    pub leaf_key: PathBuf,
}

impl ThrowawayCa {
    pub fn create(dir: &Path) -> Result<Self, rcgen::Error> {
        let mut ca = CertificateParams::new(Vec::<String>::new())?;
        ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca.distinguished_name
            .push(DnType::CommonName, "Pigeon e2e throwaway CA");
        let ca_key = KeyPair::generate()?;
        let root = ca.self_signed(&ca_key)?;

        let mut leaf = CertificateParams::new(vec!["localhost".into(), "127.0.0.1".into()])?;
        leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let leaf_key = KeyPair::generate()?;
        let leaf = leaf.signed_by(&leaf_key, &Issuer::new(ca, ca_key))?;

        let files = Self {
            root_pem: dir.join("ca.pem"),
            leaf_pem: dir.join("leaf.pem"),
            leaf_key: dir.join("leaf.key"),
        };
        let write = |path: &Path, pem: String| {
            std::fs::write(path, pem).map_err(|error| rcgen::Error::PemError(error.to_string()))
        };
        write(&files.root_pem, root.pem())?;
        write(&files.leaf_pem, leaf.pem())?;
        write(&files.leaf_key, leaf_key.serialize_pem())?;
        Ok(files)
    }

    /// The roots a client passes to trust this CA, read back from the PEM
    /// file the way `pigeon --relay-ca` reads one.
    pub fn roots(&self) -> TlsRoots {
        TlsRoots::with_pem_file(&self.root_pem).expect("the throwaway CA's PEM parses")
    }
}
