// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! The Amazon Trust Services root CAs. AWS IoT Core's ATS endpoints chain to one of these.

pub const AMAZON_ROOT_CA1: &str = include_str!("../assets/AmazonRootCA1.pem");
pub const AMAZON_ROOT_CA2: &str = include_str!("../assets/AmazonRootCA2.pem");
pub const AMAZON_ROOT_CA3: &str = include_str!("../assets/AmazonRootCA3.pem");
pub const AMAZON_ROOT_CA4: &str = include_str!("../assets/AmazonRootCA4.pem");

/// All four, in order.
pub const ALL: &[&str] = &[
    AMAZON_ROOT_CA1,
    AMAZON_ROOT_CA2,
    AMAZON_ROOT_CA3,
    AMAZON_ROOT_CA4,
];

#[cfg(test)]
mod tests {
    use rustls_pki_types::pem::PemObject;
    use rustls_pki_types::CertificateDer;

    #[test]
    fn bundled_cas_parse() {
        let pem = super::ALL.concat();
        let certs: Vec<_> = CertificateDer::pem_slice_iter(pem.as_bytes())
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(certs.len(), 4);
    }
}
