//! Server integration tests at the API (docs/sync-protocol.md, section 12,
//! "Server integration tests on PostgreSQL and SQLite"): the refresh retry
//! and reuse rules, the push acceptance order, `seq` under concurrent
//! pushes, cursors with class filters, `410` for purged and ahead cursors
//! and two concurrent recovery key reissues. Opaque test envelopes (headers
//! the server checks, ciphertext it never reads) and the client's own HTTP
//! layer; on PostgreSQL with `SHELLPP_TEST_POSTGRES=docker`.

mod support;

use std::sync::Arc;

use shellpp_core::sync::{HttpApi, HttpError, TrustMode};
use shellpp_server::config::Cidr;
use shellpp_server::ratelimit::RateLimits;
use shellpp_sync_api::api::{self as wire, B64, ItemStatus};
use shellpp_sync_api::envelope::EnvelopeHeader;
use support::*;
use uuid::Uuid;

fn api(server: &Server) -> HttpApi {
    HttpApi::new(&server.origin, TrustMode::System, "0.7.0").expect("api")
}

fn key(byte: u8) -> B64 {
    B64(vec![byte; 32])
}

struct Account {
    vault_id: Uuid,
    tokens: wire::Tokens,
}

fn register(api: &HttpApi, auth: u8) -> Account {
    let vault_id = Uuid::now_v7();
    let device_id = Uuid::now_v7();
    let response = api
        .register(&wire::RegisterRequest {
            email: email(),
            registration_code: None,
            kdf: wire::Kdf::desktop(),
            kdf_salt: B64(vec![1; 16]),
            auth_key: key(auth),
            recovery_auth_key: key(auth.wrapping_add(1)),
            personal_vault: wire::PersonalVaultRegistration {
                vault_id,
                epoch: 1,
                kek_wrap: B64(vec![4; 73]),
                recovery_wrap: B64(vec![5; 73]),
                epoch_chain: Vec::new(),
            },
            x25519_public_key: B64(vec![6; 32]),
            ssh_id_public_key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIK0 shellpp:x".into(),
            device_id,
        })
        .expect("registered");
    Account {
        vault_id,
        tokens: response.tokens,
    }
}

/// An opaque envelope of the given header (344 bytes: the smallest).
fn envelope(vault_id: Uuid, record_id: Uuid, class: u8, revision: u64, epoch: u32) -> B64 {
    let header = EnvelopeHeader {
        class,
        tombstone: false,
        vault_id: *vault_id.as_bytes(),
        record_id: *record_id.as_bytes(),
        revision,
        key_epoch: epoch,
    };
    let mut bytes = header.encode().to_vec();
    bytes.extend_from_slice(&[7u8; 24 + 256 + 16]);
    B64(bytes)
}

fn write(base: u64, envelope: B64) -> wire::RecordWrite {
    wire::RecordWrite {
        base_revision: base,
        envelope,
    }
}

fn status_of(error: &HttpError) -> (u16, String) {
    (error.status().unwrap_or(0), error.code())
}

#[test]
fn refresh_rotates_retries_once_and_reuse_revokes_the_family() {
    let server = Server::start();
    let api = api(&server);
    let account = register(&api, 2);
    let first = account.tokens.refresh_token.0.clone();
    let second = api.refresh(&first).expect("rotated");
    // The previous token once more within 60 s (a lost answer): accepted,
    // and it answers with a successor again.
    let retried = api.refresh(&first).expect("one retry within 60 s");
    // A third use of the same token is reuse: the family is revoked.
    let reused = api.refresh(&first).unwrap_err();
    assert_eq!(status_of(&reused), (401, "refresh_token_reused".into()));
    for token in [&second.refresh_token.0, &retried.refresh_token.0] {
        let error = api.refresh(token).unwrap_err();
        assert_eq!(error.status(), Some(401), "the whole family is revoked");
    }
    // Its access tokens too.
    assert!(api.account(&second.access_token.0).is_err());
}

