// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use time::macros::datetime;

#[derive(Debug, Clone, PartialEq)]
struct Entry(String);

impl ListEntry for Entry {
    fn path(&self) -> &str {
        &self.0
    }
}

struct Held(u64);

impl HeldResult for Held {
    fn held_bytes(&self) -> u64 {
        self.0
    }
}

fn list(paths: &[&str]) -> QueryList<Entry> {
    let mut b = ListBuilder::new(u64::MAX);
    for p in paths {
        b.push(Entry((*p).to_string()));
    }
    b.finish()
}

#[test]
fn page_request_defaults_and_limits() {
    assert_eq!(
        PageRequest::parse("").expect("empty"),
        PageRequest::default()
    );
    assert_eq!(PageRequest::default().limit, 200);
    assert_eq!(
        PageRequest::parse(r#"{"limit":0}"#),
        Err(PageRequestError::Limit(0))
    );
    assert_eq!(
        PageRequest::parse(r#"{"limit":1001}"#),
        Err(PageRequestError::Limit(1001))
    );
    let p = PageRequest::parse(r#"{"offset":5,"filter":{"text":"a"}}"#).expect("page");
    assert_eq!(p.offset, 5);
    assert_eq!(p.limit, 200);
    assert_eq!(p.filter.text, "a");
}

#[test]
fn list_is_sorted_by_path_and_paged() {
    let mut l = list(&["/c", "/a", "/b"]);
    let page = l.page(&PageRequest {
        offset: 1,
        limit: 1,
        filter: PageFilter::default(),
    });
    assert_eq!(page.items, vec![Entry("/b".into())]);
    assert_eq!(page.total, 3);
    assert_eq!(page.matched, 3);
}

#[test]
fn filter_ignores_case_and_keeps_total() {
    let mut l = list(&["/x/Report", "/x/report.txt", "/x/other"]);
    let page = l.page(&PageRequest {
        filter: PageFilter {
            text: "REPORT".into(),
            kinds: Vec::new(),
        },
        ..PageRequest::default()
    });
    assert_eq!(page.matched, 2);
    assert_eq!(page.total, 3);
    assert_eq!(page.items.len(), 2);
}

#[test]
fn retained_finished_query_expires_ten_minutes_after_last_fetch() {
    let t0 = datetime!(2026-11-15 12:00 UTC);
    let mut store = QueryStore::new(QueryLimits::default());
    store.register("q".into(), CancelHandle::new(), t0);
    store.finish("q", QueryOutcome::Done(Held(1)), t0);
    assert!(store.fetch("q", t0 + Duration::minutes(9)).is_some());
    assert!(store.fetch("q", t0 + Duration::minutes(18)).is_some());
    assert!(store.fetch("q", t0 + Duration::minutes(29)).is_none());
}
