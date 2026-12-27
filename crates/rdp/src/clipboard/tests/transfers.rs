use super::*;
use ironrdp::cliprdr::pdu::{
    ClipboardFileAttributes, ClipboardFormatName, FileContentsFlags, FileDescriptor, PackedFileList,
};

fn enabled() -> ClipboardBackend {
    let mut backend = ClipboardBackend {
        files: true,
        ..Default::default()
    };
    backend.on_process_negotiated_capabilities(backend.client_capabilities());
    backend
}

fn request() -> FileContentsRequest {
    FileContentsRequest {
        stream_id: 7,
        index: 0,
        flags: FileContentsFlags::RANGE,
        position: 0,
        requested_size: 5,
        data_id: None,
    }
}

fn descriptors(files: Vec<FileDescriptor>) -> FormatDataResponse<'static> {
    FormatDataResponse::new_file_list(&PackedFileList { files }).unwrap()
}

fn remote() -> ClipboardFormat {
    ClipboardFormat::new(ClipboardFormatId(0xc432)).with_name(ClipboardFormatName::FILE_LIST)
}

fn receive(backend: &mut ClipboardBackend, gesture: u64, response: FormatDataResponse<'_>) {
    backend.copy_started = Some((gesture, Instant::now()));
    backend.on_remote_copy(&[remote(), ClipboardFormat::new(TEXT)]);
    assert_eq!(backend.fetch, Some(remote().id()));
    backend.requested = backend.fetch.take();
    backend.waiting = Some(Instant::now() + Duration::from_secs(5));
    backend.on_format_data_response(response);
}

#[test]
fn only_portable_basenames_and_distinct_bounded_files_are_accepted() {
    for name in [
        "",
        ".",
        "..",
        "x.",
        "a ",
        " x",
        "with\nnewline",
        "nul\0test",
        "/tmp/x",
        "a/../x",
        r"\\server\file",
        r"C:\secret",
        "x:secret",
        "a∕b",
        "con",
        "aux.dat",
        "NUL .txt",
        "COM1.html",
        "lpt².bin",
        "a\u{202e}exe.txt",
        &"x".repeat(256),
    ] {
        assert!(ClipboardFile::new(name.into(), vec![]).is_none());
    }
    let file = |name: &str| ClipboardFile::new(name.into(), b"private".to_vec()).unwrap();
    let batch = vec![file("файл.txt"), file("🙂.log")];
    assert!(ClipboardFile::valid_batch(&batch));
    assert!(!ClipboardFile::valid_batch(&[]));
    assert!(!ClipboardFile::valid_batch(&[file("A"), file("a")]));
    let large: Vec<_> = (0..=ClipboardFile::MAX_FILES)
        .map(|i| file(&i.to_string()))
        .collect();
    assert!(!ClipboardFile::valid_batch(&large));
    let debug = format!(
        "{:?}",
        Event::ClipboardFiles {
            gesture: 7,
            files: batch
        }
    );
    assert!(!debug.contains("файл") && !debug.contains("private") && !debug.contains("🙂"));
}

#[test]
fn repeated_capabilities_report_only_changes_and_revoke_file_access() {
    use ironrdp::cliprdr::pdu::{Capabilities, ClipboardProtocolVersion, FormatListResponse};
    use ironrdp::svc::SvcProcessor;

    fn apply(clip: &mut channel::Channel, pdu: ClipboardPdu<'_>) -> Option<Event> {
        clip.process(&ironrdp::core::encode_vec(&pdu).unwrap())
            .unwrap();
        clip.0
            .downcast_backend_mut::<ClipboardBackend>()
            .unwrap()
            .ready_event()
    }

    let mut clip = channel(false, true);
    let caps =
        |flags| ClipboardPdu::Capabilities(Capabilities::new(ClipboardProtocolVersion::V2, flags));
    let all = enabled().client_capabilities();
    let text = ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES;
    assert!(apply(&mut clip, caps(all)).is_none());
    assert!(matches!(
        apply(
            &mut clip,
            ClipboardPdu::FormatListResponse(FormatListResponse::Ok)
        ),
        Some(Event::ClipboardReady { files: true })
    ));
    assert!(apply(&mut clip, caps(all)).is_none());
    let backend = clip.0.downcast_backend_mut::<ClipboardBackend>().unwrap();
    backend.share(
        Content::Files(vec![
            ClipboardFile::new("one".into(), b"hello".to_vec()).unwrap(),
        ]),
        None,
    );
    backend.on_format_list_response(true);
    let list = files::formats()[0].id();
    assert!(!backend.response(list).is_error());
    assert!(matches!(
        apply(&mut clip, caps(text)),
        Some(Event::ClipboardReady { files: false })
    ));
    assert!(apply(&mut clip, caps(text)).is_none());
    // IronRDP intersects repeated announcements with the already negotiated
    // flags. A later advertisement cannot silently grant file access.
    assert!(apply(&mut clip, caps(all)).is_none());
    let backend = clip.0.downcast_backend_mut::<ClipboardBackend>().unwrap();
    assert!(!backend.file_streaming && backend.local.is_none());
    assert!(backend.response(list).is_error() && backend.file_response(request()).is_error());
}

