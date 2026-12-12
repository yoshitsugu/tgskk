//! Wire format shared by the Windows TSF client and broker.

use crate::{CANDIDATE_PAGE_SIZE, candidate_page_start};

const MAGIC: u32 = 0x3142_4754;
const VERSION: u32 = 2;
const FRAME_LIMIT: usize = 65_536;
const STRING_LIMIT: usize = 8_192;
const CONTEXT_LIMIT: usize = 4_096;

/// Snapshot flag bits. `TgskkBrokerSnapshotFlag` in
/// crates/tgskk-ffi/include/tgskk-broker-protocol.h holds the same values.
pub mod flag {
    pub const CONSUMED: u32 = 1;
    pub const MODE_CHANGED: u32 = 2;
    pub const SELECTING: u32 = 4;
    pub const ZENZ_APPLIED: u32 = 8;
    pub const LOOKUP_PENDING: u32 = 16;
    pub const RELOAD_DEFERRED: u32 = 32;
    pub(crate) const ALL: u32 =
        CONSUMED | MODE_CHANGED | SELECTING | ZENZ_APPLIED | LOOKUP_PENDING | RELOAD_DEFERRED;
}

/// Input-mode numbers on the wire and in `tgskk_session_set_mode` run from 0
/// to `MODE_COUNT - 1`; tgskk-ffi maps them to the input modes.
pub const MODE_COUNT: u32 = 5;
/// The mode number of direct ASCII input, the last mode.
pub const ASCII_MODE: u32 = MODE_COUNT - 1;

pub(crate) const SHIFT: u32 = 1;
/// Request permission bits: AI may read the supplied context, the network
/// may be used, and the request carries the current field's context.
pub const AI: u32 = 1;
pub const NETWORK: u32 = 2;
pub const ACTIVE: u32 = 4;
const CONTROL: u32 = 4;
const SPECIAL_KEYS: [u32; 10] = [
    0xff08, 0xff09, 0xff0d, 0xff1b, 0xff51, 0xff52, 0xff53, 0xff54, 0xff55, 0xff56,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    FrameLimit,
    StringLimit,
    InvalidText,
    Truncated,
    TrailingData,
    Version,
    UnknownOperation,
    InvalidPermissions,
    InvalidStatus,
    CandidatePageLimit,
    InvalidView,
    InvalidDeferred,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Op {
    Hello,
    Key,
    Choose,
    Select,
    Reset,
    Mode,
    Flush,
    Status,
}

impl Op {
    #[must_use]
    pub fn is_action(self) -> bool {
        matches!(
            self,
            Self::Key | Self::Choose | Self::Select | Self::Reset | Self::Mode
        )
    }
}

impl TryFrom<u32> for Op {
    type Error = Error;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Hello),
            1 => Ok(Self::Key),
            2 => Ok(Self::Choose),
            3 => Ok(Self::Select),
            4 => Ok(Self::Reset),
            5 => Ok(Self::Mode),
            6 => Ok(Self::Flush),
            7 => Ok(Self::Status),
            _ => Err(Error::UnknownOperation),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request<'a> {
    pub op: Op,
    pub sequence: u64,
    pub deadline: u64,
    pub fingerprint: u64,
    pub generation: u64,
    pub argument: u32,
    pub modifiers: u32,
    pub permissions: u32,
    pub context: &'a str,
    pub right: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Candidate<'a> {
    pub text: &'a str,
    pub annotation: &'a str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot<'a> {
    pub sequence: u64,
    pub epoch: u64,
    pub generation: u64,
    pub processed_keys: u64,
    pub failed: bool,
    pub flags: u32,
    pub selected: u32,
    pub count: u32,
    pub start: u32,
    pub mode: u32,
    pub ai: u32,
    pub persistence: u32,
    pub committed: &'a str,
    pub preedit: &'a str,
    pub label: &'a str,
    pub error: &'a str,
    pub eligibility: [u8; 32],
    pub candidates: Vec<Candidate<'a>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Eligibility {
    Unsupported,
    PlainAscii,
    Bit(usize),
}

fn eligibility(symbol: u32, modifiers: u32) -> Eligibility {
    if modifiers & !(SHIFT | CONTROL) != 0 {
        return Eligibility::Unsupported;
    }
    let shift = usize::from(modifiers & SHIFT != 0);
    let control = usize::from(modifiers & CONTROL != 0);
    if (0x20..=0x7e).contains(&symbol) {
        return if control == 0 {
            Eligibility::PlainAscii
        } else {
            Eligibility::Bit(95 * shift + (symbol - 0x20) as usize)
        };
    }
    SPECIAL_KEYS
        .iter()
        .position(|&key| key == symbol)
        .map_or(Eligibility::Unsupported, |index| {
            Eligibility::Bit(190 + index * 4 + control * 2 + shift)
        })
}

#[must_use]
pub fn is_ascii_passthrough(mode: u32, symbol: u32, modifiers: u32) -> bool {
    mode == ASCII_MODE && eligibility(symbol, modifiers) == Eligibility::PlainAscii
}

pub fn fill_eligibility(bits: &mut [u8; 32], mut may_process: impl FnMut(u32, u32) -> bool) {
    for modifiers in [0, SHIFT, CONTROL, SHIFT | CONTROL] {
        for symbol in (0x20..=0x7e).chain(SPECIAL_KEYS) {
            if let Eligibility::Bit(index) = eligibility(symbol, modifiers)
                && may_process(symbol, modifiers)
            {
                bits[index / 8] |= 1 << (index % 8);
            }
        }
    }
}

#[must_use]
pub fn is_eligible(mode: u32, bits: &[u8; 32], symbol: u32, modifiers: u32) -> bool {
    match eligibility(symbol, modifiers) {
        Eligibility::Unsupported => false,
        Eligibility::PlainAscii => mode != ASCII_MODE,
        Eligibility::Bit(index) => bits[index / 8] & (1 << (index % 8)) != 0,
    }
}

impl Request<'_> {
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        let mut writer = Writer::new();
        writer.u32(self.op as u32);
        for number in [
            self.sequence,
            self.deadline,
            self.fingerprint,
            self.generation,
        ] {
            writer.u64(number);
        }
        for number in [self.argument, self.modifiers, self.permissions] {
            writer.u32(number);
        }
        writer.string(self.context)?;
        writer.string(self.right)?;
        Ok(writer.0)
    }
}

