use std::{mem::ManuallyDrop, panic::catch_unwind, ptr, slice, str};

use tgskk_frontend::{
    CANDIDATE_PAGE_SIZE,
    broker_protocol::{Candidate, Request, Snapshot},
};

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

impl From<&str> for Bytes {
    fn from(text: &str) -> Self {
        Self {
            data: text.as_ptr(),
            size: text.len(),
        }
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
    let mut bytes = ManuallyDrop::new(bytes);
    Frame {
        data: bytes.as_mut_ptr(),
        size: bytes.len(),
        capacity: bytes.capacity(),
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn tgskk_broker_free_frame(frame: Frame) {
    if !frame.data.is_null() {
        drop(unsafe { Vec::from_raw_parts(frame.data.cast_mut(), frame.size, frame.capacity) });
    }
}