#[test]
fn negotiated_streaming_and_a_current_gesture_are_both_required() {
    let mut backend = ClipboardBackend::default();
    let flags = enabled().client_capabilities();
    assert!(
        !backend
            .client_capabilities()
            .contains(ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED)
    );
    assert!(flags.contains(ClipboardGeneralCapabilityFlags::FILECLIP_NO_FILE_PATHS));
    assert!(!flags.contains(ClipboardGeneralCapabilityFlags::CAN_LOCK_CLIPDATA));
    backend.on_process_negotiated_capabilities(flags);
    backend.copy_started = Some((1, Instant::now()));
    backend.on_remote_copy(&[remote()]);
    assert!(backend.fetch.is_none() && !backend.file_streaming);
    backend.files = true;
    backend
        .on_process_negotiated_capabilities(ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES);
    backend.on_remote_copy(&[remote()]);
    assert!(backend.fetch.is_none() && !backend.file_streaming);
    assert_eq!(backend.failure.take(), Some(false));
    backend.on_process_negotiated_capabilities(flags);
    backend.on_remote_copy(&[remote()]);
    assert!(backend.fetch.is_none());
    backend.text_only = true;
    backend.images = true;
    backend.copy_started = Some((2, Instant::now()));
    backend.on_remote_copy(&[remote(), ClipboardFormat::new(DIB)]);
    assert!(backend.fetch.is_none());
    backend.on_remote_copy(&[remote(), ClipboardFormat::new(TEXT)]);
    assert_eq!(backend.fetch, Some(TEXT));
    backend.on_format_data_response(descriptors(vec![FileDescriptor::new("one")]));
    assert!(backend.download.is_none() && backend.incoming.is_none());
    assert!(backend.file_response(request()).is_error());
}

#[tokio::test(start_paused = true)]
async fn whole_file_ranges_are_bounded_by_the_snapshot_and_the_retry_budget() {
    let mut backend = enabled();
    let bytes = 2 * 1024 * 1024;
    let file = ClipboardFile::new("disk.bin".into(), vec![42; bytes]).unwrap();
    backend.share(Content::Files(vec![file]), Some(PasteKey::V));
    backend.on_format_list_response(true);
    assert!(!backend.response(files::formats()[0].id()).is_error());
    let whole = || FileContentsRequest {
        requested_size: u32::MAX,
        ..request()
    };
    for _ in 0..2 * ClipboardFile::MAX_TOTAL_BYTES / bytes {
        let response = backend.file_response(whole());
        assert_eq!(response.data().len(), bytes);
        assert_eq!(response.data()[bytes - 1], 42);
    }
    assert!(backend.file_response(whole()).is_error());
}

#[tokio::test(start_paused = true)]
async fn upload_needs_ack_and_descriptors_and_is_revoked_with_the_offer() {
    let list = files::formats()[0].id();
    let offer = || {
        Content::Files(vec![
            ClipboardFile::new("one".into(), b"hello".to_vec()).unwrap(),
        ])
    };
    let mut backend = enabled();
    backend.share(offer(), Some(PasteKey::V));
    assert!(backend.response(list).is_error());
    assert!(backend.file_response(request()).is_error());
    backend.on_format_list_response(true);
    assert!(backend.file_response(request()).is_error());
    assert!(backend.response(TEXT).is_error());
    assert!(!backend.response(list).is_error());
    assert_eq!(backend.file_response(request()).data(), b"hello");
    for invalid in [
        FileContentsRequest {
            index: -1,
            ..request()
        },
        FileContentsRequest {
            index: 1,
            ..request()
        },
        FileContentsRequest {
            data_id: Some(5),
            ..request()
        },
        FileContentsRequest {
            position: u64::MAX,
            ..request()
        },
        FileContentsRequest {
            requested_size: 0,
            ..request()
        },
        FileContentsRequest {
            flags: FileContentsFlags::SIZE,
            ..request()
        },
        FileContentsRequest {
            flags: FileContentsFlags::all(),
            ..request()
        },
    ] {
        let reply = backend.file_response(invalid);
        assert!(reply.is_error() && reply.data().is_empty());
        assert_eq!(reply.stream_id(), 7);
    }
    backend.share(offer(), None);
    backend.on_format_list_response(true);
    assert!(backend.file_response(request()).is_error());
    assert!(!backend.response(list).is_error());
    tokio::time::advance(ClipboardFile::COPY_TIMEOUT).await;
    assert!(backend.file_response(request()).is_error());
    assert!(backend.response(list).is_error());
    backend.share(offer(), None);
    backend.on_format_list_response(true);
    assert!(!backend.response(list).is_error());
    backend.sync_focus(1);
    assert!(backend.file_response(request()).is_error());
    assert!(backend.response(list).is_error());
}

