//! 1:1 chats as two-member MLS groups on suite `0x0051` (ADR 0004).
//!
//! Nothing here is new cryptography: a chat is an OpenMLS group whose two
//! leaves carry Pigeon's root binding (leaf extension `0xf002`) in its
//! pairwise scope, naming the one peer the leaf was issued for. The person who
//! scanned a card sends a KeyPackage; the person whose card it was creates the
//! group and replies with the Welcome. Either side accepts the other's leaf
//! only when its root key hashes to the member id it expects and the leaf names
//! it as the peer.

use openmls::prelude::*;
use openmls_traits::OpenMlsProvider;
use openmls_traits::storage::StorageProvider as _;
use tls_codec::{Deserialize, Serialize};

use crate::Error;
use crate::group::GroupId as PigeonGroupId;
use crate::identity::{
    CIPHERSUITE, MemberId, MlsIdentityBinding, MlsLeafBinding, POLICY_EXTENSION_TYPE_ID,
    PlatformMlsSigner, SecureIdentity, SigningPublicKey, leaf_capabilities, require_ciphersuite,
};
use crate::storage::TransactionalOpenMlsStorage;
use crate::wire::MAX_MLS_OBJECT_BYTES;

/// A chat crosses relays and mesh, so messages arrive out of order more often
/// than in a group; this many earlier generations stay decryptable.
const OUT_OF_ORDER_TOLERANCE: u32 = 64;
const MAXIMUM_FORWARD_DISTANCE: u32 = 1000;

fn now_ms() -> Result<u64, Error> {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| Error::InvalidKey)?;
    u64::try_from(elapsed.as_millis()).map_err(|_| Error::InvalidKey)
}

fn sender_ratchet() -> SenderRatchetConfiguration {
    SenderRatchetConfiguration::new(OUT_OF_ORDER_TOLERANCE, MAXIMUM_FORWARD_DISTANCE)
}

/// A KeyPackage this client issued for one peer. Its private keys stay in the
/// OpenMLS storage until a Welcome consumes them or the chat no longer needs
/// them. `reference` is the TLS encoding of its `KeyPackageRef`.
pub(crate) struct IssuedKeyPackage {
    pub(crate) tls_bytes: Vec<u8>,
    pub(crate) reference: Vec<u8>,
}

pub(crate) fn issue_key_package<I: SecureIdentity>(
    identity: &I,
    storage: &TransactionalOpenMlsStorage,
    peer: MemberId,
) -> Result<IssuedKeyPackage, Error> {
    let binding = MlsIdentityBinding::create(identity)?;
    let provider = storage.provider();
    let bundle = KeyPackage::builder()
        .leaf_node_capabilities(leaf_capabilities())
        .leaf_node_extensions(MlsLeafBinding::pairwise(&binding, peer, now_ms()?).extensions()?)
        .build(
            CIPHERSUITE,
            provider,
            &PlatformMlsSigner(identity),
            binding.credential_with_key(),
        )
        .map_err(|_| Error::InvalidKey)?;
    let key_package = bundle.key_package();
    Ok(IssuedKeyPackage {
        tls_bytes: key_package
            .tls_serialize_detached()
            .map_err(|_| Error::Serialization)?,
        reference: key_package
            .hash_ref(provider.crypto())
            .map_err(|_| Error::Mls("hash KeyPackage"))?
            .tls_serialize_detached()
            .map_err(|_| Error::Serialization)?,
    })
}

/// Forgets an issued KeyPackage's private keys.
pub(crate) fn delete_key_package(
    storage: &TransactionalOpenMlsStorage,
    reference: &[u8],
) -> Result<(), Error> {
    storage
        .provider()
        .storage()
        .delete_key_package(
            &KeyPackageRef::tls_deserialize_exact(reference).map_err(|_| Error::Serialization)?,
        )
        .map_err(|_| Error::Mls("delete KeyPackage"))
}

/// A peer's KeyPackage that verified: OpenMLS's signature and lifetime
/// checks, suite `0x0051`, the root binding, and a pairwise scope naming us.
pub(crate) struct PeerKeyPackage {
    key_package: KeyPackage,
    root: SigningPublicKey,
    issued_at_ms: u64,
}

impl PeerKeyPackage {
    pub(crate) fn parse(bytes: &[u8], local: MemberId) -> Result<Self, Error> {
        if bytes.len() > MAX_MLS_OBJECT_BYTES {
            return Err(Error::ResourceLimit("pairwise KeyPackage bytes"));
        }
        let provider = openmls_rust_crypto::OpenMlsRustCrypto::default();
        let key_package = KeyPackageIn::tls_deserialize_exact(bytes)
            .map_err(|_| Error::Serialization)?
            .validate(provider.crypto(), ProtocolVersion::Mls10)
            .map_err(|_| Error::InvalidSignature)?;
        require_ciphersuite(key_package.ciphersuite())?;
        let binding = MlsLeafBinding::from_leaf(key_package.leaf_node())?;
        let Some((peer, issued_at_ms)) = binding.pairwise_peer() else {
            return Err(Error::InvalidSignature);
        };
        if peer != local || binding.member_id() == local {
            return Err(Error::InvalidSignature);
        }
        Ok(Self {
            issued_at_ms,
            root: binding.root_public_key(),
            key_package,
        })
    }

