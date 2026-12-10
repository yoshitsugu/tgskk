use std::{ffi::c_char, mem::ManuallyDrop, panic::catch_unwind, ptr, slice, str};

use tgskk_core::input::InputMode;
use tgskk_frontend::{
    CANDIDATE_PAGE_SIZE,
    broker_protocol::{Candidate, Error, Op, Request, Snapshot},
    candidate_page_start,
};

use super::TgskkSession;

#[repr(C)]
struct Bytes {
    data: *const u8,
    size: usize,
}

impl Bytes {
    unsafe fn slice(&self) -> Option<&[u8]> {
        if self.size == 0 {
            return Some(&[]);
        }
        if self.data.is_null() || self.size > isize::MAX as usize {
            return None;
        }
        Some(unsafe { slice::from_raw_parts(self.data, self.size) })
    }

    unsafe fn text(&self) -> Option<&str> {
        str::from_utf8(unsafe { self.slice() }?).ok()
    }
}

impl From<&[u8]> for Bytes {
    fn from(bytes: &[u8]) -> Self {
        Self {
            data: bytes.as_ptr(),
            size: bytes.len(),
        }
    }
}

impl From<&str> for Bytes {
    fn from(text: &str) -> Self {
        text.as_bytes().into()
    }
}

#[repr(C)]
struct RequestView {
    sequence: u64,
    deadline: u64,
    fingerprint: u64,
    generation: u64,
    op: u32,
    argument: u32,
    modifiers: u32,
    permissions: u32,
    context: Bytes,
    right: Bytes,
}

impl RequestView {
    unsafe fn request(&self) -> Result<Request<'_>, Error> {
        Ok(Request {
            op: self.op.try_into()?,
            sequence: self.sequence,
            deadline: self.deadline,
            fingerprint: self.fingerprint,
            generation: self.generation,
            argument: self.argument,
            modifiers: self.modifiers,
            permissions: self.permissions,
            context: unsafe { self.context.text() }.ok_or(Error::InvalidText)?,
            right: unsafe { self.right.text() }.ok_or(Error::InvalidText)?,
        })
    }
}

#[repr(C)]
struct CandidateView {
    text: Bytes,
    annotation: Bytes,
}

#[repr(C)]
struct SnapshotView {
    sequence: u64,
    epoch: u64,
    generation: u64,
    processed_keys: u64,
    failed: u32,
    flags: u32,
    selected: u32,
    count: u32,
    start: u32,
    mode: u32,
    ai: u32,
    persistence: u32,
    committed: Bytes,
    preedit: Bytes,
    label: Bytes,
    error: Bytes,
    eligibility: [u8; 32],
    candidates: *const CandidateView,
    candidate_count: usize,
}

impl SnapshotView {
    unsafe fn snapshot(&self) -> Option<Snapshot<'_>> {
        if self.candidate_count > CANDIDATE_PAGE_SIZE || self.failed > 1 {
            return None;
        }
        let candidates = if self.candidate_count == 0 {
            &[]
        } else if self.candidates.is_null() {
            return None;
        } else {
            unsafe { slice::from_raw_parts(self.candidates, self.candidate_count) }
        };
        Some(Snapshot {
            sequence: self.sequence,
            epoch: self.epoch,
            generation: self.generation,
            processed_keys: self.processed_keys,
            failed: self.failed != 0,
            flags: self.flags,
            selected: self.selected,
            count: self.count,
            start: self.start,
            mode: self.mode,
            ai: self.ai,
            persistence: self.persistence,
            committed: unsafe { self.committed.text() }?,
            preedit: unsafe { self.preedit.text() }?,
            label: unsafe { self.label.text() }?,
            error: unsafe { self.error.text() }?,
            eligibility: self.eligibility,
            candidates: candidates
                .iter()
                .map(|candidate| {
                    Some(Candidate {
                        text: unsafe { candidate.text.text() }?,
                        annotation: unsafe { candidate.annotation.text() }?,
                    })
                })
                .collect::<Option<_>>()?,
        })
    }
}

