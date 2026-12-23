use openmls::prelude::*;
use openmls_traits::OpenMlsProvider;
use tls_codec::{Deserialize, Serialize};

use super::mutation::{delete_group, group_config, load_group};
use super::removal::{restore_own_leave, take_own_leave};
use super::roster::{
    group_policy, member_index, policy_extensions, require_own_leaf, verify_group_policy,
};
use super::{GroupCreationConfig, GroupEngine};
use crate::Error;
use crate::directory::GroupList;
use crate::group::{
    AuthenticatedGroupMessage, ChainPlace, GroupAction, GroupApplication, GroupCiphertext,
    GroupMessageId, PendingMutation, PigeonGroupPolicy, PolicyEvent, RecoveryCertificate,
};
use crate::identity::{
    CIPHERSUITE, GroupJoinMaterial, GroupMemberKeys, LeafSupport, MemberId, MlsIdentityBinding,
    MlsLeafBinding, ORDER_START_EXTENSION_TYPE_ID, PlatformMlsSigner, SecureIdentity,
    SigningPublicKey, leaf_capabilities, require_ciphersuite,
};
use crate::pairwise::sender_ratchet;
use crate::storage::TransactionalOpenMlsStorage;
use crate::wire::{MAX_FUTURE_EPOCHS, MAX_MLS_OBJECT_BYTES, MAX_PAST_EPOCHS};

pub(crate) struct JoinedGroup {
    pub(crate) engine: GroupEngine,
    pub(crate) adder: MemberId,
    pub(crate) place: Option<ChainPlace>,
}

impl GroupEngine {
    pub(crate) fn restore(
        storage: &TransactionalOpenMlsStorage,
        policy: PigeonGroupPolicy,
        expected_epoch: u64,
    ) -> Result<Self, Error> {
        let group = load_group(storage.provider(), policy.group_id())?;
        verify_group_policy(&group, &policy)?;
        if group.epoch().as_u64() != expected_epoch {
            return Err(Error::InvalidSignature);
        }
        Ok(Self {
            group_id: policy.group_id(),
            policy,
            epoch: expected_epoch,
            pending: None,
        })
    }

    pub(crate) fn restore_pending(
        storage: &TransactionalOpenMlsStorage,
        policy: PigeonGroupPolicy,
        expected_epoch: u64,
        commit: Vec<u8>,
        next_policy: PigeonGroupPolicy,
        event: PolicyEvent,
        lists: &[GroupList],
    ) -> Result<Self, Error> {
        policy.validate_event(&next_policy, &event, lists)?;
        let mut engine = Self::restore(storage, policy, expected_epoch)?;
        engine.pending = Some(PendingMutation {
            commit,
            policy: next_policy,
            event,
            welcome: None,
        });
        Ok(engine)
    }

    pub(crate) fn restore_recovery_pending(
        storage: &TransactionalOpenMlsStorage,
        policy: PigeonGroupPolicy,
        expected_epoch: u64,
        commit: Vec<u8>,
        next_policy: PigeonGroupPolicy,
        event: PolicyEvent,
        certificate: &RecoveryCertificate,
    ) -> Result<Self, Error> {
        let expected = policy.recover(&next_policy, event.actor, certificate)?;
        if expected != event {
            return Err(Error::InvalidSignature);
        }
        let mut engine = Self::restore(storage, policy, expected_epoch)?;
        engine.pending = Some(PendingMutation {
            commit,
            policy: next_policy,
            event,
            welcome: None,
        });
        Ok(engine)
    }

    pub fn encrypt_application<I: SecureIdentity>(
        &mut self,
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
        application: GroupApplication,
    ) -> Result<GroupCiphertext, Error> {
        let sender = identity.ensure_public_key(crate::IdentityPurpose::Root)?;
        if !self.policy.members().contains(&sender) || self.policy.dissolved() {
            return Err(Error::InvalidSignature);
        }
        let mut message_id = [0_u8; 16];
        getrandom::getrandom(&mut message_id).map_err(|_| Error::Entropy)?;
        let message_id = GroupMessageId::from_bytes(message_id);
        let plaintext = crate::group::message::encode_content(
            self.group_id,
            self.epoch,
            sender,
            message_id,
            application,
        )?;
        let provider = storage.provider();
        let signer = PlatformMlsSigner::new(identity);
        let mut group = load_group(provider, self.group_id)?;
        require_own_leaf(&group, sender)?;
        let ciphertext = group
            .create_message(provider, &signer, &plaintext)
            .map_err(|_| signer.refused("encrypt group application"))?
            .tls_serialize_detached()
            .map_err(|_| Error::Serialization)?;
        Ok(GroupCiphertext::new(
            self.group_id,
            self.epoch,
            message_id,
            ciphertext,
        ))
    }