    pub(crate) fn root(&self) -> SigningPublicKey {
        self.root
    }

    pub(crate) fn member_id(&self) -> MemberId {
        MemberId::of(&self.root)
    }

    /// The issuer's clock, in Unix milliseconds, when it made this
    /// KeyPackage. Signed with the leaf.
    pub(crate) fn issued_at_ms(&self) -> u64 {
        self.issued_at_ms
    }
}

/// Creates the chat with `peer` and returns its id and the Welcome.
pub(crate) fn create<I: SecureIdentity>(
    identity: &I,
    storage: &TransactionalOpenMlsStorage,
    peer: &PeerKeyPackage,
) -> Result<(PigeonGroupId, Vec<u8>), Error> {
    let mut group_id = [0; 32];
    getrandom::getrandom(&mut group_id).map_err(|_| Error::Entropy)?;
    let binding = MlsIdentityBinding::create(identity)?;
    let signer = PlatformMlsSigner(identity);
    let provider = storage.provider();
    let mut group = MlsGroup::builder()
        .with_group_id(GroupId::from_slice(&group_id))
        .ciphersuite(CIPHERSUITE)
        .with_wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
        .use_ratchet_tree_extension(true)
        .sender_ratchet_configuration(sender_ratchet())
        .with_capabilities(leaf_capabilities())
        .with_leaf_node_extensions(
            MlsLeafBinding::pairwise(&binding, peer.member_id(), now_ms()?).extensions()?,
        )
        .map_err(|_| Error::Mls("set pairwise leaf binding"))?
        .build(provider, &signer, binding.credential_with_key())
        .map_err(|_| Error::Mls("create pairwise group"))?;
    let bundle = group
        .commit_builder()
        .propose_adds([peer.key_package.clone()])
        .load_psks(provider.storage())
        .map_err(|_| Error::Mls("load pre-shared keys"))?
        .build(provider.rand(), provider.crypto(), &signer, |_| true)
        .map_err(|_| Error::Mls("build pairwise add commit"))?
        .stage_commit(provider)
        .map_err(|_| Error::Mls("stage pairwise add commit"))?;
    let welcome = bundle
        .to_welcome_msg()
        .ok_or(Error::Mls("create pairwise Welcome"))?
        .tls_serialize_detached()
        .map_err(|_| Error::Serialization)?;
    group
        .merge_pending_commit(provider)
        .map_err(|_| Error::Mls("merge pairwise add commit"))?;
    Ok((PigeonGroupId::from_bytes(group_id), welcome))
}

/// A parsed Welcome and the KeyPackage references it was encrypted to.
pub(crate) struct PairwiseWelcome {
    welcome: Welcome,
}

impl PairwiseWelcome {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_MLS_OBJECT_BYTES {
            return Err(Error::ResourceLimit("pairwise Welcome bytes"));
        }
        let message =
            MlsMessageIn::tls_deserialize_exact(bytes).map_err(|_| Error::Serialization)?;
        let MlsMessageBodyIn::Welcome(welcome) = message.extract() else {
            return Err(Error::Serialization);
        };
        require_ciphersuite(welcome.ciphersuite())?;
        Ok(Self { welcome })
    }

    /// Whether the Welcome carries secrets for the KeyPackage `reference`.
    pub(crate) fn is_for(&self, reference: &[u8]) -> bool {
        self.welcome.secrets().iter().any(|secrets| {
            secrets
                .new_member()
                .tls_serialize_detached()
                .is_ok_and(|encoded| encoded == reference)
        })
    }
}

/// The chat a Welcome opened, after its roster checked out.
pub(crate) struct JoinedChat {
    pub(crate) group_id: PigeonGroupId,
    pub(crate) peer_root: SigningPublicKey,
    pub(crate) peer_issued_at_ms: u64,
}

