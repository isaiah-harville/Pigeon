use super::signing::{Signature, SigningKeypair, SigningPublicKey};
use super::{IdentityError, IdentityPurpose, SecureIdentity};

/// A root-only platform identity for unit tests.
pub(crate) struct RootOnlyIdentity(SigningKeypair);

impl RootOnlyIdentity {
    pub(crate) fn from_seed(seed: u8) -> Self {
        Self(SigningKeypair::from_seed(&[seed; 32]))
    }

    pub(crate) fn public_key(&self) -> SigningPublicKey {
        self.0.public_key()
    }
}

impl SecureIdentity for RootOnlyIdentity {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        assert_eq!(purpose, IdentityPurpose::Root);
        Ok(self.0.public_key())
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        assert_eq!(purpose, IdentityPurpose::Root);
        Ok(self.0.sign(message))
    }

    fn ensure_mls_public_key(&self) -> Result<[u8; 32], IdentityError> {
        Err(IdentityError::Unavailable)
    }

    fn sign_mls(&self, _message: &[u8]) -> Result<[u8; 64], IdentityError> {
        Err(IdentityError::Unavailable)
    }
}
