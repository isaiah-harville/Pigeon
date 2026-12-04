// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::*;

fn malformed(kind: Kind, payload: Vec<u8>) -> bool {
    matches!(
        route(&item(kind, &ID, payload)),
        Err(Unroutable::Payload(_))
    )
}

#[test]
fn group_relay_kinds_need_a_32_byte_destination_and_a_payload() {
    for kind in [
        Kind::GroupMessage,
        Kind::GroupRelayRegistration,
        Kind::GroupRelayControl,
        Kind::GroupCoordinator,
        Kind::GroupWelcomeDrop,
    ] {
        assert_eq!(
            route(&item(kind, &[3; 16], vec![1])),
            Err(Unroutable::Destination {
                expected: 32,
                actual: 16
            }),
            "{kind:?}"
        );
        assert_eq!(
            route(&item(kind, &ID, Vec::new())),
            Err(Unroutable::EmptyPayload),
            "{kind:?}"
        );
    }
}

#[test]
fn local_only_does_not_change_a_group_route() {
    let mut message = item(Kind::GroupMessage, &ID, vec![8; 10]);
    message.local_only = true;
    assert_eq!(
        route(&message),
        Ok(Action::GroupAppend {
            coordination_id: ID,
            ciphertext: vec![8; 10],
        })
    );
}

#[test]
fn a_registration_carries_its_relay_url() {
    assert_eq!(
        route(&item(
            Kind::GroupRelayRegistration,
            &ID,
            registration().encode_to_vec()
        )),
        Ok(Action::GroupRegistration {
            relay_url: RELAY.into(),
            registration: registration(),
        })
    );
}

#[test]
fn malformed_registrations_are_unroutable() {
    let kind = Kind::GroupRelayRegistration;
    let cases: [fn(&mut proto::GroupRelayRegistration); 7] = [
        |r| r.version = 3,
        |r| r.coordination_id = vec![4; 32],
        |r| r.signature.truncate(10),
        |r| r.permanent_controller_public_key = vec![1; 32],
        |r| r.capabilities.clear(),
        |r| r.capabilities[0].capability_id = vec![1; 31],
        |r| r.capabilities[0].public_key = vec![1; 32],
    ];
    for (index, case) in cases.iter().enumerate() {
        let mut value = registration();
        case(&mut value);
        assert!(malformed(kind, value.encode_to_vec()), "case {index}");
    }
    assert!(malformed(kind, vec![0xFF; 4]));
}

#[test]
fn a_control_may_carry_no_capabilities() {
    assert_eq!(
        route(&item(
            Kind::GroupRelayControl,
            &ID,
            control().encode_to_vec()
        )),
        Ok(Action::GroupControl(control()))
    );
}

#[test]
fn malformed_controls_are_unroutable() {
    let kind = Kind::GroupRelayControl;
    let cases: [fn(&mut proto::GroupRelayControl); 4] = [
        |c| c.version = 1,
        |c| c.coordination_id = vec![4; 32],
        |c| c.permanent_controller_public_key.clear(),
        |c| {
            let mut bad = capability();
            bad.capability_id.clear();
            c.capabilities = vec![bad];
        },
    ];
    for (index, case) in cases.iter().enumerate() {
        let mut value = control();
        case(&mut value);
        assert!(malformed(kind, value.encode_to_vec()), "case {index}");
    }
}

#[test]
fn a_coordinator_item_that_reads_as_an_epoch_fetch_is_a_fetch() {
    assert_eq!(
        route(&item(
            Kind::GroupCoordinator,
            &ID,
            epoch_fetch().encode_to_vec()
        )),
        Ok(Action::CoordinatorFetch {
            coordination_id: ID,
            group_id: [5; 32],
            from_epoch: 3,
            through_epoch: 6,
        })
    );
}

#[test]
fn any_other_coordinator_item_is_a_submission() {
    assert_eq!(
        route(&item(
            Kind::GroupCoordinator,
            &ID,
            submission().encode_to_vec()
        )),
        Ok(Action::CoordinatorSubmit {
            coordination_id: ID,
            claimed_base_epoch: 8,
            candidate: vec![0xC0; 12],
        })
    );
}

#[test]
fn an_invalid_epoch_fetch_falls_through_to_the_submission_checks() {
    let cases: [fn(&mut proto::GroupEpochFetch); 3] = [
        |f| f.from_epoch = f.through_epoch + 1,
        |f| f.group_id = vec![5; 31],
        |f| f.version = 1,
    ];
    for (index, case) in cases.iter().enumerate() {
        let mut fetch = epoch_fetch();
        case(&mut fetch);
        assert!(
            malformed(Kind::GroupCoordinator, fetch.encode_to_vec()),
            "case {index}"
        );
    }
}

#[test]
fn malformed_submissions_are_unroutable() {
    let mut old = submission();
    old.version = 1;
    assert!(malformed(Kind::GroupCoordinator, old.encode_to_vec()));
    let mut empty = submission();
    empty.candidate.clear();
    assert!(malformed(Kind::GroupCoordinator, empty.encode_to_vec()));
}

#[test]
fn a_welcome_drop_is_deposited_for_its_readers() {
    assert_eq!(
        route(&item(
            Kind::GroupWelcomeDrop,
            &ID,
            welcome_drop().encode_to_vec()
        )),
        Ok(Action::WelcomeDeposit {
            coordination_id: ID,
            locator: [6; 32],
            welcome: vec![0xEE; 40],
            readers: 3,
        })
    );
    let mut full = welcome_drop();
    full.readers = pigeon_core::MAX_GROUP_MEMBERS as u32;
    assert!(route(&item(Kind::GroupWelcomeDrop, &ID, full.encode_to_vec())).is_ok());
}

#[test]
fn malformed_welcome_drops_are_unroutable() {
    let cases: [fn(&mut proto::GroupWelcomeDrop); 5] = [
        |d| d.version = 2,
        |d| d.locator = vec![6; 31],
        |d| d.welcome.clear(),
        |d| d.readers = 0,
        |d| d.readers = pigeon_core::MAX_GROUP_MEMBERS as u32 + 1,
    ];
    for (index, case) in cases.iter().enumerate() {
        let mut drop = welcome_drop();
        case(&mut drop);
        assert!(
            malformed(Kind::GroupWelcomeDrop, drop.encode_to_vec()),
            "case {index}"
        );
    }
}
