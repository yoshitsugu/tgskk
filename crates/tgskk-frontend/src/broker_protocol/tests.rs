use super::*;

const CPP_REQUEST: &str = concat!(
    "544742310200000001000000080706050403020102000000000000000300000000000000",
    "040000000000000053ff0000050000000700000003000000e9a78503000000e381b8",
);
const CPP_SNAPSHOT: &str = concat!(
    "5447423102000000080706050403020102000000000000000300000000000000040000",
    "0000000000000000000400000004000000050000000400000001000000020000000100",
    "00000000000009000000e296bce6b1bde8bb8a03000000e382a2000000008100000000",
    "0000000000000000000000000000000000000000000000000000f00100000006000000",
    "e6b1bde8bb8a03000000e6b3a8",
);

fn hex_bytes(hex: &str) -> Vec<u8> {
    hex.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn request() -> Request<'static> {
    Request {
        op: Op::Key,
        sequence: 0x0102_0304_0506_0708,
        deadline: 2,
        fingerprint: 3,
        generation: 4,
        argument: 0xff53,
        modifiers: 5,
        permissions: 7,
        context: "駅",
        right: "へ",
    }
}

fn snapshot() -> Snapshot<'static> {
    let mut eligibility = [0; 32];
    eligibility[0] = 0x81;
    eligibility[31] = 0xf0;
    Snapshot {
        sequence: request().sequence,
        epoch: 2,
        generation: 3,
        processed_keys: 4,
        failed: false,
        flags: flag::SELECTING,
        selected: 4,
        count: 5,
        start: 4,
        mode: 1,
        ai: 2,
        persistence: 1,
        committed: "",
        preedit: "▼汽車",
        label: "ア",
        error: "",
        eligibility,
        candidates: vec![Candidate {
            text: "汽車",
            annotation: "注",
        }],
    }
}

#[test]
fn matches_cpp_wire_format_and_decoded_values() {
    let request_bytes = hex_bytes(CPP_REQUEST);
    assert_eq!(Request::decode(&request_bytes), Ok(request()));
    assert_eq!(request().encode().unwrap(), request_bytes);

    let snapshot_bytes = hex_bytes(CPP_SNAPSHOT);
    assert_eq!(Snapshot::decode(&snapshot_bytes, 4), Ok(snapshot()));
    assert_eq!(snapshot().encode().unwrap(), snapshot_bytes);
}

#[test]
fn rejects_truncated_and_trailing_data() {
    let mut request_bytes = request().encode().unwrap();
    let mut snapshot_bytes = snapshot().encode().unwrap();
    for end in 0..request_bytes.len() {
        assert!(Request::decode(&request_bytes[..end]).is_err());
    }
    for end in 0..snapshot_bytes.len() {
        assert!(Snapshot::decode(&snapshot_bytes[..end], 4).is_err());
    }
    request_bytes.push(0);
    snapshot_bytes.push(0);
    assert_eq!(Request::decode(&request_bytes), Err(Error::TrailingData));
    assert_eq!(
        Snapshot::decode(&snapshot_bytes, 4),
        Err(Error::TrailingData)
    );
}

#[test]
fn rejects_invalid_request_and_context() {
    let mut record = request();
    for permissions in [0, 8] {
        record.permissions = permissions;
        assert_eq!(
            Request::decode(&record.encode().unwrap()),
            Err(Error::InvalidPermissions),
        );
    }
    record.permissions = 1;
    let context = "k".repeat(CONTEXT_LIMIT + 1);
    record.context = &context[..CONTEXT_LIMIT];
    assert_eq!(
        Request::decode(&record.encode().unwrap()),
        Ok(record.clone())
    );
    record.context = &context;
    assert_eq!(
        Request::decode(&record.encode().unwrap()),
        Err(Error::InvalidPermissions),
    );

    let mut bytes = request().encode().unwrap();
    bytes[60] = 0;
    assert_eq!(Request::decode(&bytes), Err(Error::InvalidText));
    bytes[60] = 0xff;
    assert_eq!(Request::decode(&bytes), Err(Error::InvalidText));
    bytes[8] = 8;
    assert_eq!(Request::decode(&bytes), Err(Error::UnknownOperation));
    bytes[4] = 1;
    assert_eq!(Request::decode(&bytes), Err(Error::Version));
}

