// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-01 12:00:00 UTC);

#[derive(Debug, Clone, PartialEq, Eq)]
enum TestOffer {
    New(&'static str),
    Replacement(&'static str),
}

fn accept_new(offer: &TestOffer) -> Option<&'static str> {
    match offer {
        TestOffer::New(host) => Some(host),
        TestOffer::Replacement(_) => None,
    }
}

fn accept_replacement(offer: &TestOffer) -> Option<&'static str> {
    match offer {
        TestOffer::Replacement(host) => Some(host),
        TestOffer::New(_) => None,
    }
}

#[test]
fn host_key_offers_are_isolated_per_instance() {
    let mut offers_a = OfferMap::default();
    let mut offers_b = OfferMap::default();

    let id_a = offers_a
        .insert_with(TestOffer::New("a.example"), START, RunId::generate)
        .expect("offer A");
    let id_b = offers_b
        .insert_with(TestOffer::New("b.example"), START, RunId::generate)
        .expect("offer B");

    assert_eq!(
        offers_a.lookup(&id_a, START, accept_new).ok(),
        Some("a.example")
    );
    assert!(matches!(
        offers_b.lookup(&id_a, START, accept_new),
        Err(KesticServiceErr::NotFound(_))
    ));

    offers_a.remove(&id_a);
    assert!(matches!(
        offers_a.lookup(&id_a, START, accept_new),
        Err(KesticServiceErr::NotFound(_))
    ));
    assert_eq!(
        offers_b.lookup(&id_b, START, accept_new).ok(),
        Some("b.example")
    );
}

#[test]
fn host_key_offers_enforce_ttl_single_use_and_variant_separation() {
    let mut offers = OfferMap::default();

    let new_id = offers
        .insert_with(TestOffer::New("new.example"), START, RunId::generate)
        .expect("new offer");
    let repl_id = offers
        .insert_with(
            TestOffer::Replacement("repl.example"),
            START,
            RunId::generate,
        )
        .expect("replacement offer");

    // New vs Replacement separation.
    assert!(matches!(
        offers.lookup(&new_id, START, accept_replacement),
        Err(KesticServiceErr::NotFound(_))
    ));
    assert!(matches!(
        offers.lookup(&repl_id, START, accept_new),
        Err(KesticServiceErr::NotFound(_))
    ));

    // TTL: alive at 599s, expired at 600s.
    let before_expiry = START + time::Duration::seconds(599);
    assert_eq!(
        offers.lookup(&new_id, before_expiry, accept_new).ok(),
        Some("new.example")
    );
    let at_expiry = START + OFFER_LIFETIME;
    assert!(matches!(
        offers.lookup(&new_id, at_expiry, accept_new),
        Err(KesticServiceErr::NotFound(_))
    ));
    assert!(matches!(
        offers.lookup(&repl_id, at_expiry, accept_replacement),
        Err(KesticServiceErr::NotFound(_))
    ));

    // Single-use removal.
    let fresh = offers
        .insert_with(TestOffer::New("once.example"), START, RunId::generate)
        .expect("fresh offer");
    offers.remove(&fresh);
    assert!(matches!(
        offers.lookup(&fresh, START, accept_new),
        Err(KesticServiceErr::NotFound(_))
    ));
}

#[test]
fn failed_offer_id_generation_returns_error_without_inserting_offer() {
    let mut offers: OfferMap<TestOffer> = OfferMap::default();
    let fail = || Err(ModelError::Entropy("no entropy".to_string()));

    let err_new = offers
        .insert_with(TestOffer::New("new.example"), START, fail)
        .expect_err("must fail when ID generation fails");
    assert!(matches!(err_new, ModelError::Entropy(_)));

    let err_repl = offers
        .insert_with(TestOffer::Replacement("repl.example"), START, fail)
        .expect_err("must fail when replacement ID generation fails");
    assert!(matches!(err_repl, ModelError::Entropy(_)));

    assert!(offers.offers.is_empty());
    assert!(matches!(
        offers.lookup("", START, accept_new),
        Err(KesticServiceErr::NotFound(_))
    ));
}

#[test]
fn two_daemon_cores_have_isolated_host_key_offers() {
    use crate::service::state::DaemonRunConfig;
    use kestic_core::clock::FakeClock;
    use kestic_core::secrets::InMemorySecretStore;

    let make_core = |name: &str| {
        let dir = tempfile::tempdir().expect("tempdir");
        let cfg = DaemonRunConfig {
            bus_name: kestic_test_support::bus::test_bus_name("Test.", name),
            config_path: Some(dir.path().join("config.toml")),
            state_dir: Some(dir.path().join("state")),
            clock: Arc::new(FakeClock::new(START)),
            secret_store: Some(Arc::new(InMemorySecretStore::new())),
            enable_system_monitors: false,
            enable_scheduler: false,
            enable_binary_watch: false,
            program_search_path: Some(std::ffi::OsString::new()),
            ..DaemonRunConfig::default()
        };
        let core = Arc::new(Mutex::new(DaemonCore::new(&cfg).expect("DaemonCore::new")));
        (dir, core)
    };

    let (_dir_a, core_a) = make_core("HostKeysA");
    let (_dir_b, core_b) = make_core("HostKeysB");

    let offers_a = Arc::clone(&core_a.lock_unpoisoned().host_key_offers);
    let offers_b = Arc::clone(&core_b.lock_unpoisoned().host_key_offers);
    assert!(
        !Arc::ptr_eq(&offers_a, &offers_b),
        "each DaemonCore must own its own HostKeyOffers"
    );

    let id_new = offers_a
        .lock_unpoisoned()
        .inner
        .insert_with(Offered::TestNew, START, RunId::generate)
        .expect("insert new offer in core_a");
    let id_repl = offers_a
        .lock_unpoisoned()
        .inner
        .insert_with(Offered::TestReplacement, START, RunId::generate)
        .expect("insert replacement offer in core_a");

    assert!(
        take_offer(&core_a, &id_new, |o| matches!(o, Offered::TestNew)
            .then_some(()))
        .is_ok(),
        "core_a must retain its new host key offer"
    );
    assert!(
        take_offer(&core_a, &id_repl, |o| {
            matches!(o, Offered::TestReplacement).then_some(())
        })
        .is_ok(),
        "core_a must retain its replacement host key offer"
    );
    assert!(
        matches!(
            take_offer(&core_b, &id_new, |o| matches!(o, Offered::TestNew)
                .then_some(())),
            Err(KesticServiceErr::NotFound(_))
        ),
        "core_b must not see core_a's new host key offer"
    );
    assert!(
        matches!(
            take_offer(&core_b, &id_repl, |o| {
                matches!(o, Offered::TestReplacement).then_some(())
            }),
            Err(KesticServiceErr::NotFound(_))
        ),
        "core_b must not see core_a's replacement host key offer"
    );
    assert!(
        matches!(
            trust_host_key_unlocked(&core_b, &id_new),
            Err(KesticServiceErr::NotFound(_))
        ),
        "trust_host_key_unlocked on core_b must reject core_a's offer"
    );
    assert!(
        matches!(
            replace_host_key_unlocked(&core_b, &id_repl),
            Err(KesticServiceErr::NotFound(_))
        ),
        "replace_host_key_unlocked on core_b must reject core_a's offer"
    );
}
