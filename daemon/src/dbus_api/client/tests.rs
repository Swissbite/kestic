// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn key_flow(code: KeyFlowCode) -> Result<(), KesticDbusError> {
    Err(KesticDbusError::KeyFlowFailed(code.as_str().to_owned()))
}

/// A successful reply means the shown kit opens the repository.
#[test]
fn kit_activation_success_is_active() {
    assert!(matches!(
        KitActivation::from_reply(Ok(())),
        KitActivation::Active
    ));
}

/// A verified missing key and every refusal before `key add` mean the shown kit is not active.
#[test]
fn kit_activation_refusals_are_not_active() {
    for code in [
        KeyFlowCode::NotAdded,
        KeyFlowCode::PasswordUnusable,
        KeyFlowCode::PasswordInUse,
        KeyFlowCode::StoredPasswordWrong,
        KeyFlowCode::RuntimeDirUnusable,
        KeyFlowCode::OldKitPending,
        KeyFlowCode::KitExists,
    ] {
        assert!(
            matches!(
                KitActivation::from_reply(key_flow(code)),
                KitActivation::NotActive(_)
            ),
            "{} is not active",
            code.as_str()
        );
    }
    for refusal in [
        KesticDbusError::NotFound("d".into()),
        KesticDbusError::SecretStoreLocked(String::new()),
        KesticDbusError::AlreadyRunning(String::new()),
        KesticDbusError::DestinationUnreachable(String::new()),
    ] {
        assert!(
            matches!(
                KitActivation::from_reply(Err(refusal)),
                KitActivation::NotActive(_)
            ),
            "a refusal is not active"
        );
    }
}

/// An undecided check, a failed proof, an unknown code and a lost reply leave the outcome open:
/// the kit may or may not be active, and the GUI never calls it inactive for certain.
#[test]
fn kit_activation_unknown_outcomes_are_possibly_not_active() {
    for code in [
        KeyFlowCode::Unverifiable,
        KeyFlowCode::ProofFailed,
        KeyFlowCode::DestinationChanged,
        KeyFlowCode::Failed,
    ] {
        assert!(
            matches!(
                KitActivation::from_reply(key_flow(code)),
                KitActivation::PossiblyNotActive(_)
            ),
            "{} is open",
            code.as_str()
        );
    }
    assert!(
        matches!(
            KitActivation::from_reply(Err(KesticDbusError::KeyFlowFailed("new_code".into()))),
            KitActivation::PossiblyNotActive(_)
        ),
        "an unknown code is open"
    );
    assert!(
        matches!(
            KitActivation::from_reply(Err(KesticDbusError::ZBus(zbus::Error::InputOutput(
                std::io::Error::other("connection closed").into()
            )))),
            KitActivation::PossiblyNotActive(_)
        ),
        "a lost reply is open"
    );
    assert!(
        matches!(
            KitActivation::from_reply(Err(KesticDbusError::Internal(String::new()))),
            KitActivation::PossiblyNotActive(_)
        ),
        "an internal error is open"
    );
    assert!(
        matches!(
            KitActivation::from_reply(Err(KesticDbusError::Conflict(String::new()))),
            KitActivation::PossiblyNotActive(_)
        ),
        "an error that is no refusal before `key add` is open"
    );
}