#[repr(C)]
struct Frame {
    data: *const u8,
    size: usize,
    capacity: usize,
}

const FAILED_FRAME: Frame = Frame {
    data: ptr::null(),
    size: 0,
    capacity: 0,
};

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_decode_request(frame: Bytes, out: *mut RequestView) -> u8 {
    if out.is_null() {
        return 0;
    }
    let Ok(Some(request)) = catch_unwind(|| Request::decode(unsafe { frame.slice() }?).ok()) else {
        return 0;
    };
    unsafe {
        out.write(RequestView {
            sequence: request.sequence,
            deadline: request.deadline,
            fingerprint: request.fingerprint,
            generation: request.generation,
            op: request.op as u32,
            argument: request.argument,
            modifiers: request.modifiers,
            permissions: request.permissions,
            context: request.context.into(),
            right: request.right.into(),
        });
    }
    1
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_encode_snapshot(view: *const SnapshotView) -> Frame {
    let Ok(Some(bytes)) = catch_unwind(|| unsafe { view.as_ref()?.snapshot() }?.encode().ok())
    else {
        return FAILED_FRAME;
    };
    own_frame(bytes)
}

fn own_frame(bytes: Vec<u8>) -> Frame {
    let mut bytes = ManuallyDrop::new(bytes);
    Frame {
        data: bytes.as_mut_ptr(),
        size: bytes.len(),
        capacity: bytes.capacity(),
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_encode_request(
    view: *const RequestView,
    out: *mut Frame,
) -> *const c_char {
    if out.is_null() {
        return c"Missing broker frame output".as_ptr();
    }
    let Ok(encoded) = catch_unwind(|| {
        let view = unsafe { view.as_ref() }.ok_or(Error::InvalidPermissions)?;
        unsafe { view.request() }?.encode()
    }) else {
        return c"Broker request encoder panicked".as_ptr();
    };
    match encoded {
        Ok(bytes) => {
            unsafe { out.write(own_frame(bytes)) };
            ptr::null()
        }
        Err(error) => codec_error(error),
    }
}

fn codec_error(error: Error) -> *const c_char {
    match error {
        Error::Version => c"Broker protocol version",
        Error::FrameLimit => c"Protocol frame limit",
        Error::StringLimit => c"Protocol string limit",
        Error::InvalidText => c"Invalid UTF-8 or embedded NUL in broker text",
        Error::Truncated => c"Truncated protocol data",
        Error::TrailingData => c"Trailing protocol data",
        Error::UnknownOperation => c"Unknown broker operation",
        Error::InvalidPermissions => c"Invalid request permissions",
        Error::InvalidStatus => c"Invalid reply status",
        Error::CandidatePageLimit => c"Candidate page limit",
        Error::InvalidDeferred => c"Invalid deferred broker request",
        Error::InvalidView => c"Invalid broker view",
    }
    .as_ptr()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_decode_snapshot(
    frame: Bytes,
    inline_candidates: u32,
    out: *mut SnapshotView,
    slots: *mut CandidateView,
    capacity: usize,
) -> *const c_char {
    if out.is_null() {
        return c"Missing broker snapshot output".as_ptr();
    }
    let Ok(decoded) = catch_unwind(|| {
        let bytes = unsafe { frame.slice() }.ok_or(Error::FrameLimit)?;
        Snapshot::decode(bytes, inline_candidates)
    }) else {
        return c"Broker snapshot decoder panicked".as_ptr();
    };
    let snapshot = match decoded {
        Ok(snapshot) => snapshot,
        Err(error) => return codec_error(error),
    };
    let count = snapshot.candidates.len();
    if count > capacity || (count != 0 && slots.is_null()) {
        return c"Insufficient broker candidate output".as_ptr();
    }
    for (index, candidate) in snapshot.candidates.into_iter().enumerate() {
        unsafe {
            slots.add(index).write(CandidateView {
                text: candidate.text.into(),
                annotation: candidate.annotation.into(),
            });
        }
    }
    unsafe {
        out.write(SnapshotView {
            sequence: snapshot.sequence,
            epoch: snapshot.epoch,
            generation: snapshot.generation,
            processed_keys: snapshot.processed_keys,
            failed: u32::from(snapshot.failed),
            flags: snapshot.flags,
            selected: snapshot.selected,
            count: snapshot.count,
            start: snapshot.start,
            mode: snapshot.mode,
            ai: snapshot.ai,
            persistence: snapshot.persistence,
            committed: snapshot.committed.into(),
            preedit: snapshot.preedit.into(),
            label: snapshot.label.into(),
            error: snapshot.error.into(),
            eligibility: snapshot.eligibility,
            candidates: slots,
            candidate_count: count,
        });
    }
    ptr::null()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_free_frame(frame: Frame) {
    if !frame.data.is_null() {
        drop(unsafe { Vec::from_raw_parts(frame.data.cast_mut(), frame.size, frame.capacity) });
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_snapshot_view(
    session: *const TgskkSession,
    sequence: u64,
    epoch: u64,
    op: u32,
    inline_candidates: u32,
    out: *mut SnapshotView,
    slots: *mut CandidateView,
    capacity: usize,
) -> *const c_char {
    let (Some(session), Ok(op)) = (
        unsafe { session.as_ref() }.filter(|session| !session.poisoned),
        Op::try_from(op),
    ) else {
        return c"Invalid broker input session or operation".as_ptr();
    };
    let view = &session.view;
    if view.candidate_count > 1_000_000 {
        return c"Candidate count limit".as_ptr();
    }
    let start = candidate_page_start(
        view.selected,
        inline_candidates as usize,
        CANDIDATE_PAGE_SIZE,
    );
    let (Ok(selected), Ok(total), Ok(page_start)) = (
        u32::try_from(view.selected),
        u32::try_from(view.candidate_count),
        u32::try_from(start),
    ) else {
        return c"Invalid broker candidate page".as_ptr();
    };
    let Some(remainder) = session.candidates.get(start..) else {
        return c"Invalid broker candidate page".as_ptr();
    };
    let count = remainder.len().min(CANDIDATE_PAGE_SIZE);
    if out.is_null() || count > capacity || (count != 0 && slots.is_null()) {
        return c"Insufficient broker view output".as_ptr();
    }
    for (index, (text, annotation)) in remainder[..count].iter().enumerate() {
        unsafe {
            slots.add(index).write(CandidateView {
                text: text.as_bytes().into(),
                annotation: annotation
                    .as_ref()
                    .map_or(&[][..], |value| value.as_bytes())
                    .into(),
            });
        }
    }
    let action = op.is_action();
    let flags = u32::from(action && view.consumed != 0)
        | (u32::from(action && view.mode_changed != 0) << 1)
        | (u32::from(view.selecting != 0) << 2)
        | (u32::from(view.zenz_applied != 0) << 3)
        | (u32::from(session.broker.pending()) << 4);
    let mode = match session.input.input_mode() {
        InputMode::Hiragana => 0,
        InputMode::Katakana => 1,
        InputMode::HankakuKatakana => 2,
        InputMode::Zenkaku => 3,
        InputMode::Ascii => 4,
    };
    unsafe {
        out.write(SnapshotView {
            sequence,
            epoch,
            generation: session.broker.generation(),
            processed_keys: 0,
            failed: 0,
            flags,
            selected,
            count: total,
            start: page_start,
            mode,
            ai: 3,
            persistence: 0,
            committed: if action {
                session.committed.as_bytes().into()
            } else {
                "".into()
            },
            preedit: session.preedit.as_bytes().into(),
            label: session.label.as_bytes().into(),
            error: "".into(),
            eligibility: [0; 32],
            candidates: slots,
            candidate_count: count,
        });
    }
    ptr::null()
}