#[test]
fn push_acceptance_order_and_a_record_id_of_another_vault() {
    let server = Server::start();
    let api = api(&server);
    let a = register(&api, 2);
    let b = register(&api, 9);
    let token = a.tokens.access_token.0.clone();
    let record = Uuid::now_v7();
    // B stores the record id first.
    let ok = api
        .push(
            &b.tokens.access_token.0,
            b.vault_id,
            vec![write(0, envelope(b.vault_id, record, 2, 1, 1))],
        )
        .expect("push");
    assert_eq!(ok.results[0].status, ItemStatus::Ok);
    let results = api
        .push(
            &token,
            a.vault_id,
            vec![
                // Another vault's id in the header: invalid envelope.
                write(0, envelope(b.vault_id, Uuid::now_v7(), 2, 1, 1)),
                // An epoch the vault does not have: stale.
                write(0, envelope(a.vault_id, Uuid::now_v7(), 2, 1, 2)),
                // A record id that belongs to another vault: invalid.
                write(0, envelope(a.vault_id, record, 2, 1, 1)),
                // A wrong base revision: conflict with `current: null`.
                write(3, envelope(a.vault_id, Uuid::now_v7(), 2, 4, 1)),
                // A good one.
                write(0, envelope(a.vault_id, Uuid::now_v7(), 2, 1, 1)),
            ],
        )
        .expect("push")
        .results;
    let statuses: Vec<ItemStatus> = results.iter().map(|r| r.status).collect();
    assert_eq!(
        statuses,
        vec![
            ItemStatus::InvalidEnvelope,
            ItemStatus::StaleKeyEpoch,
            ItemStatus::InvalidEnvelope,
            ItemStatus::Conflict,
            ItemStatus::Ok,
        ]
    );
    assert_eq!(results[3].current, Some(None), "absent on the server: null");
}

#[test]
fn shrinking_a_record_frees_bytes_for_the_rest_of_the_push() {
    let server = Server::start();
    let api = api(&server);
    let account = register(&api, 2);
    let token = &account.tokens.access_token.0;
    let vault = account.vault_id;
    let email = api.account(token).unwrap().email;
    let id = Uuid::now_v7();
    let mut large = envelope(vault, id, 2, 1, 1);
    large.0.resize(856, 7);
    shellpp_server::admin::user_quota(&server.db, &email, None, Some(856)).unwrap();

    // Fill the quota, shrink to 344 bytes, then try two more 344-byte
    // records. Only the first fits, all in the same transaction.
    let push = api
        .push(
            token,
            vault,
            vec![
                write(0, large),
                write(1, envelope(vault, id, 2, 2, 1)),
                write(0, envelope(vault, Uuid::now_v7(), 2, 1, 1)),
                write(0, envelope(vault, Uuid::now_v7(), 2, 1, 1)),
            ],
        )
        .unwrap();
    let statuses: Vec<_> = push.results.iter().map(|item| item.status).collect();
    assert_eq!(
        statuses,
        [
            ItemStatus::Ok,
            ItemStatus::Ok,
            ItemStatus::Ok,
            ItemStatus::QuotaExceeded
        ]
    );
    let quota = api.account(token).unwrap().quota.unwrap();
    assert_eq!((quota.records, quota.bytes), (2, 688));
}

