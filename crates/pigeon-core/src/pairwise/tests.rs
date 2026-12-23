// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::identity::{IdentityError, IdentityPurpose, Signature, SigningKeypair};

pub(crate) struct Keys {
    root: SigningKeypair,
    mls: SigningKeypair,
}

impl Keys {
    pub(crate) fn new(seed: u8) -> Self {
        Self {
            root: SigningKeypair::from_seed(&[seed; 32]),
            mls: SigningKeypair::from_seed(&[seed.wrapping_add(100); 32]),
        }
    }

    pub(crate) fn member(&self) -> MemberId {
        MemberId::of(&self.root.public_key())
    }

    fn key(&self, purpose: &IdentityPurpose) -> Result<&SigningKeypair, IdentityError> {
        match purpose {
            IdentityPurpose::Root => Ok(&self.root),
            IdentityPurpose::Mls => Ok(&self.mls),
            _ => Err(IdentityError::Unavailable),
        }
    }
}

impl SecureIdentity for Keys {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        Ok(self.key(&purpose)?.public_key())
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        Ok(self.key(&purpose)?.sign(message))
    }
}

#[test]
fn a_welcome_from_anyone_but_the_expected_peer_is_refused() {
    let (alice, bob, carol) = (Keys::new(1), Keys::new(2), Keys::new(3));
    let alice_storage = TransactionalOpenMlsStorage::new();
    let issued = issue_key_package(&alice, &alice_storage, bob.member()).unwrap();
    // Carol intercepts the KeyPackage meant for Bob and, skipping the
    // check that it names her, builds a chat from it.
    let provider = openmls_rust_crypto::OpenMlsRustCrypto::default();
    let key_package = KeyPackageIn::tls_deserialize_exact(&issued.tls_bytes)
        .unwrap()
        .validate(provider.crypto(), ProtocolVersion::Mls10)
        .unwrap();
    let intercepted = PeerKeyPackage {
        key_package,
        root: alice.root.public_key(),
        issued_at_ms: 1,
    };
    let carol_storage = TransactionalOpenMlsStorage::new();
    let (_, welcome) = create(&carol, &carol_storage, &intercepted).unwrap();
    let welcome = PairwiseWelcome::parse(&welcome).unwrap();
    assert!(welcome.is_for(&issued.reference));

    let joined = join(&alice, &alice_storage, welcome, bob.member());
    assert!(matches!(joined, Err(Error::InvalidSignature)));
}

#[test]
fn a_key_package_for_another_member_is_refused() {
    let (alice, bob, carol) = (Keys::new(1), Keys::new(2), Keys::new(3));
    let issued =
        issue_key_package(&alice, &TransactionalOpenMlsStorage::new(), bob.member()).unwrap();
    assert!(PeerKeyPackage::parse(&issued.tls_bytes, bob.member()).is_ok());
    assert!(matches!(
        PeerKeyPackage::parse(&issued.tls_bytes, carol.member()),
        Err(Error::InvalidSignature)
    ));
}

#[test]
fn an_outstanding_key_package_is_the_one_issued_until_its_keys_are_deleted() {
    let (alice, bob) = (Keys::new(1), Keys::new(2));
    let storage = TransactionalOpenMlsStorage::new();
    let issued = issue_key_package(&alice, &storage, bob.member()).unwrap();
    assert_eq!(
        outstanding_key_package(&storage, &issued.reference).unwrap(),
        Some(issued.tls_bytes)
    );
    delete_key_package(&storage, &issued.reference).unwrap();
    assert_eq!(
        outstanding_key_package(&storage, &issued.reference).unwrap(),
        None
    );
}

#[test]
fn an_expired_key_package_is_not_outstanding() {
    let (alice, bob) = (Keys::new(1), Keys::new(2));
    let storage = TransactionalOpenMlsStorage::new();
    let binding = MlsIdentityBinding::create(&alice).unwrap();
    let bundle = KeyPackage::builder()
        .key_package_lifetime(Lifetime::init(1, 2))
        .leaf_node_capabilities(leaf_capabilities(LeafSupport::Devices))
        .leaf_node_extensions(
            MlsLeafBinding::pairwise(&binding, bob.member(), 1)
                .extensions()
                .unwrap(),
        )
        .build(
            CIPHERSUITE,
            storage.provider(),
            &PlatformMlsSigner::new(&alice),
            binding.credential_with_key(),
        )
        .unwrap();
    let reference = bundle
        .key_package()
        .hash_ref(storage.provider().crypto())
        .unwrap()
        .tls_serialize_detached()
        .unwrap();
    assert_eq!(outstanding_key_package(&storage, &reference).unwrap(), None);
}