impl<'a> Request<'a> {
    pub fn decode(bytes: &'a [u8]) -> Result<Self, Error> {
        let mut reader = Reader::new(bytes)?;
        let request = Self {
            op: reader.u32()?.try_into()?,
            sequence: reader.u64()?,
            deadline: reader.u64()?,
            fingerprint: reader.u64()?,
            generation: reader.u64()?,
            argument: reader.u32()?,
            modifiers: reader.u32()?,
            permissions: reader.u32()?,
            context: reader.string()?,
            right: reader.string()?,
        };
        reader.end()?;
        if request.permissions & !(AI | NETWORK | ACTIVE) != 0
            || request.context.len() > CONTEXT_LIMIT
            || request.right.len() > CONTEXT_LIMIT
            || (request.permissions & AI == 0
                && (!request.context.is_empty() || !request.right.is_empty()))
        {
            return Err(Error::InvalidPermissions);
        }
        Ok(request)
    }
}

impl Snapshot<'_> {
    #[must_use]
    pub fn eligible(&self, symbol: u32, modifiers: u32) -> bool {
        is_eligible(self.mode, &self.eligibility, symbol, modifiers)
    }

    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        let mut writer = Writer::new();
        for number in [
            self.sequence,
            self.epoch,
            self.generation,
            self.processed_keys,
        ] {
            writer.u64(number);
        }
        for number in [
            u32::from(self.failed),
            self.flags,
            self.selected,
            self.count,
            self.start,
            self.mode,
            self.ai,
            self.persistence,
        ] {
            writer.u32(number);
        }
        for string in [self.committed, self.preedit, self.label, self.error] {
            writer.string(string)?;
        }
        writer.0.extend_from_slice(&self.eligibility);
        writer.u32(u32::try_from(self.candidates.len()).map_err(|_| Error::FrameLimit)?);
        for candidate in &self.candidates {
            writer.string(candidate.text)?;
            writer.string(candidate.annotation)?;
        }
        Ok(writer.0)
    }
}

impl<'a> Snapshot<'a> {
    #[must_use]
    pub fn failure(sequence: u64, epoch: u64, error: &'a str) -> Self {
        Self {
            sequence,
            epoch,
            generation: 0,
            processed_keys: 0,
            failed: true,
            flags: 0,
            selected: 0,
            count: 0,
            start: 0,
            mode: 0,
            ai: 3,
            persistence: 0,
            committed: "",
            preedit: "",
            label: "",
            error,
            eligibility: [0; 32],
            candidates: Vec::new(),
        }
    }