#[test]
fn seq_is_monotonic_under_concurrent_pushes() {
    let server = Server::start();
    let shared = Arc::new(api(&server));
    let account = register(&shared, 2);
    let token = account.tokens.access_token.0.clone();
    let vault = account.vault_id;
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let api = shared.clone();
            let token = token.clone();
            std::thread::spawn(move || {
                let items = (0..20)
                    .map(|_| write(0, envelope(vault, Uuid::now_v7(), 2, 1, 1)))
                    .collect();
                api.push(&token, vault, items).expect("push")
            })
        })
        .collect();
    let mut seqs: Vec<u64> = handles
        .into_iter()
        .flat_map(|handle| handle.join().expect("thread").results)
        .map(|result| result.seq.expect("seq"))
        .collect();
    let count = seqs.len();
    seqs.sort_unstable();
    seqs.dedup();
    assert_eq!(seqs.len(), count, "every seq is unique");
    // Pulled in pages, the order is strictly increasing.
    let mut cursor = 0;
    let mut last = 0;
    let mut seen = 0;
    loop {
        let page = shared
            .pull(&token, vault, cursor, Some(17), None)
            .expect("pull");
        for record in &page.records {
            assert!(record.seq > last, "increasing");
            last = record.seq;
            seen += 1;
        }
        cursor = page.next_cursor;
        if !page.has_more {
            break;
        }
    }
    assert_eq!(seen, count);
}

#[test]
fn pull_pages_large_envelopes_at_the_byte_limit() {
    use wire::limits::{MAX_ENVELOPE_BYTES, MAX_PULL_BYTES, MAX_PULL_LIMIT};

    let server = Server::start();
    let api = api(&server);
    let account = register(&api, 2);
    let token = &account.tokens.access_token.0;
    let vault = account.vault_id;
    let first_page_len = (MAX_PULL_BYTES / MAX_ENVELOPE_BYTES) as usize;
    let items = (0..first_page_len + 2)
        .map(|_| {
            let mut bytes = envelope(vault, Uuid::now_v7(), 2, 1, 1);
            bytes.0.resize(MAX_ENVELOPE_BYTES as usize, 7);
            write(0, bytes)
        })
        .collect();
    let push = api.push(token, vault, items).expect("push large envelopes");
    assert!(
        push.results
            .iter()
            .all(|item| item.status == ItemStatus::Ok)
    );

    let first = api
        .pull(token, vault, 0, Some(MAX_PULL_LIMIT), None)
        .unwrap();
    assert_eq!(first.records.len(), first_page_len);
    assert!(first.has_more);
    assert_eq!(first.next_cursor, first.records.last().unwrap().seq);

    let last = api
        .pull(token, vault, first.next_cursor, Some(MAX_PULL_LIMIT), None)
        .unwrap();
    assert_eq!(last.records.len(), 2);
    assert!(last.records[0].seq > first.next_cursor);
    assert_eq!(last.next_cursor, last.records.last().unwrap().seq);
    assert!(!last.has_more);
}

#[test]
fn cursors_with_class_filters_and_410_purged_or_ahead() {
    let server = Server::with(Options {
        tombstone_retention_days: 0,
        ..Options::default()
    });
    let api = api(&server);
    let account = register(&api, 2);
    let token = account.tokens.access_token.0.clone();
    let vault = account.vault_id;
    let items = vec![
        write(0, envelope(vault, Uuid::now_v7(), 2, 1, 1)),
        write(0, envelope(vault, Uuid::now_v7(), 3, 1, 1)),
        write(0, envelope(vault, Uuid::now_v7(), 2, 1, 1)),
    ];
    api.push(&token, vault, items).expect("push");
    // Only class 3: one record, and the cursor still moves past the others.
    let page = api.pull(&token, vault, 0, None, Some(&[3])).expect("pull");
    assert_eq!(page.records.len(), 1);
    assert_eq!(
        page.next_cursor, 3,
        "the cursor covers the filtered records"
    );
    // Ahead of the server: 410 ahead.
    let ahead = api.pull(&token, vault, 99, None, None).unwrap_err();
    match &ahead {
        HttpError::Api {
            status: 410,
            details,
            ..
        } => {
            assert_eq!(
                details.get("reason").and_then(|v| v.as_str()),
                Some("ahead")
            );
        }
        other => panic!("expected 410 ahead, got {other:?}"),
    }
    // A tombstone purged at once (retention 0): a cursor below it is purged.
    let id = Uuid::now_v7();
    api.push(&token, vault, vec![write(0, envelope(vault, id, 2, 1, 1))])
        .expect("push");
    let header = EnvelopeHeader {
        class: 2,
        tombstone: true,
        vault_id: *vault.as_bytes(),
        record_id: *id.as_bytes(),
        revision: 2,
        key_epoch: 1,
    };
    let mut bytes = header.encode().to_vec();
    bytes.extend_from_slice(&[7u8; 24 + 256 + 16]);
    api.push(&token, vault, vec![write(1, B64(bytes))])
        .expect("tombstone");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    shellpp_server::admin::purge(&server.db, 0).expect("purge");
    let purged = api.pull(&token, vault, 1, None, None).unwrap_err();
    match &purged {
        HttpError::Api {
            status: 410,
            details,
            ..
        } => {
            assert_eq!(
                details.get("reason").and_then(|v| v.as_str()),
                Some("purged")
            );
        }
        other => panic!("expected 410 purged, got {other:?}"),
    }
}

