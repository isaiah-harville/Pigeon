// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::path::PathBuf;
use std::process::Command;

use crate::ca::ThrowawayCa;
use crate::process::{free_port, Process};
use crate::Paths;

/// Which key exchange groups the proxy offers.
#[derive(Clone, Copy, Debug)]
pub enum ProxyGroups {
    /// OpenSSL's defaults, which include `X25519MLKEM768` from 3.5 on.
    OpenSslDefault,
    /// Only this classical group, the way a relay behind an old TLS proxy
    /// behaves. The name is OpenSSL's, such as `prime256v1`.
    ClassicalOnly(&'static str),
}

/// `scripts/live-relay/tls_proxy.py` terminating TLS on a loopback port and
/// forwarding to a relay.
pub struct TlsProxy {
    port: u16,
    openssl: String,
    process: Process,
}

impl TlsProxy {
    pub fn start(paths: &Paths, relay_port: u16, ca: &ThrowawayCa, groups: ProxyGroups) -> Self {
        let python = UvPython::find(paths);
        require_post_quantum_openssl(&python.openssl).unwrap_or_else(|problem| panic!("{problem}"));
        eprintln!("tls proxy: {}", python.openssl);
        let port = free_port();
        let mut command = Command::new(&python.executable);
        command
            .current_dir(&paths.repo)
            .arg("scripts/live-relay/tls_proxy.py")
            .arg(port.to_string())
            .arg(relay_port.to_string())
            .arg(&ca.leaf_pem)
            .arg(&ca.leaf_key);
        if let ProxyGroups::ClassicalOnly(group) = groups {
            command.args(["--only-group", group]);
        }
        let mut process = Process::spawn("tls_proxy.py", command);
        process.wait_for_line("tls proxy listening");
        Self {
            port,
            openssl: python.openssl,
            process,
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// How many connections the relay behind this proxy holds now.
    pub fn relay_connections(&self) -> usize {
        self.process
            .output()
            .lines()
            .rev()
            .find_map(|line| line.strip_prefix("relay connections: ")?.parse().ok())
            .unwrap_or(0)
    }

    /// The proxy's `ssl.OPENSSL_VERSION`, such as `OpenSSL 3.5.6 7 Apr 2026`.
    pub fn openssl(&self) -> &str {
        &self.openssl
    }
}

/// uv's own Python build, never the system one, which on Ubuntu 24.04 links
/// OpenSSL 3.0. The proxy runs on it directly, without uv in between, so
/// stopping the proxy stops Python.
struct UvPython {
    executable: PathBuf,
    openssl: String,
}

impl UvPython {
    fn find(paths: &Paths) -> Self {
        let output = Command::new("uv")
            .current_dir(&paths.repo)
            .args(["run", "--no-project", "--managed-python", "python", "-c"])
            .arg("import ssl, sys; print(sys.executable); print(ssl.OPENSSL_VERSION)")
            .output()
            .unwrap_or_else(|error| {
                panic!("cannot run uv ({error}). Install it from https://docs.astral.sh/uv/; the TLS proxy runs on uv's Python")
            });
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut lines = stdout.lines();
        match (output.status.success(), lines.next(), lines.next()) {
            (true, Some(executable), Some(openssl)) => Self {
                executable: executable.into(),
                openssl: openssl.into(),
            },
            _ => panic!(
                "`uv run --no-project --managed-python python` failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ),
        }
    }
}

/// Accepts the proxy's OpenSSL only from 3.5 on, the first release with
/// `X25519MLKEM768`. `version` is Python's `ssl.OPENSSL_VERSION`.
pub fn require_post_quantum_openssl(version: &str) -> Result<(), String> {
    let refuse = || {
        Err(format!(
            "the TLS proxy's Python links {version}, which has no X25519MLKEM768; it needs OpenSSL 3.5 or newer. Run the proxy on uv's managed Python (`uv run --no-project --managed-python python`), whose builds bundle OpenSSL 3.5; a system Python often links an older OpenSSL"
        ))
    };
    let Some(number) = version.strip_prefix("OpenSSL ") else {
        return refuse();
    };
    let mut parts = number
        .split(|c: char| !c.is_ascii_digit())
        .map(|part| part.parse::<u32>().ok());
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(major), Some(minor)) if (major, minor) >= (3, 5) => Ok(()),
        _ => refuse(),
    }
}

#[cfg(test)]
mod tests {
    use super::require_post_quantum_openssl;

    #[test]
    fn openssl_3_5_and_newer_are_accepted() {
        for version in [
            "OpenSSL 3.5.0 8 Apr 2025",
            "OpenSSL 3.5.6 7 Apr 2026",
            "OpenSSL 3.6.1 27 Jan 2026",
            "OpenSSL 4.0.0 14 Apr 2026",
        ] {
            assert_eq!(require_post_quantum_openssl(version), Ok(()), "{version}");
        }
    }

    #[test]
    fn older_openssl_and_libressl_are_refused_with_a_pointer_to_uv() {
        for version in [
            "OpenSSL 3.0.13 30 Jan 2024",
            "OpenSSL 3.4.1 11 Feb 2025",
            "OpenSSL 1.1.1w  11 Sep 2023",
            "LibreSSL 2.8.3",
            "",
        ] {
            let problem = require_post_quantum_openssl(version).unwrap_err();
            assert!(
                problem.contains("uv run --no-project --managed-python python"),
                "{problem}"
            );
            assert!(problem.contains("OpenSSL 3.5"), "{problem}");
        }
    }
}
