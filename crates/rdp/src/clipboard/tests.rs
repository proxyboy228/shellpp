use super::*;

mod transfers;

fn offered() -> ClipboardBackend {
    let mut backend = ClipboardBackend::default();
    backend.share(Content::Text("local".into()), Some(PasteKey::V));
    backend
}

#[test]
fn bitmaps_require_image_permission_and_a_current_gesture() {
    let mut backend = ClipboardBackend::default();
    let image = ClipboardImage::from_rgba(1, 1, vec![4, 5, 6, 255]).unwrap();
    backend.share(Content::Bitmap(image), None);
    assert!(backend.response(DIB).is_error());
    backend.images = true;
    assert!(!backend.response(DIB).is_error());
    assert!(backend.response(TEXT).is_error());
    backend.on_remote_copy(&[ClipboardFormat::new(DIB)]);
    assert!(backend.fetch.is_none());
    backend.copy_started = Some((9, Instant::now()));
    backend.images = false;
    backend.on_remote_copy(&[ClipboardFormat::new(DIB)]);
    assert!(backend.fetch.is_none());
    backend.images = true;
    backend.on_remote_copy(&[ClipboardFormat::new(DIB)]);
    assert_eq!(backend.fetch, Some(DIB));
    backend.sync_focus(1);
    assert!(backend.fetch.is_none());
    assert!(backend.copy_started.is_none());
}

#[test]
fn text_is_bounded_terminated_utf16_and_only_text_is_returned() {
    assert!(!valid_text(""));
    assert!(!valid_text("before\0after"));
    assert!(!valid_text(&"x".repeat(MAX_TEXT_BYTES + 1)));
    assert!(valid_text(&"я".repeat(MAX_TEXT_BYTES / 2)));
    for data in [
        vec![0],
        vec![b'a', 0],
        vec![0, 0],
        vec![1, 0, 0, 0, 1, 0, 0, 0],
        vec![0, 0xd8, 0, 0],
        vec![0; MAX_WIRE_BYTES + 2],
    ] {
        assert!(decode(FormatDataResponse::new_data(data)).is_none());
    }
    assert!(decode(FormatDataResponse::new_error()).is_none());
    assert!(offered().response(ClipboardFormatId::CF_TEXT).is_error());
    assert!(
        decode(FormatDataResponse::new_unicode_string(
            &"x".repeat(MAX_TEXT_BYTES + 1)
        ))
        .is_none()
    );
}

#[test]
fn rejected_or_superseded_offer_never_pastes_previous_text() {
    for rejected in [true, false] {
        let mut backend = offered();
        assert!(backend.poll(0).blocked);
        if !rejected {
            backend.on_remote_empty_copy();
        }
        backend.on_format_list_response(!rejected);
        let turn = backend.poll(0);
        assert!(turn.paste.is_none() && !turn.blocked);
        assert!(backend.response(TEXT).is_error());
        assert_eq!(backend.failure, Some(false));
        backend.share(Content::Text("retry".into()), Some(PasteKey::Insert));
        backend.on_format_list_response(true);
        assert_eq!(backend.poll(0).paste, Some(PasteKey::Insert));
        assert!(backend.poll(0).paste.is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn timeout_releases_keyboard_and_late_ack_cannot_paste() {
    for late in [true, false] {
        let mut backend = offered();
        tokio::time::sleep_until(backend.poll(0).deadline.unwrap()).await;
        if late {
            backend.on_format_list_response(true);
        }
        let turn = backend.poll(0);
        assert!(!turn.blocked && turn.paste.is_none());
        assert!(backend.stopped && backend.response(TEXT).is_error());
        assert_eq!(backend.failure, Some(true));
        backend.on_format_list_response(true);
        assert!(backend.poll(0).paste.is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn idle_offer_has_a_deadline_even_after_success() {
    let mut backend = offered();
    backend.on_format_list_response(true);
    let turn = backend.poll(0);
    assert_eq!(turn.paste, Some(PasteKey::V));
    assert!(!backend.response(TEXT).is_error());
    tokio::time::sleep_until(turn.deadline.unwrap()).await;
    assert!(backend.poll(0).deadline.is_none());
    assert!(backend.local.is_none());
}

#[test]
fn focus_change_revokes_pending_and_already_confirmed_text() {
    for before in [true, false] {
        let mut backend = offered();
        if before {
            backend.on_format_list_response(true);
        }
        let turn = backend.poll(1);
        assert!(!turn.blocked && turn.paste.is_none());
        assert!(backend.response(TEXT).is_error());
        backend.on_format_list_response(true);
        assert!(backend.poll(1).paste.is_none());
    }
}

#[test]
fn obsolete_remote_responses_do_not_consume_a_new_copy() {
    let mut backend = ClipboardBackend {
        waiting: Some(Instant::now() + Duration::from_secs(5)),
        ..ClipboardBackend::default()
    };
    backend.invalidate_remote();
    backend.copy_started = Some((2, Instant::now()));
    backend.on_remote_copy(&[ClipboardFormat::new(TEXT)]);
    backend.on_format_data_response(FormatDataResponse::new_unicode_string("first"));
    assert!(backend.fetch == Some(TEXT) && backend.waiting.is_none() && backend.incoming.is_none());
    backend.requested = backend.fetch.take();
    backend.waiting = Some(Instant::now() + Duration::from_secs(5));
    backend.on_format_data_response(FormatDataResponse::new_unicode_string("second"));
    let Event::ClipboardText { gesture, text } = backend.incoming.take().unwrap() else {
        panic!("expected text");
    };
    assert_eq!(gesture, 2);
    assert_eq!(text.expose_secret(), "second");
}

#[tokio::test(start_paused = true)]
async fn missing_data_response_disables_sharing_and_rejects_late_text() {
    let mut backend = ClipboardBackend {
        waiting: Some(Instant::now() + Duration::from_secs(5)),
        copy_started: Some((1, Instant::now())),
        ..ClipboardBackend::default()
    };
    tokio::time::sleep_until(backend.poll(0).deadline.unwrap()).await;
    assert!(!backend.poll(0).blocked);
    assert!(backend.waiting.is_none() && backend.stopped);
    assert_eq!(backend.failure, Some(true));
    backend.on_format_data_response(FormatDataResponse::new_unicode_string("late"));
    assert!(backend.incoming.is_none());
}