#[test]
fn two_concurrent_recovery_key_reissues_commit_exactly_one() {
    let server = Server::start();
    let shared = Arc::new(api(&server));
    let account = register(&shared, 2);
    let token = account.tokens.access_token.0.clone();
    let vault = account.vault_id;
    let recovery_record = Uuid::now_v7();
    shared
        .push(
            &token,
            vault,
            vec![write(0, envelope(vault, recovery_record, 1, 1, 1))],
        )
        .expect("the recovery_key record");
    let handles: Vec<_> = (0..2u8)
        .map(|i| {
            let api = shared.clone();
            let token = token.clone();
            std::thread::spawn(move || {
                api.recovery_key_reissue(
                    &token,
                    &wire::RecoveryKeyReissueRequest {
                        current_auth_key: key(2),
                        recovery_auth_key: key(40 + i),
                        kek_wrap: B64(vec![8; 73]),
                        rotation: wire::Rotation {
                            epoch: 2,
                            prev_key_wrap: B64(vec![9; 73]),
                            recovery_wrap: B64(vec![10; 73]),
                        },
                        record: write(1, envelope(vault, recovery_record, 1, 2, 2)),
                    },
                )
            })
        })
        .collect();
    let results: Vec<_> = handles
        .into_iter()
        .map(|h| h.join().expect("thread"))
        .collect();
    let ok = results.iter().filter(|r| r.is_ok()).count();
    assert_eq!(ok, 1, "exactly one reissue commits: {results:?}");
}

/// `POST /v1/account/credentials` (section 5.9) with the material of an
/// account made by [`register`] and a `recovery_key` record of revision 1.
fn credentials(vault: Uuid, record: Uuid, i: u8) -> wire::CredentialsChangeRequest {
    wire::CredentialsChangeRequest {
        current_auth_key: key(2),
        kdf: wire::Kdf::desktop(),
        kdf_salt: B64(vec![20 + i; 16]),
        auth_key: key(30 + i),
        kek_wrap: B64(vec![8; 73]),
        recovery_auth_key: key(40 + i),
        rotation: wire::Rotation {
            epoch: 2,
            prev_key_wrap: B64(vec![9; 73]),
            recovery_wrap: B64(vec![10; 73]),
        },
        record: write(1, envelope(vault, record, 1, 2, 2)),
    }
}

