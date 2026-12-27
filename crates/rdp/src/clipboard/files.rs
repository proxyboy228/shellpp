//! MS-RDPECLIP 2.2.5.2.3 and 2.2.5.3–4. A transfer is a bounded snapshot.
//! Neither direction opens a file or resolves a path on this worker.
use std::time::Duration;

use ironrdp::cliprdr::pdu::{
    ClipboardFileAttributes, ClipboardFormat, ClipboardFormatId, ClipboardFormatName,
    FileContentsFlags, FileContentsRequest, FileContentsResponse, FileDescriptor,
    FormatDataResponse, PackedFileList,
};
use tokio::time::Instant;
use zeroize::Zeroizing;

pub struct ClipboardFile {
    name: Zeroizing<String>,
    bytes: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for ClipboardFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ClipboardFile([redacted])")
    }
}

impl ClipboardFile {
    pub const MAX_FILES: usize = 16;
    pub const MAX_TOTAL_BYTES: usize = 16 * 1024 * 1024;
    pub const COPY_TIMEOUT: Duration = Duration::from_secs(60);

    pub fn new(name: String, bytes: Vec<u8>) -> Option<Self> {
        let name = Zeroizing::new(name);
        let bytes = Zeroizing::new(bytes);
        (Self::valid_name(&name) && bytes.len() <= Self::MAX_TOTAL_BYTES)
            .then_some(Self { name, bytes })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Only a portable basename. Reject both Windows separators, NTFS
    /// alternate streams, device names (including with extensions) and
    /// bidirectional overrides that could disguise the extension in the UI.
    pub fn valid_name(name: &str) -> bool {
        if name.is_empty()
            || name.len() > 255
            || name.trim() != name
            || name.ends_with('.')
            || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
            || name.chars().any(|c| {
                c.is_control()
                    || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fffd}' | '／' | '＼' | '∕' | '⁄')
            })
        {
            return false;
        }
        let stem = name
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        if matches!(
            stem.as_str(),
            "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
        ) {
            return false;
        }
        !matches!(
            stem.strip_prefix("COM")
                .or_else(|| stem.strip_prefix("LPT")),
            Some("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        )
    }

    /// Validate the count, aggregate byte limit and case-insensitive names.
    pub fn valid_batch(files: &[Self]) -> bool {
        (1..=Self::MAX_FILES).contains(&files.len())
            && files.iter().map(|f| f.bytes.len()).sum::<usize>() <= Self::MAX_TOTAL_BYTES
            && files.iter().enumerate().all(|(i, file)| {
                let name = file.name.to_uppercase();
                !files[..i]
                    .iter()
                    .any(|other| other.name.to_uppercase() == name)
            })
    }
}

// Registered format identifiers are local to the sender. Always recognize
// the peer's format by name, never assume its identifier matches ours.
const LIST: ClipboardFormatId = ClipboardFormatId(0xc0fe);
const EFFECT: ClipboardFormatId = ClipboardFormatId(0xc0fd);
const REQUEST_BYTES: usize = 256 * 1024;

pub(super) fn formats() -> [ClipboardFormat; 2] {
    [
        ClipboardFormat::new(LIST).with_name(ClipboardFormatName::FILE_LIST),
        ClipboardFormat::new(EFFECT).with_name(ClipboardFormatName::PREFERRED_DROP_EFFECT),
    ]
}

pub(super) fn remote_format(formats: &[ClipboardFormat]) -> Option<ClipboardFormatId> {
    formats
        .iter()
        .find(|f| f.name() == Some(&ClipboardFormatName::FILE_LIST))
        .map(ClipboardFormat::id)
}

#[derive(Debug, Default)]
pub(super) struct Upload {
    // Nothing may be served until the peer requests the descriptors of
    // *this* offer. Limit repeated reads while allowing seeks and retries.
    sent_list: bool,
    remaining: usize,
}

impl Upload {
    pub(super) fn describe(
        &mut self,
        files: &[ClipboardFile],
        id: ClipboardFormatId,
    ) -> FormatDataResponse<'static> {
        match id {
            // DROPEFFECT_COPY, never MOVE. No delete operation is supported.
            EFFECT => FormatDataResponse::new_data(1u32.to_le_bytes().to_vec()),
            LIST => {
                let list = PackedFileList {
                    files: files
                        .iter()
                        .map(|f| {
                            FileDescriptor::new(f.name())
                                .with_attributes(ClipboardFileAttributes::NORMAL)
                                .with_file_size(f.bytes.len() as u64)
                        })
                        .collect(),
                };
                let Ok(response) = FormatDataResponse::new_file_list(&list) else {
                    return FormatDataResponse::new_error();
                };
                if !self.sent_list {
                    self.sent_list = true;
                    self.remaining = 2 * ClipboardFile::MAX_TOTAL_BYTES;
                }
                response
            }
            _ => FormatDataResponse::new_error(),
        }
    }

    pub(super) fn read(
        &mut self,
        files: &[ClipboardFile],
        request: &FileContentsRequest,
    ) -> Option<FileContentsResponse<'static>> {
        // We never negotiate clipboard locks. Some peers include a zero
        // data_id even when locking is off.
        if !self.sent_list || request.data_id.unwrap_or(0) != 0 {
            return None;
        }
        let bytes = files.get(usize::try_from(request.index).ok()?)?.bytes();
        let stream = request.stream_id;
        match request.flags {
            FileContentsFlags::SIZE if request.position == 0 && request.requested_size == 8 => {
                Some(FileContentsResponse::new_size_response(
                    stream,
                    bytes.len() as u64,
                ))
            }
            FileContentsFlags::RANGE if request.requested_size != 0 => {
                let start = usize::try_from(request.position).ok()?;
                let tail = bytes.get(start..)?;
                // A peer may request the entire file in a single range.
                // The approved snapshot limits this allocation to 16 MiB,
                // even for a request with an arbitrarily large length.
                let len = tail.len().min(request.requested_size as usize);
                self.remaining = self.remaining.checked_sub(len)?;
                Some(FileContentsResponse::new_data_response(
                    stream,
                    tail[..len].to_vec(),
                ))
            }
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(super) struct Download {
    pub gesture: u64,
    pub deadline: Instant,
    files: Vec<ClipboardFile>,
    sizes: Vec<Option<usize>>,
    pending: Option<FileContentsRequest>,
}

impl Download {
    pub(super) fn start(
        gesture: u64,
        start: Instant,
        response: &FormatDataResponse<'_>,
    ) -> Option<Self> {
        // Validate the fixed descriptor count and exact size *before*
        // decoding. Do not let the generic path sanitizer rewrite a path
        // into a seemingly safe basename before checking it.
        let bytes = response.data();
        let count = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
        if response.is_error()
            || !(1..=ClipboardFile::MAX_FILES).contains(&count)
            || bytes.len() != 4 + 592 * count
        {
            return None;
        }
        let mut files = Vec::with_capacity(count);
        let mut sizes = Vec::with_capacity(count);
        for descriptor in response.to_file_list().ok()?.files {
            // FILE_ATTRIBUTE_DIRECTORY, DEVICE and REPARSE_POINT.
            if descriptor
                .attributes
                .is_some_and(|a| a.bits() & (0x10 | 0x40 | 0x400) != 0)
                || descriptor.relative_path.is_some()
            {
                return None;
            }
            files.push(ClipboardFile::new(descriptor.name, Vec::new())?);
            let size = match descriptor.file_size {
                Some(size) if size > ClipboardFile::MAX_TOTAL_BYTES as u64 => return None,
                Some(size) => Some(size as usize),
                None => None,
            };
            sizes.push(size);
        }
        if !ClipboardFile::valid_batch(&files)
            || sizes.iter().flatten().sum::<usize>() > ClipboardFile::MAX_TOTAL_BYTES
        {
            return None;
        }
        Some(Self {
            gesture,
            deadline: start + ClipboardFile::COPY_TIMEOUT,
            files,
            sizes,
            pending: None,
        })
    }

    pub(super) fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    /// At most one outstanding request. Resolve all omitted sizes before
    /// requesting any contents. A completed batch has no next request.
    pub(super) fn next(&mut self, stream_id: u32) -> Option<FileContentsRequest> {
        let (index, flags, position, requested_size) =
            if let Some(i) = self.sizes.iter().position(Option::is_none) {
                (i, FileContentsFlags::SIZE, 0, 8)
            } else {
                let (i, remaining) = self.files.iter().enumerate().find_map(|(i, file)| {
                    let len = self.sizes[i]?.checked_sub(file.bytes.len())?;
                    (len != 0).then_some((i, len))
                })?;
                (
                    i,
                    FileContentsFlags::RANGE,
                    self.files[i].bytes.len(),
                    remaining.min(REQUEST_BYTES),
                )
            };
        let request = FileContentsRequest {
            stream_id,
            index: index as i32,
            flags,
            position: position as u64,
            requested_size: requested_size as u32,
            data_id: None,
        };
        self.pending = Some(request.clone());
        Some(request)
    }

    pub(super) fn accept(&mut self, response: FileContentsResponse<'_>) -> bool {
        if self
            .pending
            .as_ref()
            .is_none_or(|r| r.stream_id != response.stream_id())
        {
            // A late reply to a cancelled transfer or an unsolicited response.
            return true;
        }
        let request = self.pending.take().unwrap();
        if response.is_error() || Instant::now() >= self.deadline {
            return false;
        }
        let i = request.index as usize;
        if request.flags == FileContentsFlags::SIZE {
            let Ok(size) = response.data_as_size() else {
                return false;
            };
            if size > ClipboardFile::MAX_TOTAL_BYTES as u64 {
                return false;
            }
            self.sizes[i] = Some(size as usize);
            self.sizes.iter().flatten().sum::<usize>() <= ClipboardFile::MAX_TOTAL_BYTES
        } else {
            let data = response.data();
            if data.len() != request.requested_size as usize {
                return false;
            }
            let bytes = &mut self.files[i].bytes;
            if bytes.is_empty() {
                bytes.reserve_exact(self.sizes[i].unwrap());
            }
            bytes.extend_from_slice(data);
            true
        }
    }

    pub(super) fn finish(self) -> Vec<ClipboardFile> {
        self.files
    }
}