    pub fn decrypt_application(
        &mut self,
        storage: &mut TransactionalOpenMlsStorage,
        ciphertext: &GroupCiphertext,
    ) -> Result<AuthenticatedGroupMessage, Error> {
        if ciphertext.group_id() != self.group_id
            || ciphertext.epoch() > self.epoch
            || self.epoch.saturating_sub(ciphertext.epoch()) > MAX_FUTURE_EPOCHS as u64
        {
            return Err(Error::InvalidSignature);
        }
        if ciphertext.ciphertext().len() > MAX_MLS_OBJECT_BYTES {
            return Err(Error::ResourceLimit("MLS application bytes"));
        }
        let provider = storage.provider();
        let mut group = load_group(provider, self.group_id)?;
        let message = MlsMessageIn::tls_deserialize_exact(ciphertext.ciphertext())
            .map_err(|_| Error::Serialization)?;
        let protocol_message = message
            .try_into_protocol_message()
            .map_err(|_| Error::Serialization)?;
        let processed = group
            .process_message(provider, protocol_message)
            .map_err(|_| Error::Mls("decrypt group application"))?;
        let sender = MemberId::from_credential(processed.credential())?;
        let ProcessedMessageContent::ApplicationMessage(application) = processed.into_content()
        else {
            return Err(Error::Mls("group input was not an application message"));
        };
        crate::group::message::decode_content(&application.into_bytes(), ciphertext, sender)
    }

    pub fn create<I: SecureIdentity>(
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
        config: GroupCreationConfig,
        materials: Vec<GroupJoinMaterial>,
    ) -> Result<(Self, Vec<u8>), Error> {
        let (engine, _, welcome) =
            Self::create_configured(identity, storage, config, materials, None)?;
        Ok((engine, welcome))
    }

    pub(crate) fn create_configured<I: SecureIdentity>(
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
        config: GroupCreationConfig,
        materials: Vec<GroupJoinMaterial>,
        persons: Option<&FoundingPersons>,
    ) -> Result<(Self, Vec<u8>, Vec<u8>), Error> {
        let owner = identity.ensure_public_key(crate::IdentityPurpose::Root)?;
        let owner_keys = GroupMemberKeys::issue(identity, owner, config.group_id)?;
        let mut member_keys = Vec::with_capacity(materials.len() + 1);
        member_keys.push(owner_keys.clone());
        let mut key_packages = Vec::with_capacity(materials.len());
        for material in materials {
            material.verify_for_requester(
                owner,
                owner,
                config.group_id,
                config.coordinator.coordination_id,
            )?;
            member_keys.push(material.member_keys());
            key_packages.push(material.key_package().validated_key_package()?);
        }

        let policy = PigeonGroupPolicy::new(
            config.group_id,
            owner,
            member_keys,
            config.name,
            config.relay_url,
            config.coordinator,
        )?;
        let (policy, support) = match persons {
            Some(persons) => (
                policy.of_persons(&persons.directory, &persons.lists)?,
                LeafSupport::Persons(persons.own_account),
            ),
            None => (policy, LeafSupport::Devices),
        };
        let binding = MlsIdentityBinding::create(identity)?;
        let owner_leaf =
            MlsLeafBinding::new(&binding, &owner_keys, support.person())?.extensions()?;
        let signer = PlatformMlsSigner::new(identity);
        let provider = storage.provider();
        let mut group = MlsGroup::builder()
            .with_group_id(openmls::prelude::GroupId::from_slice(
                config.group_id.as_bytes(),
            ))
            .ciphersuite(CIPHERSUITE)
            .with_wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
            .use_ratchet_tree_extension(true)
            .with_capabilities(leaf_capabilities(support))
            .with_leaf_node_extensions(owner_leaf)
            .map_err(|_| Error::Mls("set owner leaf binding"))?
            .with_group_context_extensions(policy_extensions(&policy)?)
            .max_past_epochs(MAX_PAST_EPOCHS)
            .sender_ratchet_configuration(sender_ratchet())
            .build(provider, &signer, binding.credential_with_key())
            .map_err(|_| signer.refused("create group"))?;

        if key_packages.is_empty() {
            verify_group_policy(&group, &policy)?;
            return Ok((
                Self {
                    group_id: config.group_id,
                    policy,
                    epoch: group.epoch().as_u64(),
                    pending: None,
                },
                Vec::new(),
                Vec::new(),
            ));
        }

        let bundle = group
            .commit_builder()
            .propose_adds(key_packages)
            .load_psks(provider.storage())
            .map_err(|_| Error::Mls("load pre-shared keys"))?
            .build(provider.rand(), provider.crypto(), &signer, |_| true)
            .map_err(|_| signer.refused("build initial member commit"))?
            .stage_commit(provider)
            .map_err(|_| Error::Mls("stage initial member commit"))?;
        let welcome = bundle
            .to_welcome_msg()
            .ok_or(Error::Mls("create initial Welcome"))?
            .tls_serialize_detached()
            .map_err(|_| Error::Serialization)?;
        let initial_commit = bundle
            .commit()
            .tls_serialize_detached()
            .map_err(|_| Error::Serialization)?;
        group
            .merge_pending_commit(provider)
            .map_err(|_| Error::Mls("merge initial member commit"))?;
        verify_group_policy(&group, &policy)?;

        Ok((
            Self {
                group_id: config.group_id,
                policy,
                epoch: group.epoch().as_u64(),
                pending: None,
            },
            initial_commit,
            welcome,
        ))
    }