/// Every refusal of the combined request changes nothing: the old auth key
/// still signs in, the old recovery key still passes `recover/begin`, the
/// epoch stays; then the valid request replaces both at once.
#[test]
fn credentials_change_refusals_change_nothing() {
    let server = Server::start();
    let api = api(&server);
    let email = email();
    let device_id = Uuid::now_v7();
    let vault = Uuid::now_v7();
    let account = api
        .register(&wire::RegisterRequest {
            email: email.clone(),
            registration_code: None,
            kdf: wire::Kdf::desktop(),
            kdf_salt: B64(vec![1; 16]),
            auth_key: key(2),
            recovery_auth_key: key(3),
            personal_vault: wire::PersonalVaultRegistration {
                vault_id: vault,
                epoch: 1,
                kek_wrap: B64(vec![4; 73]),
                recovery_wrap: B64(vec![5; 73]),
                epoch_chain: Vec::new(),
            },
            x25519_public_key: B64(vec![6; 32]),
            ssh_id_public_key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIK0 shellpp:x".into(),
            device_id,
        })
        .expect("registered");
    let token = account.tokens.access_token.0.clone();
    let record = Uuid::now_v7();
    api.push(
        &token,
        vault,
        vec![write(0, envelope(vault, record, 1, 1, 1))],
    )
    .expect("the recovery_key record");
    let login = |auth: u8| {
        api.login(&wire::LoginRequest {
            email: email.clone(),
            auth_key: key(auth),
            device_id,
        })
    };
    let begin = |recovery: u8| {
        api.recover_begin(&wire::RecoverBeginRequest {
            email: email.clone(),
            recovery_auth_key: key(recovery),
            device_id,
        })
    };
    let unchanged = || {
        let vaults = api.vaults(&token).expect("vaults");
        assert_eq!(vaults.vaults[0].current_epoch, 1, "no rotation");
        begin(3).expect("the old recovery key still passes");
    };

    let mut wrong_password = credentials(vault, record, 0);
    wrong_password.current_auth_key = key(99);
    let mut weak = credentials(vault, record, 0);
    weak.kdf.m_kib = 1024;
    let mut short_wrap = credentials(vault, record, 0);
    short_wrap.rotation.recovery_wrap = B64(vec![10; 72]);
    let mut epoch = credentials(vault, record, 0);
    epoch.rotation.epoch = 3;
    epoch.record = write(1, envelope(vault, record, 1, 2, 3));
    let mut stale = credentials(vault, record, 0);
    stale.record = write(0, envelope(vault, record, 1, 2, 2));
    let mut other_epoch_record = credentials(vault, record, 0);
    other_epoch_record.record = write(1, envelope(vault, record, 1, 2, 1));
    for (request, expected) in [
        (wrong_password, (401, "invalid_credentials")),
        (weak, (400, "weak_kdf_params")),
        (short_wrap, (400, "bad_request")),
        (epoch, (409, "epoch_conflict")),
        (stale, (409, "revision_conflict")),
        (other_epoch_record, (400, "invalid_envelope")),
    ] {
        let error = api.credentials_change(&token, &request).unwrap_err();
        assert_eq!(status_of(&error), (expected.0, expected.1.to_owned()));
        unchanged();
    }
    // The refusals did not sign this device out.
    api.account(&token).expect("the token still works");

    let done = api
        .credentials_change(&token, &credentials(vault, record, 0))
        .expect("the combined change");
    assert_eq!(status_of(&login(2).unwrap_err()).0, 401, "old password");
    login(30).expect("the new auth key signs in");
    assert_eq!(status_of(&begin(3).unwrap_err()).0, 401, "old recovery key");
    begin(40).expect("the new recovery key passes");
    assert!(api.account(&token).is_err(), "every old token is revoked");
    let vaults = api
        .vaults(&done.tokens.access_token.0)
        .expect("the caller's new tokens");
    assert_eq!(vaults.vaults[0].current_epoch, 2);
}

/// Two combined changes at once with the same token: exactly one commits
/// (the other meets the revoked token or the new epoch, section 5.3, step 7).
#[test]
fn two_concurrent_credentials_changes_commit_exactly_one() {
    let server = Server::start();
    let shared = Arc::new(api(&server));
    let account = register(&shared, 2);
    let token = account.tokens.access_token.0.clone();
    let vault = account.vault_id;
    let record = Uuid::now_v7();
    shared
        .push(
            &token,
            vault,
            vec![write(0, envelope(vault, record, 1, 1, 1))],
        )
        .expect("the recovery_key record");
    let handles: Vec<_> = (0..2u8)
        .map(|i| {
            let api = shared.clone();
            let token = token.clone();
            std::thread::spawn(move || {
                api.credentials_change(&token, &credentials(vault, record, i))
            })
        })
        .collect();
    let results: Vec<_> = handles
        .into_iter()
        .map(|h| h.join().expect("thread"))
        .collect();
    let ok = results.iter().filter(|r| r.is_ok()).count();
    assert_eq!(ok, 1, "exactly one change commits: {results:?}");
    for result in &results {
        if let Err(error) = result {
            let status = error.status().unwrap_or(0);
            assert!(status == 401 || status == 409, "SP 5.3, step 7: {status}");
        }
    }
}