#[test]
fn invalid_or_oversized_descriptors_reject_the_entire_batch_before_requesting_bytes() {
    let max = ClipboardFile::MAX_TOTAL_BYTES as u64;
    let mut backend = enabled();
    for list in [
        FormatDataResponse::new_error(),
        FormatDataResponse::new_data(u32::MAX.to_le_bytes().to_vec()),
        descriptors(vec![]),
        descriptors(vec![FileDescriptor::new("a"); ClipboardFile::MAX_FILES + 1]),
        descriptors(vec![FileDescriptor::new("../file")]),
        descriptors(vec![FileDescriptor::new("x").with_relative_path("folder")]),
        descriptors(vec![
            FileDescriptor::new("folder").with_attributes(ClipboardFileAttributes::DIRECTORY),
        ]),
        descriptors(vec![
            FileDescriptor::new("link")
                .with_attributes(ClipboardFileAttributes::from_bits_retain(0x400)),
        ]),
        descriptors(vec![FileDescriptor::new("X"), FileDescriptor::new("x")]),
        descriptors(vec![FileDescriptor::new("big").with_file_size(u64::MAX)]),
        descriptors(vec![
            FileDescriptor::new("a").with_file_size(max),
            FileDescriptor::new("b").with_file_size(1),
        ]),
    ] {
        receive(&mut backend, 12, list);
        assert!(backend.next_file_request().is_none());
        assert!(backend.download.is_none() && backend.incoming.is_none());
        assert_eq!(backend.failure.take(), Some(false));
    }
    receive(
        &mut backend,
        13,
        descriptors(vec![
            FileDescriptor::new("a").with_file_size(max),
            FileDescriptor::new("b"),
        ]),
    );
    let request = backend.next_file_request().unwrap();
    assert_eq!(request.flags, FileContentsFlags::SIZE);
    backend.on_file_contents_response(FileContentsResponse::new_size_response(
        request.stream_id,
        1,
    ));
    assert!(backend.next_file_request().is_none() && backend.incoming.is_none());
    assert_eq!(backend.failure, Some(false));
}

#[tokio::test(start_paused = true)]
async fn download_discards_late_duplicate_truncated_and_expired_responses() {
    let mut backend = enabled();
    let list = || descriptors(vec![FileDescriptor::new("one").with_file_size(3)]);
    receive(&mut backend, 1, list());
    let a = backend.next_file_request().unwrap();
    assert!(backend.next_file_request().is_none());
    backend.sync_focus(1);
    assert!(backend.download.is_none());
    receive(&mut backend, 2, list());
    let b = backend.next_file_request().unwrap();
    assert_ne!(a.stream_id, b.stream_id);
    let data = |id| FileContentsResponse::new_data_response(id, vec![1, 2, 3]);
    backend.on_file_contents_response(data(a.stream_id));
    assert!(backend.next_file_request().is_none() && backend.incoming.is_none());
    backend.on_file_contents_response(data(b.stream_id));
    backend.on_file_contents_response(data(b.stream_id));
    assert!(backend.next_file_request().is_none());
    let Some(Event::ClipboardFiles { gesture: 2, files }) = backend.incoming.take() else {
        panic!("missing completed file");
    };
    assert_eq!(files[0].bytes(), [1, 2, 3]);
    for len in [0, 2, 4] {
        receive(&mut backend, 3, list());
        let request = backend.next_file_request().unwrap();
        backend.on_file_contents_response(FileContentsResponse::new_data_response(
            request.stream_id,
            vec![0; len],
        ));
        assert!(backend.download.is_none() && backend.incoming.is_none());
        assert_eq!(backend.failure.take(), Some(false));
    }
    receive(&mut backend, 4, list());
    let request = backend.next_file_request().unwrap();
    tokio::time::sleep_until(backend.poll(1).deadline.unwrap()).await;
    assert!(backend.poll(1).deadline.is_none());
    backend.on_file_contents_response(data(request.stream_id));
    assert!(backend.download.is_none() && backend.incoming.is_none());
    assert_eq!(backend.failure, Some(false));
}