    pub fn join_welcome<I: SecureIdentity>(
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
        welcome: &[u8],
    ) -> Result<Self, Error> {
        Self::join_welcome_from(identity, storage, welcome).map(|joined| joined.engine)
    }

    /// Joins from `welcome` and returns the member whose commit added this
    /// client, an admin, so the caller can refuse a join it should not keep, with
    /// where that member says this client starts to read the group's order. It replaces
    /// any state `storage` holds for the group, so the caller must also decide
    /// whether a group it already knows may be joined again.
    pub(crate) fn join_welcome_from<I: SecureIdentity>(
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
        welcome: &[u8],
    ) -> Result<JoinedGroup, Error> {
        if welcome.len() > MAX_MLS_OBJECT_BYTES {
            return Err(Error::ResourceLimit("MLS Welcome bytes"));
        }
        let message =
            MlsMessageIn::tls_deserialize_exact(welcome).map_err(|_| Error::MalformedBundle)?;
        let MlsMessageBodyIn::Welcome(welcome) = message.extract() else {
            return Err(Error::MalformedBundle);
        };
        require_ciphersuite(welcome.ciphersuite())?;
        let provider = storage.provider();
        let opened = StagedWelcome::build_from_welcome(provider, &group_config(), welcome)
            .map_err(|_| Error::Mls("open Welcome"))?;
        let group_info = opened.processed_welcome().unverified_group_info();
        let place = group_info
            .extensions()
            .unknown(ORDER_START_EXTENSION_TYPE_ID)
            .map(|start| ChainPlace::decode(&start.0))
            .transpose()?;
        let group_id = group_info.group_id();
        if let Some(former) =
            MlsGroup::load(provider.storage(), group_id).map_err(|_| Error::Serialization)?
        {
            delete_group(provider, former)?;
        }
        let staged = opened.build().map_err(|_| Error::Mls("stage Welcome"))?;
        let adder = MemberId::from_credential(
            staged
                .welcome_sender()
                .map_err(|_| Error::Mls("Welcome sender"))?
                .credential(),
        )?;
        let group = staged
            .into_group(storage.provider())
            .map_err(|_| Error::Mls("join Welcome"))?;
        let policy = group_policy(&group)?;
        let local_root = identity.ensure_public_key(crate::IdentityPurpose::Root)?;
        require_own_leaf(&group, local_root)?;
        if group.group_id().as_slice() != policy.group_id().as_bytes()
            || !policy.may_have_added(adder, local_root)
        {
            return Err(Error::InvalidSignature);
        }
        Ok(JoinedGroup {
            engine: Self {
                group_id: policy.group_id(),
                policy,
                epoch: group.epoch().as_u64(),
                pending: None,
            },
            adder,
            place,
        })
    }

    /// Stages one commit that adds every member in `materials`, with one
    /// Welcome for all of them. The policy refuses the whole batch if any
    /// member cannot be added. The Welcome tells them to read the group's order
    /// on from `place`, the last change this member has read.
    pub fn stage_add_members<I: SecureIdentity>(
        &mut self,
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
        materials: Vec<GroupJoinMaterial>,
        place: Option<ChainPlace>,
    ) -> Result<PendingMutation, Error> {
        let actor = identity.ensure_public_key(crate::IdentityPurpose::Root)?;
        let mut member_keys = Vec::with_capacity(materials.len());
        let mut key_packages = Vec::with_capacity(materials.len());
        for material in materials {
            key_packages.push(admit_member(&self.policy, actor, &material)?);
            member_keys.push(material.member_keys());
        }
        self.stage_commit(
            identity,
            storage,
            GroupAction::Add { actor, member_keys },
            key_packages,
            None,
            place,
        )
    }