/// Behind a trusted proxy, the auth rate limit is keyed by the client of
/// `X-Forwarded-For`, also when the proxy writes it with a port
/// (`ip:port`, `[ipv6]:port`); a spoofed element on its left changes
/// nothing (docs/sync-protocol.md, section 10.1).
#[test]
fn the_rate_limit_keys_on_the_forwarded_client_with_a_port() {
    let server = Server::with(Options {
        trusted_proxies: vec![Cidr::parse("127.0.0.1").expect("cidr")],
        rate_limits: RateLimits {
            auth_per_minute: 1,
            auth_burst: 2,
            ..RateLimits::generous()
        },
        ..Options::default()
    });
    let prelogin = |forwarded: &str| {
        raw_http(
            &server,
            "POST",
            "/v1/auth/prelogin",
            &[
                ("content-type", "application/json"),
                ("x-forwarded-for", forwarded),
            ],
            br#"{"email": "someone@example.com"}"#,
        )
    };
    assert_eq!(prelogin("192.0.2.1:4711").status, 200);
    assert_eq!(prelogin("192.0.2.1:4712").status, 200);
    let limited = prelogin("192.0.2.1:4713");
    assert_eq!(
        (limited.status, limited.code()),
        (429, Some("rate_limited"))
    );
    // The client's own address on the left is not where the limit looks.
    assert_eq!(prelogin("198.51.100.7, 192.0.2.1:4714").status, 429);
    // Another client has a bucket of its own.
    assert_eq!(prelogin("[2001:db8::1]:4711").status, 200);
    assert_eq!(prelogin("[2001:db8::1]:4712").status, 200);
    assert_eq!(prelogin("[2001:db8::1]:4713").status, 429);
    assert_eq!(prelogin("192.0.2.2").status, 200);
}