    #[must_use]
    pub fn deferred(sequence: u64, epoch: u64) -> Self {
        Self {
            flags: flag::RELOAD_DEFERRED,
            ..Self::failure(sequence, epoch, "")
        }
    }

    pub fn decode(bytes: &'a [u8], inline_candidates: u32) -> Result<Self, Error> {
        let mut reader = Reader::new(bytes)?;
        let sequence = reader.u64()?;
        let epoch = reader.u64()?;
        let generation = reader.u64()?;
        let processed_keys = reader.u64()?;
        let failed = match reader.u32()? {
            0 => false,
            1 => true,
            _ => return Err(Error::InvalidStatus),
        };
        let mut snapshot = Self {
            sequence,
            epoch,
            generation,
            processed_keys,
            failed,
            flags: reader.u32()?,
            selected: reader.u32()?,
            count: reader.u32()?,
            start: reader.u32()?,
            mode: reader.u32()?,
            ai: reader.u32()?,
            persistence: reader.u32()?,
            committed: reader.string()?,
            preedit: reader.string()?,
            label: reader.string()?,
            error: reader.string()?,
            eligibility: reader.array()?,
            candidates: Vec::new(),
        };
        let page_count = usize::try_from(reader.u32()?).map_err(|_| Error::CandidatePageLimit)?;
        if page_count > CANDIDATE_PAGE_SIZE {
            return Err(Error::CandidatePageLimit);
        }
        snapshot.candidates.reserve_exact(page_count);
        for _ in 0..page_count {
            snapshot.candidates.push(Candidate {
                text: reader.string()?,
                annotation: reader.string()?,
            });
        }
        reader.end()?;
        snapshot.validate(inline_candidates)?;
        Ok(snapshot)
    }

    fn validate(&self, inline_candidates: u32) -> Result<(), Error> {
        if self.epoch == 0
            || self.flags & !flag::ALL != 0
            || self.mode >= MODE_COUNT
            || self.ai > 3
            || self.persistence > 3
            || self.count > 1_000_000
            || (self.count != 0 && self.selected >= self.count)
            || self.start > self.count
            || self.candidates.len() != CANDIDATE_PAGE_SIZE.min((self.count - self.start) as usize)
            || (self.flags & flag::SELECTING != 0
                && (self.count == 0
                    || self.start as usize
                        != candidate_page_start(
                            self.selected as usize,
                            inline_candidates as usize,
                            CANDIDATE_PAGE_SIZE,
                        )))
        {
            return Err(Error::InvalidView);
        }
        if self.flags & flag::RELOAD_DEFERRED != 0
            && (!self.failed
                || self.count != 0
                || !self.preedit.is_empty()
                || !self.committed.is_empty())
        {
            return Err(Error::InvalidDeferred);
        }
        Ok(())
    }
}

struct Writer(Vec<u8>);

impl Writer {
    fn new() -> Self {
        let mut writer = Self(Vec::new());
        writer.u32(MAGIC);
        writer.u32(VERSION);
        writer
    }

    fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn string(&mut self, value: &str) -> Result<(), Error> {
        let len = u32::try_from(value.len()).map_err(|_| Error::StringLimit)?;
        if value.len() > STRING_LIMIT {
            return Err(Error::StringLimit);
        }
        if value.as_bytes().contains(&0) {
            return Err(Error::InvalidText);
        }
        if self.0.len() + 4 + value.len() > FRAME_LIMIT {
            return Err(Error::FrameLimit);
        }
        self.u32(len);
        self.0.extend_from_slice(value.as_bytes());
        Ok(())
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.len() > FRAME_LIMIT {
            return Err(Error::FrameLimit);
        }
        let mut reader = Self(bytes);
        if reader.u32()? != MAGIC || reader.u32()? != VERSION {
            return Err(Error::Version);
        }
        Ok(reader)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let (value, rest) = self.0.split_first_chunk().ok_or(Error::Truncated)?;
        self.0 = rest;
        Ok(*value)
    }

    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn string(&mut self) -> Result<&'a str, Error> {
        let len = usize::try_from(self.u32()?).map_err(|_| Error::StringLimit)?;
        if len > STRING_LIMIT {
            return Err(Error::StringLimit);
        }
        let (value, rest) = self.0.split_at_checked(len).ok_or(Error::StringLimit)?;
        self.0 = rest;
        if value.contains(&0) {
            return Err(Error::InvalidText);
        }
        std::str::from_utf8(value).map_err(|_| Error::InvalidText)
    }

    fn end(self) -> Result<(), Error> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::TrailingData)
        }
    }
}

#[cfg(test)]
mod tests;