#[test]
fn rejects_invalid_snapshot_and_limits() {
    let mut record = snapshot();
    let bytes = record.encode().unwrap();
    assert_eq!(Snapshot::decode(&bytes, 0), Err(Error::InvalidView));

    let mut bad_status = bytes;
    bad_status[40] = 2;
    assert_eq!(Snapshot::decode(&bad_status, 4), Err(Error::InvalidStatus));

    record.flags = flag::RELOAD_DEFERRED;
    assert_eq!(
        Snapshot::decode(&record.encode().unwrap(), 4),
        Err(Error::InvalidDeferred),
    );
    record.candidates = vec![record.candidates[0]; CANDIDATE_PAGE_SIZE + 1];
    assert_eq!(
        Snapshot::decode(&record.encode().unwrap(), 4),
        Err(Error::CandidatePageLimit),
    );

    let max = "s".repeat(STRING_LIMIT);
    let oversized = "s".repeat(STRING_LIMIT + 1);
    record.label = &oversized;
    assert_eq!(record.encode(), Err(Error::StringLimit));
    record.label = &max;
    record.candidates = vec![
        Candidate {
            text: &max,
            annotation: &max,
        };
        CANDIDATE_PAGE_SIZE
    ];
    assert_eq!(record.encode(), Err(Error::FrameLimit));
    assert_eq!(
        Snapshot::decode(&vec![0; FRAME_LIMIT + 1], 4),
        Err(Error::FrameLimit),
    );
}

#[test]
fn eligibility_uses_the_legacy_bit_order() {
    let mut record = snapshot();
    record.eligibility = [0; 32];
    for (symbol, modifiers, index) in [
        (0x20, CONTROL, 0),
        (0x7e, CONTROL, 94),
        (0x20, CONTROL | SHIFT, 95),
        (0x7e, CONTROL | SHIFT, 189),
        (SPECIAL_KEYS[0], 0, 190),
        (SPECIAL_KEYS[9], SHIFT | CONTROL, 229),
    ] {
        assert!(!record.eligible(symbol, modifiers));
        record.eligibility[index / 8] = 1 << (index % 8);
        assert!(record.eligible(symbol, modifiers));
        record.eligibility[index / 8] = 0;
    }
    assert!(record.eligible(u32::from(b'a'), SHIFT));
    assert!(!record.eligible(u32::from(b'a'), 8));
    record.mode = ASCII_MODE;
    assert!(!record.eligible(u32::from(b'a'), SHIFT));
    assert!(is_ascii_passthrough(ASCII_MODE, u32::from(b'a'), SHIFT));
}

#[test]
fn batched_eligibility_visits_each_legacy_bit_once() {
    let mut calls = 0;
    let mut bits = [0; 32];
    fill_eligibility(&mut bits, |symbol, modifiers| {
        assert!(modifiers & CONTROL != 0 || SPECIAL_KEYS.contains(&symbol));
        calls += 1;
        true
    });
    assert_eq!(calls, 230);
    assert_eq!(bits[..28], [255; 28]);
    assert_eq!(bits[28], 63);
    assert_eq!(bits[29..], [0; 3]);
}

#[test]
fn rejects_unknown_modes_and_flags() {
    let mut record = snapshot();
    record.mode = MODE_COUNT - 1;
    assert!(Snapshot::decode(&record.encode().unwrap(), 4).is_ok());
    record.mode = MODE_COUNT;
    assert_eq!(
        Snapshot::decode(&record.encode().unwrap(), 4),
        Err(Error::InvalidView)
    );
    record.mode = 0;
    record.flags |= flag::ALL + 1;
    assert_eq!(
        Snapshot::decode(&record.encode().unwrap(), 4),
        Err(Error::InvalidView)
    );
}