    pub fn stage_candidate<I: SecureIdentity>(
        &mut self,
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
        action: GroupAction,
    ) -> Result<PendingMutation, Error> {
        match action {
            GroupAction::Add { .. }
            | GroupAction::AddPersons { .. }
            | GroupAction::SyncDevices { .. }
            | GroupAction::DropLostAdmins { .. } => {
                Err(Error::Mls("adding members requires join material"))
            }
            GroupAction::Leave { .. } => {
                Err(Error::Mls("leave requires a signed self-remove proposal"))
            }
            action => self.stage_commit(identity, storage, action, Vec::new(), None, None),
        }
    }

    /// `proposed` is a leaf whose removal is already in the proposal store.
    pub(super) fn stage_commit<I: SecureIdentity>(
        &mut self,
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
        action: GroupAction,
        key_packages: Vec<KeyPackage>,
        proposed: Option<SigningPublicKey>,
        place: Option<ChainPlace>,
    ) -> Result<PendingMutation, Error> {
        if self.pending.is_some() {
            return Err(Error::Mls("candidate already pending"));
        }
        let local_root = identity.ensure_public_key(crate::IdentityPurpose::Root)?;
        if action.committer() != local_root {
            return Err(Error::InvalidSignature);
        }
        let (candidate, event) = self.policy.apply(&action)?;
        let signer = PlatformMlsSigner::new(identity);
        let provider = storage.provider();
        let mut group = load_group(provider, self.group_id)?;
        let own_leave = take_own_leave(&mut group, provider)?;
        let removals = self
            .policy
            .members()
            .iter()
            .filter(|member| !candidate.members().contains(member) && Some(**member) != proposed)
            .map(|member| member_index(&group, *member))
            .collect::<Result<Vec<_>, _>>()?;
        let mut builder = group
            .commit_builder()
            .propose_group_context_extensions(policy_extensions(&candidate)?)
            .map_err(|_| Error::Mls("propose policy extension"))?
            .propose_adds(key_packages)
            .propose_removals(removals)
            .load_psks(provider.storage())
            .map_err(|_| Error::Mls("load pre-shared keys"))?;
        if let Some(place) = place {
            builder = builder
                .create_group_info_with_extensions([Extension::Unknown(
                    ORDER_START_EXTENSION_TYPE_ID,
                    UnknownExtension(place.encode()),
                )])
                .map_err(|_| Error::Mls("name the start of the group's order"))?;
        }
        let bundle = builder
            .build(provider.rand(), provider.crypto(), &signer, |_| true)
            .map_err(|_| signer.refused("build policy commit"))?
            .stage_commit(provider)
            .map_err(|_| Error::Mls("stage policy commit"))?;
        restore_own_leave(&mut group, provider, own_leave)?;
        let commit = bundle
            .commit()
            .tls_serialize_detached()
            .map_err(|_| Error::Serialization)?;
        let welcome = bundle
            .to_welcome_msg()
            .map(|message| message.tls_serialize_detached())
            .transpose()
            .map_err(|_| Error::Serialization)?;
        let pending = PendingMutation {
            commit,
            policy: candidate,
            event,
            welcome,
        };
        self.pending = Some(pending.clone());
        Ok(pending)
    }
}

/// What makes a group being created one of persons.
pub(crate) struct FoundingPersons {
    pub(crate) directory: String,
    pub(crate) own_account: Option<[u8; 32]>,
    /// One for each member with an account, this client's own included.
    pub(crate) lists: Vec<GroupList>,
}

/// Checks one member's join material the way a batch addition does: it is
/// bound to this group and to `requester`, who asked for it, its KeyPackage is valid, and the
/// member is not in the group yet.
pub(crate) fn admit_member(
    policy: &PigeonGroupPolicy,
    requester: SigningPublicKey,
    material: &GroupJoinMaterial,
) -> Result<KeyPackage, Error> {
    material.verify_for_requester(
        requester,
        policy.founder(),
        policy.group_id(),
        policy.coordination_id(),
    )?;
    if policy.members().contains(&material.member_identity()) {
        return Err(Error::GroupPolicy(crate::group::PolicyError::InvalidRoster));
    }
    material.key_package().validated_key_package()
}