/// A malformed path parameter, query string or JSON body answers
/// `400 bad_request` with the error body of section 8, never axum's own
/// plain-text rejection.
#[test]
fn malformed_paths_queries_and_bodies_answer_the_protocol_error() {
    let server = Server::start();
    let account = register(&api(&server), 2);
    let bearer = format!("Bearer {}", account.tokens.access_token.0);
    let auth = [
        ("authorization", bearer.as_str()),
        ("content-type", "application/json"),
    ];
    let vault = account.vault_id;
    let cases: Vec<(&str, String, &[u8])> = vec![
        ("DELETE", "/v1/devices/not-a-uuid".into(), b""),
        ("GET", "/v1/vaults/not-a-uuid/keys".into(), b""),
        ("GET", "/v1/vaults/1234/changes".into(), b""),
        ("POST", "/v1/vaults/%FF%FE/key-epochs".into(), b"{}"),
        (
            "POST",
            format!("/v1/vaults/{vault}x/changes"),
            br#"{"items": []}"#,
        ),
        ("GET", format!("/v1/vaults/{vault}/changes?since=soon"), b""),
        ("GET", format!("/v1/vaults/{vault}/changes?limit=-1"), b""),
        (
            "POST",
            format!("/v1/vaults/{vault}/changes"),
            b"{\"items\": [",
        ),
        ("POST", format!("/v1/vaults/{vault}/changes"), b"not json"),
        (
            "POST",
            format!("/v1/vaults/{vault}/changes"),
            br#"{"items": 5}"#,
        ),
    ];
    for (method, path, body) in &cases {
        let answer = raw_http(&server, method, path, &auth, body);
        assert_eq!(
            (answer.status, answer.code()),
            (400, Some("bad_request")),
            "{method} {path}: {}",
            answer.body
        );
        assert!(answer.body["error"]["message"].is_string(), "{path}");
    }
    // Unauthenticated bodies too, with or without the JSON content type.
    for (headers, body) in [
        (
            &[("content-type", "application/json")][..],
            &b"{\"refresh_token\":"[..],
        ),
        (
            &[("content-type", "application/json")][..],
            &br#"{"refresh_token": 5}"#[..],
        ),
        (&[][..], &br#"{"refresh_token": "shellpp_rt_x"}"#[..]),
    ] {
        let answer = raw_http(&server, "POST", "/v1/auth/token/refresh", headers, body);
        assert_eq!(
            (answer.status, answer.code()),
            (400, Some("bad_request")),
            "{}",
            answer.body
        );
    }
    // A well-formed id of nothing is still a 403 or 404, not a 400.
    let unknown = raw_http(
        &server,
        "GET",
        &format!("/v1/vaults/{}/keys", Uuid::now_v7()),
        &auth,
        b"",
    );
    assert_ne!(unknown.status, 400, "{}", unknown.body);
    assert!(unknown.code().is_some(), "{}", unknown.body);
}

/// `recover/complete` for another email than the account's answers 422
/// with `details.field = "email"` (section 5.2).
#[test]
fn recover_complete_with_another_email_is_refused() {
    let server = Server::start();
    let api = api(&server);
    let account = register(&api, 2);
    let info = api
        .account(&account.tokens.access_token.0)
        .expect("account");
    let device = Uuid::now_v7();
    let begun = api
        .recover_begin(&wire::RecoverBeginRequest {
            email: info.email.clone(),
            recovery_auth_key: key(3),
            device_id: device,
        })
        .expect("begin");
    let error = api
        .recover_complete(&wire::RecoverCompleteRequest {
            recovery_ticket: begun.recovery_ticket,
            totp_code: None,
            email: format!("other-{}", info.email),
            kdf: wire::Kdf::desktop(),
            kdf_salt: B64(vec![1; 16]),
            auth_key: key(11),
            kek_wrap: B64(vec![4; 73]),
            rotation: wire::Rotation {
                epoch: 2,
                prev_key_wrap: B64(vec![9; 73]),
                recovery_wrap: B64(vec![10; 73]),
            },
            device_id: device,
        })
        .unwrap_err();
    match error {
        HttpError::Api {
            status: 422,
            details,
            ..
        } => {
            assert_eq!(details.get("field").and_then(|v| v.as_str()), Some("email"));
        }
        other => panic!("expected 422, got {other:?}"),
    }
}

/// The per-IP limit of the auth endpoints runs before the body is read: a
/// client over it gets `429` even for a body that would not parse (review
/// finding: rate-limited requests used to cost a full parse of up to
/// 16 MiB).
#[test]
fn the_auth_limit_comes_before_the_body() {
    let server = Server::with(Options {
        rate_limits: RateLimits {
            auth_per_minute: 1,
            auth_burst: 1,
            ..RateLimits::generous()
        },
        ..Options::default()
    });
    let post = |body: &[u8]| {
        raw_http(
            &server,
            "POST",
            "/v1/auth/login",
            &[("content-type", "application/json")],
            body,
        )
    };
    let first = post(b"not json");
    assert_eq!((first.status, first.code()), (400, Some("bad_request")));
    let limited = post(b"not json");
    assert_eq!(
        (limited.status, limited.code()),
        (429, Some("rate_limited"))
    );
}

/// The auth endpoints take bodies of at most `limits::MAX_AUTH_BODY_BYTES`
/// (sync-protocol 10.2): a larger one is `413` before anything parses it;
/// the push keeps its own, larger limit.
#[test]
fn auth_bodies_have_a_limit_of_their_own() {
    use tower::ServiceExt as _;
    let server = Server::start();
    let db = shellpp_server::db::Db::open(&server.database_url).expect("db");
    let app = shellpp_server::api::router(shellpp_server::state::Shared::new(
        db,
        server.config.clone(),
    ));
    let send = |path: &str, size: usize| {
        let mut body = vec![b' '; size];
        body[0] = b'{';
        let request = axum::http::Request::post(path)
            .header("content-type", "application/json")
            .header("content-length", size.to_string())
            .body(axum::body::Body::from(body))
            .expect("request");
        server
            .runtime()
            .block_on(app.clone().oneshot(request))
            .expect("answer")
            .status()
            .as_u16()
    };
    let limit = wire::limits::MAX_AUTH_BODY_BYTES as usize;
    for path in ["/v1/auth/login", "/v1/auth/register", "/v1/auth/prelogin"] {
        assert_eq!(send(path, limit + 1), 413, "{path}");
        // Within the limit the body reaches the parser (it is not JSON).
        assert_eq!(send(path, limit), 400, "{path}");
    }
    // The push still takes more than the auth limit (it answers 401 for the
    // missing token, not 413).
    let vault = Uuid::now_v7();
    assert_eq!(send(&format!("/v1/vaults/{vault}/changes"), limit + 1), 401);
}

/// Bearer tokens that do not authenticate are counted per client IP; over
/// the limit the next request is `429` before the database is asked
/// (review finding: each bogus token opened a write transaction, the global
/// lock on SQLite). Another IP is not affected.
#[test]
fn bogus_bearer_tokens_are_limited_per_ip() {
    let server = Server::with(Options {
        trusted_proxies: vec![Cidr::parse("127.0.0.1").expect("cidr")],
        rate_limits: RateLimits {
            token_failures_per_window: 3,
            ..RateLimits::generous()
        },
        ..Options::default()
    });
    let get = |token: &str, client: &str| {
        let bearer = format!("Bearer {token}");
        raw_http(
            &server,
            "GET",
            "/v1/devices",
            &[
                ("authorization", bearer.as_str()),
                ("x-forwarded-for", client),
            ],
            b"",
        )
    };
    let bogus = format!("{}{}", wire::token_prefix::ACCESS, Uuid::now_v7().simple());
    assert_eq!(get(&bogus, "192.0.2.1").status, 401);
    assert_eq!(get("not-a-token", "192.0.2.1").status, 401);
    assert_eq!(get(&bogus, "192.0.2.1").status, 401);
    let limited = get(&bogus, "192.0.2.1");
    assert_eq!(
        (limited.status, limited.code()),
        (429, Some("rate_limited"))
    );
    assert_eq!(get(&bogus, "192.0.2.2").status, 401, "another client");
}

/// Review finding: an expired access token is the ordinary `401` every
/// client meets; it never counts against the client IP, so many devices
/// behind one address are not locked out by their own token turnover.
#[test]
fn expired_access_tokens_do_not_count_against_the_ip() {
    let server = Server::with(Options {
        rate_limits: RateLimits {
            token_failures_per_window: 2,
            ..RateLimits::generous()
        },
        ..Options::default()
    });
    let account = register(&api(&server), 3);
    let token = account.tokens.access_token.0.clone();
    server
        .db
        .batch("UPDATE access_tokens SET expires_at = '2000-01-01T00:00:00.000Z'")
        .expect("expired");
    let get = |token: &str| {
        let bearer = format!("Bearer {token}");
        raw_http(
            &server,
            "GET",
            "/v1/devices",
            &[("authorization", bearer.as_str())],
            b"",
        )
    };
    for _ in 0..5 {
        assert_eq!(get(&token).status, 401, "expired: a plain 401");
    }
    let bogus = format!("{}{}", wire::token_prefix::ACCESS, Uuid::now_v7().simple());
    assert_eq!(get(&bogus).status, 401);
    assert_eq!(get(&bogus).status, 401);
    assert_eq!(get(&bogus).status, 429, "unknown tokens count");
}