/// Joins the chat a Welcome describes. The group must have exactly this
/// client and `peer`, no group policy, and two pairwise leaves naming each
/// other. The caller has checked the Welcome is for its pending KeyPackage.
pub(crate) fn join<I: SecureIdentity>(
    identity: &I,
    storage: &TransactionalOpenMlsStorage,
    welcome: PairwiseWelcome,
    peer: MemberId,
) -> Result<JoinedChat, Error> {
    let local = MemberId::of(&identity.ensure_public_key(crate::IdentityPurpose::Root)?);
    let config = MlsGroupJoinConfig::builder()
        .use_ratchet_tree_extension(true)
        .wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
        .sender_ratchet_configuration(sender_ratchet())
        .build();
    let group = StagedWelcome::new_from_welcome(storage.provider(), &config, welcome.welcome, None)
        .map_err(|_| Error::Mls("stage pairwise Welcome"))?
        .into_group(storage.provider())
        .map_err(|_| Error::Mls("join pairwise Welcome"))?;
    require_ciphersuite(group.ciphersuite())?;
    if group
        .extensions()
        .unknown(POLICY_EXTENSION_TYPE_ID)
        .is_some()
        || group.members().count() != 2
        || MemberId::from_credential(group.credential().map_err(|_| Error::InvalidKey)?)? != local
    {
        return Err(Error::InvalidSignature);
    }
    let peer_leaf = group
        .members()
        .find(|member| member.index != group.own_leaf_index())
        .and_then(|member| group.public_group().leaf(member.index))
        .ok_or(Error::InvalidSignature)?;
    let binding = MlsLeafBinding::from_leaf(peer_leaf)?;
    let Some((named, peer_issued_at_ms)) = binding.pairwise_peer() else {
        return Err(Error::InvalidSignature);
    };
    if binding.member_id() != peer || named != local {
        return Err(Error::InvalidSignature);
    }
    Ok(JoinedChat {
        group_id: PigeonGroupId::from_bytes(
            group
                .group_id()
                .as_slice()
                .try_into()
                .map_err(|_| Error::InvalidSignature)?,
        ),
        peer_root: binding.root_public_key(),
        peer_issued_at_ms,
    })
}

/// The group a chat message names in its clear header.
pub(crate) fn message_group_id(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    Ok(parse_message(bytes)?.group_id().as_slice().to_vec())
}

fn parse_message(bytes: &[u8]) -> Result<ProtocolMessage, Error> {
    if bytes.len() > MAX_MLS_OBJECT_BYTES {
        return Err(Error::ResourceLimit("pairwise message bytes"));
    }
    let message = MlsMessageIn::tls_deserialize_exact(bytes).map_err(|_| Error::Serialization)?;
    if message.wire_format() != WireFormat::PrivateMessage {
        return Err(Error::InvalidSignature);
    }
    message
        .try_into_protocol_message()
        .map_err(|_| Error::Serialization)
}

pub(crate) fn encrypt<I: SecureIdentity>(
    identity: &I,
    storage: &TransactionalOpenMlsStorage,
    group_id: PigeonGroupId,
    plaintext: &[u8],
) -> Result<Vec<u8>, Error> {
    let provider = storage.provider();
    let mut group = load(storage, group_id)?;
    group
        .create_message(provider, &PlatformMlsSigner(identity), plaintext)
        .map_err(|_| Error::Mls("encrypt pairwise message"))?
        .tls_serialize_detached()
        .map_err(|_| Error::Serialization)
}

/// Decrypts an application message from `peer`. Commits and proposals are
/// refused: a chat never changes its roster.
pub(crate) fn decrypt(
    storage: &TransactionalOpenMlsStorage,
    group_id: PigeonGroupId,
    bytes: &[u8],
    peer: MemberId,
) -> Result<Vec<u8>, Error> {
    let message = parse_message(bytes)?;
    let mut group = load(storage, group_id)?;
    let processed = group
        .process_message(storage.provider(), message)
        .map_err(|_| Error::Decryption)?;
    if MemberId::from_credential(processed.credential())? != peer {
        return Err(Error::InvalidSignature);
    }
    let ProcessedMessageContent::ApplicationMessage(application) = processed.into_content() else {
        return Err(Error::InvalidSignature);
    };
    Ok(application.into_bytes())
}

/// Deletes a chat's group state and its current private keys.
pub(crate) fn delete(
    storage: &TransactionalOpenMlsStorage,
    group_id: PigeonGroupId,
) -> Result<(), Error> {
    let mut group = load(storage, group_id)?;
    let store = storage.provider().storage();
    store
        .delete_encryption_key_pair(
            group
                .own_leaf_node()
                .ok_or(Error::InvalidKey)?
                .encryption_key(),
        )
        .map_err(|_| Error::Mls("delete pairwise leaf key"))?;
    store
        .delete_encryption_epoch_key_pairs(
            group.group_id(),
            &group.epoch(),
            group.own_leaf_index().u32(),
        )
        .map_err(|_| Error::Mls("delete pairwise epoch keys"))?;
    group
        .delete(store)
        .map_err(|_| Error::Mls("delete pairwise group"))
}

fn load(storage: &TransactionalOpenMlsStorage, group_id: PigeonGroupId) -> Result<MlsGroup, Error> {
    MlsGroup::load(
        storage.provider().storage(),
        &GroupId::from_slice(group_id.as_bytes()),
    )
    .map_err(|_| Error::Mls("load pairwise group"))?
    .ok_or(Error::Mls("pairwise group not found"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{IdentityError, IdentityPurpose, Signature, SigningKeypair};

    struct Keys {
        root: SigningKeypair,
        mls: SigningKeypair,
    }

    impl Keys {
        fn new(seed: u8) -> Self {
            Self {
                root: SigningKeypair::from_seed(&[seed; 32]),
                mls: SigningKeypair::from_seed(&[seed.wrapping_add(100); 32]),
            }
        }

        fn member(&self) -> MemberId {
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

        fn sign(
            &self,
            purpose: IdentityPurpose,
            message: &[u8],
        ) -> Result<Signature, IdentityError> {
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
}
