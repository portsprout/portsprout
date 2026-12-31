//! The contents of the flash memory: partition table, images, stored settings,
//! what an installation writes in which order, and the map that shows it.
//! Nothing here touches a device.
use std::ops::Range;
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::device::Port;
use crate::secret::Secret;
use crate::service::{self, Service};

pub const SECTOR: u32 = 0x1000;
pub const BLOCK: u32 = 0x10000;
/// The part that holds bootloader, partition table and settings.
pub const HEAD: u32 = 0x20000;
/// The part that is examined. The layouts in use fit in it.
pub const SCAN: u32 = 0x40_0000;
pub const TABLE_OFFSET: u32 = 0x8000;
const TABLE_SIZE: usize = 0xc00;
const CHIP_ESP32C3: u16 = 5;
/// Length of the image header, the first segment header and the descriptor.
pub const DESCRIPTOR_END: usize = 32 + 256;

fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()))
}

fn blank(b: &[u8]) -> bool {
    b.iter().all(|&b| b == 0xff)
}

fn overlap(a: &Range<u32>, b: &Range<u32>) -> bool {
    a.start < b.end && b.start < a.end
}

/// `esp_rom_crc32_le(UINT32_MAX, ...)`
pub fn crc32(parts: &[&[u8]]) -> u32 {
    let mut crc = 0u32;
    for &b in parts.iter().copied().flatten() {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

#[derive(Clone, Debug, PartialEq)]
pub struct Partition {
    kind: u8,
    subtype: u8,
    offset: u32,
    size: u32,
}

impl Partition {
    pub fn range(&self) -> Range<u32> {
        self.offset..self.offset + self.size
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table(Vec<Partition>);

/// The partitions of a layout with two slots for updates.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub settings: Range<u32>,
    pub choice: Range<u32>,
    pub slots: [Range<u32>; 2],
}

impl Table {
    pub fn parse(b: &[u8]) -> Option<Self> {
        let mut parts = Vec::new();
        for e in b.as_chunks::<32>().0 {
            if e[..2] != [0xaa, 0x50] {
                break;
            }
            let (offset, size) = (u32_at(e, 4), u32_at(e, 8));
            offset.checked_add(size)?;
            parts.push(Partition {
                kind: e[2],
                subtype: e[3],
                offset,
                size,
            });
        }
        (!parts.is_empty()).then_some(Self(parts))
    }

    fn data(&self, subtype: u8) -> Option<Range<u32>> {
        let mut found = self
            .0
            .iter()
            .filter(|p| p.kind == 1 && p.subtype == subtype);
        let first = found.next()?;
        found.next().is_none().then(|| first.range())
    }

    /// `None` unless the table has the shape this tool can write: settings, the
    /// choice of the slot and exactly two aligned slots, without overlap.
    pub fn layout(&self) -> Option<Layout> {
        let apps: Vec<_> = self.0.iter().filter(|p| p.kind == 0).collect();
        let [a, b] = apps[..] else { return None };
        let layout = Layout {
            settings: self.data(2)?,
            choice: self.data(0)?,
            slots: [a.range(), b.range()],
        };
        let parts = [
            0..TABLE_OFFSET + SECTOR,
            layout.settings.clone(),
            layout.choice.clone(),
            a.range(),
            b.range(),
        ];
        let sound = (a.subtype, b.subtype) == (0x10, 0x11)
            && layout.settings.end <= HEAD
            && layout.choice.end <= HEAD
            && layout.choice.len() as u32 == 2 * SECTOR
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.start % SECTOR == 0 && p.end % SECTOR == 0)
            && layout.slots.iter().all(|s| s.start % BLOCK == 0)
            && (0..parts.len()).all(|i| (0..i).all(|j| !overlap(&parts[i], &parts[j])));
        sound.then_some(layout)
    }

    /// The settings of any layout, also of one that this tool cannot write.
    fn settings(&self) -> Option<Range<u32>> {
        let settings = self.data(2)?;
        let sound = !settings.is_empty()
            && settings.start >= TABLE_OFFSET + SECTOR
            && settings.end <= HEAD
            && settings.start % SECTOR == 0
            && settings.end % SECTOR == 0;
        let shared = self.0.iter().filter(|p| overlap(&p.range(), &settings));
        (sound && shared.count() == 1).then_some(settings)
    }

    /// The application partition the bootloader starts.
    pub fn starts(&self, head: &[u8]) -> Option<Range<u32>> {
        let mut slots: Vec<_> = self
            .0
            .iter()
            .filter(|p| p.kind == 0 && (0x10..0x20).contains(&p.subtype))
            .collect();
        slots.sort_by_key(|p| p.subtype);
        let choice = self
            .data(0)
            .and_then(|r| head.get(r.start as usize..r.end as usize))
            .and_then(Choice::read);
        let factory = self.0.iter().find(|p| p.kind == 0 && p.subtype == 0);
        match choice.and_then(|c| c.active()) {
            Some(seq) if !slots.is_empty() => Some(slots[(seq as usize - 1) % slots.len()].range()),
            _ => factory.or(slots.first().copied()).map(Partition::range),
        }
    }
}

/// The two entries that select the slot, as the ESP-IDF bootloader reads them.
struct Choice([Entry; 2]);

struct Entry {
    seq: u32,
    /// The checksum is right.
    sound: bool,
    /// The bootloader may start it.
    usable: bool,
}

impl Choice {
    fn read(b: &[u8]) -> Option<Self> {
        let entry = |at: usize| {
            let b = b.get(at..at + 32)?;
            let (seq, state) = (u32_at(b, 0), u32_at(b, 24));
            let sound = seq != 0 && seq != u32::MAX && u32_at(b, 28) == crc32(&[&b[..4]]);
            Some(Entry {
                seq,
                sound,
                // New (0), confirmed (2) or without a state. An unconfirmed
                // version (1) is given up at the next start.
                usable: sound && matches!(state, 0 | 2 | u32::MAX),
            })
        };
        Some(Self([entry(0)?, entry(SECTOR as usize)?]))
    }

    fn active(&self) -> Option<u32> {
        self.0.iter().filter(|e| e.usable).map(|e| e.seq).max()
    }

    /// Sector and contents that make `slot` the next to start. The entry that
    /// is in use stays, so an interruption leaves the old choice.
    fn select(&self, slot: usize) -> (u32, Vec<u8>) {
        let sound = self.0.iter().filter(|e| e.sound).map(|e| e.seq);
        let mut seq = sound.max().unwrap_or(0) + 1;
        if (seq as usize - 1) % 2 != slot {
            seq += 1;
        }
        let keep = self.active();
        let sector = u32::from(self.0[0].usable && Some(self.0[0].seq) == keep);
        let mut b = vec![0xff; SECTOR as usize];
        b[..4].copy_from_slice(&seq.to_le_bytes());
        let crc = crc32(&[&b[..4]]);
        b[28..32].copy_from_slice(&crc.to_le_bytes());
        (sector * SECTOR, b)
    }
}

/// The name and build in an application descriptor.
pub fn descriptor(image: &[u8]) -> Option<(String, String)> {
    let d = image.get(32..DESCRIPTOR_END)?;
    if image[0] != 0xe9 || u32_at(d, 0) != 0xabcd_5432 {
        return None;
    }
    let name = d[48..80].split(|&b| b == 0).next().unwrap_or_default();
    let build = d[144..148].iter().map(|b| format!("{b:02x}")).collect();
    Some((printable(name), build))
}

/// The version in the descriptor, and the security version and the options of the build
/// after it. See `firmware/air/main/update.c`.
fn release_data(image: &[u8]) -> (String, Option<u32>, Option<u32>) {
    let version = image[48..80].split(|&b| b == 0).next().unwrap_or_default();
    let after = |magic: &[u8], at: usize| {
        let b = image.get(at..at + 8)?;
        (b[..4] == *magic).then(|| u32_at(b, 4))
    };
    let security = after(b"PSPR", DESCRIPTOR_END);
    let options = security.and(after(b"PSPO", DESCRIPTOR_END + 8));
    (printable(version), security, options)
}

/// Text from a board or a file, without characters that control a terminal or change the
/// direction of the text around them.
pub fn printable(b: &[u8]) -> String {
    String::from_utf8_lossy(b)
        .chars()
        .map(|c| match c {
            '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' => '?',
            '\u{2066}'..='\u{2069}' => '?',
            c if c.is_control() => '?',
            c => c,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImageError {
    NotAnImage,
    OtherChip,
    Damaged,
    UnknownProgram,
    NoBootFiles,
    OtherLayout,
    TooLarge {
        size: u32,
        slot: u32,
    },
    FlashTooSmall {
        has: u32,
        needs: u32,
    },
    /// The board has settings of this service, and nobody agreed to erase them.
    OtherSettings(&'static Service),
}

/// Checks header, chip and hash. Returns the length that is in use.
fn check_image(b: &[u8]) -> Result<usize, ImageError> {
    if b.len() < 24 || b[0] != 0xe9 {
        return Err(ImageError::NotAnImage);
    }
    if u16::from_le_bytes([b[12], b[13]]) != CHIP_ESP32C3 {
        return Err(ImageError::OtherChip);
    }
    let mut end = 24usize;
    for _ in 0..b[1] {
        let size = b.get(end + 4..end + 8).ok_or(ImageError::Damaged)?;
        end = end
            .checked_add(8 + u32_at(size, 0) as usize)
            .filter(|&e| e < b.len())
            .ok_or(ImageError::Damaged)?;
    }
    // A checksum byte ends the next 16-byte line. The hash follows.
    end = (end + 16) / 16 * 16;
    let hash = b.get(end..end + 32).ok_or(ImageError::Damaged)?;
    if b[23] != 1 || Sha256::digest(&b[..end])[..] != *hash {
        return Err(ImageError::Damaged);
    }
    Ok(end + 32)
}

/// The files that a board without the layout of the firmware needs as well.
#[derive(Clone)]
pub struct Boot {
    bootloader: Arc<[u8]>,
    table: Arc<[u8]>,
    layout: Layout,
}

impl Boot {
    pub fn new(bootloader: &[u8], table: &[u8]) -> Result<Self, ImageError> {
        let end = check_image(bootloader)?;
        if end > TABLE_OFFSET as usize || table.len() > SECTOR as usize {
            return Err(ImageError::Damaged);
        }
        let layout = Table::parse(table)
            .and_then(|t| t.layout())
            .ok_or(ImageError::OtherLayout)?;
        Ok(Self {
            bootloader: bootloader[..end].into(),
            table: table.into(),
            layout,
        })
    }
}

#[derive(Clone)]
pub struct Release {
    pub service: &'static Service,
    pub build: String,
    pub version: String,
    /// `None` in an early image
    pub security: Option<u32>,
    pub options: Option<u32>,
    file: Arc<[u8]>,
    /// Without a signature that may follow
    len: usize,
    boot: Option<Boot>,
}

impl Release {
    pub fn new(image: &[u8], boot: Option<Boot>) -> Result<Self, ImageError> {
        let end = check_image(image)?;
        let (name, build) = descriptor(image).ok_or(ImageError::NotAnImage)?;
        let (version, security, options) = release_data(image);
        Ok(Self {
            service: service::by_project(&name).ok_or(ImageError::UnknownProgram)?,
            build,
            version,
            security,
            options,
            file: image.into(),
            len: end,
            boot,
        })
    }

    /// The whole file, as a board gets it over the network.
    pub fn file(&self) -> &[u8] {
        &self.file
    }

    pub fn size(&self) -> u32 {
        self.len as u32
    }

    /// The layout that `board` has after the installation.
    pub fn layout(&self, board: &Board) -> Option<Layout> {
        let own = self.boot.as_ref().map(|b| b.layout.clone());
        own.or_else(|| board.layout())
    }

    /// The blocks of the layout, for a map without a board.
    pub fn outline(&self) -> Option<Vec<Row>> {
        let boot = self.boot.as_ref()?;
        let blocks = |r: &Range<u32>, unit| vec![Cell::Empty; r.len().div_ceil(unit as usize)];
        let startup = (boot.bootloader.len() as u32).div_ceil(SECTOR) + 3;
        let row = |name, cells| Row {
            name,
            word: "",
            cells,
        };
        Some(vec![
            row("Startup", vec![Cell::Empty; startup as usize]),
            row("Settings", blocks(&boot.layout.settings, SECTOR)),
            row("Slot A", blocks(&boot.layout.slots[0], BLOCK)),
            row("Slot B", blocks(&boot.layout.slots[1], BLOCK)),
        ])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Program {
    Nothing,
    Portsprout {
        service: &'static Service,
        build: String,
    },
    /// Another program, with its name if it has one.
    Other(Option<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Settings {
    Empty,
    /// Written by Portsprout, with the name of the stored network.
    Portsprout(Option<String>),
    /// A sound store that another program wrote.
    Other,
    /// Not a store that Portsprout can open.
    Unreadable,
}

/// What a board says about itself in download mode.
#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    pub mac: String,
    pub revision: (u32, u32),
    pub flash: u32,
}

/// What is known about a connected board.
#[derive(Debug)]
pub struct Board {
    pub port: Port,
    pub chip: Chip,
    pub program: Program,
    /// The slot or partition of the program that starts.
    running: Option<Range<u32>>,
    /// The first [`HEAD`] bytes. They can hold a passphrase.
    head: Secret,
    /// Which blocks of 64 KB hold data.
    used: Vec<bool>,
}

impl Board {
    /// `app` reads the start of the application at an offset.
    pub fn new<E>(
        port: Port,
        chip: Chip,
        head: Secret,
        used: Vec<bool>,
        mut app: impl FnMut(u32) -> Result<Vec<u8>, E>,
    ) -> Result<Self, E> {
        let table = Table::parse(table_bytes(head.bytes()));
        let mut candidates = Vec::new();
        if let Some(t) = &table {
            candidates.extend(t.starts(head.bytes()));
            // The bootloader falls back to the other slot.
            candidates.extend(t.layout().map(|l| l.slots).into_iter().flatten());
        }
        let (mut program, mut running) = (Program::Nothing, None);
        for at in candidates.into_iter().filter(|r| r.end <= chip.flash) {
            let start = app(at.start)?;
            if start.first() != Some(&0xe9) {
                continue;
            }
            program = match descriptor(&start) {
                Some((name, build)) => match service::by_project(&name) {
                    Some(service) => Program::Portsprout { service, build },
                    None => Program::Other((!name.is_empty()).then_some(name)),
                },
                None => Program::Other(None),
            };
            running = Some(at);
            break;
        }
        Ok(Self {
            port,
            chip,
            program,
            running,
            head,
            used,
        })
    }

    fn layout(&self) -> Option<Layout> {
        Table::parse(table_bytes(self.head.bytes()))?.layout()
    }

    fn sectors_blank(&self, range: Range<u32>) -> bool {
        self.head
            .bytes()
            .get(range.start as usize..range.end as usize)
            .is_some_and(blank)
    }

    fn holds(&self, offset: u32, data: &[u8]) -> bool {
        let at = offset as usize;
        self.head.bytes().get(at..at + data.len()) == Some(data)
    }

    /// The settings, and the services that have keys in them.
    fn stored(&self, r: &Range<u32>) -> (Settings, Vec<&'static Service>) {
        let store = self
            .head
            .bytes()
            .get(r.start as usize..r.end as usize)
            .unwrap_or_default();
        let (settings, keys) = read_settings(store);
        match settings {
            Settings::Other if self.service().is_some() => (Settings::Portsprout(None), keys),
            _ => (settings, keys),
        }
    }

    /// The contents of the settings area of `layout`.
    pub fn settings(&self, layout: &Layout) -> Settings {
        self.stored(&layout.settings).0
    }

    /// The settings area in the layout of the board, what it contains and the services
    /// that have keys in it.
    pub fn own_settings(&self) -> Option<(Range<u32>, Settings, Vec<&'static Service>)> {
        let area = Table::parse(table_bytes(self.head.bytes()))?.settings()?;
        let (settings, keys) = self.stored(&area);
        Some((area, settings, keys))
    }

    pub fn service(&self) -> Option<&'static Service> {
        match self.program {
            Program::Portsprout { service, .. } => Some(service),
            _ => None,
        }
    }

    /// Another service than `wanted` to which the settings belong. A board has the
    /// identity of one service, and `wanted` would find a network without its own
    /// configuration.
    pub fn other_service(&self, layout: &Layout, wanted: &Service) -> Option<&'static Service> {
        let (settings, keys) = self.stored(&layout.settings);
        let network = matches!(settings, Settings::Portsprout(Some(_)));
        match self.service() {
            Some(runs) if runs != wanted => {
                let used = network || !keys.is_empty() || settings == Settings::Unreadable;
                used.then_some(runs)
            }
            _ if matches!(settings, Settings::Portsprout(_)) && !keys.contains(&wanted) => {
                keys.first().copied()
            }
            _ => None,
        }
    }

    /// The settings contain keys of a service.
    pub fn holds_keys(&self, layout: &Layout) -> bool {
        !self.stored(&layout.settings).1.is_empty()
    }

    pub fn is_blank(&self) -> bool {
        self.used.iter().all(|used| !used)
    }
}

fn table_bytes(head: &[u8]) -> &[u8] {
    let at = TABLE_OFFSET as usize;
    head.get(at..at + TABLE_SIZE).unwrap_or_default()
}

/// Reads the state of a settings store (ESP-IDF NVS), the network name in it and
/// which services have keys there. Neither the passphrase nor a key is copied.
fn read_settings(store: &[u8]) -> (Settings, Vec<&'static Service>) {
    const ENTRY: usize = 32;
    let mut pages = Vec::new();
    for page in store.as_chunks::<{ SECTOR as usize }>().0 {
        if blank(page) {
            continue;
        }
        let state = u32_at(page, 0);
        let sound = matches!(state, 0xffff_fffe | 0xffff_fffc | 0xffff_fff8)
            && page[8] >= 0xfe
            && u32_at(page, 28) == crc32(&[&page[4..28]]);
        if !sound {
            return (Settings::Unreadable, Vec::new());
        }
        pages.push((u32_at(page, 4), page));
    }
    if pages.is_empty() {
        return (Settings::Empty, Vec::new());
    }
    pages.sort_by_key(|p| p.0);
    let mut items = Vec::new();
    for (_, page) in pages {
        let mut i = 0;
        while i < 126 {
            let e = &page[64 + i * ENTRY..][..ENTRY];
            let written = page[32 + i / 4] >> (i % 4 * 2) & 3 == 2;
            let sound = u32_at(e, 4) == crc32(&[&e[..4], &e[8..]]);
            if written && sound {
                let span = usize::from(e[2]).clamp(1, 126 - i);
                items.push((e, &page[64 + (i + 1) * ENTRY..][..(span - 1) * ENTRY]));
                i += span;
            } else {
                i += 1;
            }
        }
    }
    let key = |e: &[u8], name: &[u8]| e[8..24].starts_with(name) && e[8 + name.len()] == 0;
    let space = |name: &str| {
        let names = |e: &[u8]| e[0] == 0 && e[1] == 0x01 && key(e, name.as_bytes());
        items.iter().find(|(e, _)| names(e)).map(|(e, _)| e[24])
    };
    // The name of a space stays when its entries are erased.
    let used = |name| space(name).is_some_and(|s| items.iter().any(|(e, _)| e[0] == s));
    let keys = service::SERVICES.iter().filter(|s| used(s.keys)).collect();
    let Some(space) = space("air") else {
        return (Settings::Other, keys);
    };
    let name = items
        .iter()
        .rev()
        .find(|(e, _)| e[0] == space && matches!(e[1], 0x41 | 0x42) && key(e, b"wifi"))
        .and_then(|(_, data)| {
            let (&n, rest) = data.split_first()?;
            rest.get(..n.into()).filter(|s| !s.is_empty())
        });
    (Settings::Portsprout(name.map(printable)), keys)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Area {
    Slot(usize),
    Settings,
    Startup,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub area: Area,
    pub offset: u32,
    pub size: u32,
    /// The bytes to write, or `None` to erase `size` bytes.
    pub data: Option<Vec<u8>>,
}

impl Step {
    fn range(&self) -> Range<u32> {
        self.offset..self.offset + self.size.next_multiple_of(SECTOR)
    }
}

/// What an installation changes, in this order: the slot that is not in use,
/// then settings that the user chose to erase, then the startup area with the
/// choice of the slot as the very last. Until the slot is complete, nothing
/// that a previous Portsprout version needs has changed.
#[derive(Clone, Debug)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub target: usize,
    pub service: &'static Service,
    pub image: u32,
    layout: Layout,
    /// The previous version stays in the other slot.
    pub keeps_previous: bool,
}

impl Plan {
    pub fn new(board: &Board, release: &Release, erase: bool) -> Result<Self, ImageError> {
        let current = board.layout();
        let boot = release.boot.as_ref();
        let layout = match (boot, &current) {
            (Some(b), _) => b.layout.clone(),
            (None, Some(l)) => l.clone(),
            (None, None) => return Err(ImageError::NoBootFiles),
        };
        if let Some(other) = board
            .other_service(&layout, release.service)
            .filter(|_| !erase)
        {
            return Err(ImageError::OtherSettings(other));
        }
        let same = current.as_ref() == Some(&layout);
        let end = layout.slots.iter().map(|s| s.end).max().unwrap_or(0);
        if end > board.chip.flash {
            return Err(ImageError::FlashTooSmall {
                has: board.chip.flash,
                needs: end.next_power_of_two(),
            });
        }
        let running = board
            .running
            .as_ref()
            .filter(|_| same)
            .and_then(|r| layout.slots.iter().position(|s| s == r));
        let target = usize::from(running == Some(0));
        let slot = &layout.slots[target];
        if release.size() > slot.len() as u32 {
            return Err(ImageError::TooLarge {
                size: release.size(),
                slot: slot.len() as u32,
            });
        }

        let mut steps: Vec<Step> = Vec::new();
        let mut write = |area, offset, data: &[u8], unit: u32| {
            for (i, part) in data.chunks(unit as usize).enumerate() {
                steps.push(Step {
                    area,
                    offset: offset + i as u32 * unit,
                    size: part.len() as u32,
                    data: Some(part.to_vec()),
                });
            }
        };
        write(
            Area::Slot(target),
            slot.start,
            &release.file[..release.len],
            BLOCK,
        );
        if let Some(boot) = boot {
            if !board.holds(0, &boot.bootloader) {
                write(Area::Startup, 0, &boot.bootloader, SECTOR);
            }
            if !board.holds(TABLE_OFFSET, &boot.table) {
                write(Area::Startup, TABLE_OFFSET, &boot.table, SECTOR);
            }
        }
        let choice = &layout.choice;
        let current = &board.head.bytes()[choice.start as usize..choice.end as usize];
        match Choice::read(current).filter(|_| same) {
            Some(c) => {
                let (at, entry) = c.select(target);
                write(Area::Startup, choice.start + at, &entry, SECTOR);
            }
            // Without a choice the bootloader starts slot A.
            None => {
                let erased = vec![0xff; choice.len()];
                write(Area::Startup, choice.start, &erased, SECTOR);
            }
        }
        if erase {
            let at = steps
                .iter()
                .position(|s| s.area == Area::Startup)
                .unwrap_or(steps.len());
            let settings = Step {
                area: Area::Settings,
                offset: layout.settings.start,
                size: layout.settings.len() as u32,
                data: None,
            };
            steps.insert(at, settings);
        }
        // The claims "settings are intact" and "the previous version stays".
        let previous = running.map(|r| &layout.slots[r]);
        assert!(steps.iter().all(|s| {
            (s.area == Area::Settings || !overlap(&s.range(), &layout.settings))
                && previous.is_none_or(|p| !overlap(&s.range(), p))
        }));
        Ok(Self {
            steps,
            target,
            service: release.service,
            image: release.size(),
            keeps_previous: previous.is_some(),
            layout,
        })
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// Bytes of the slot that the first `done` steps wrote.
    pub fn written(&self, done: usize) -> u32 {
        self.steps[..done]
            .iter()
            .filter(|s| matches!(s.area, Area::Slot(_)))
            .map(|s| s.size)
            .sum()
    }

    /// No step up to and including the one after `done`, which can have begun,
    /// changed `area`.
    fn untouched(&self, done: usize, area: Area) -> bool {
        let begun = self.steps.len().min(done + 1);
        self.steps[..begun].iter().all(|s| s.area != area)
    }

    /// The previous version starts if the installation ends after `done` steps.
    pub fn previous_starts(&self, done: usize) -> bool {
        self.keeps_previous && self.untouched(done, Area::Startup)
    }

    pub fn settings_intact(&self, done: usize) -> bool {
        self.untouched(done, Area::Settings)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cell {
    Empty,
    Kept,
    Planned,
    Written,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: &'static str,
    pub word: &'static str,
    pub cells: Vec<Cell>,
}

/// How far an installation has come.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub done: usize,
    pub failed: bool,
    /// The new program has started and uses the settings area itself.
    pub started: bool,
}

/// The map of the flash, one row per area. Every cell follows from what was
/// read from the board and from the steps of the plan.
pub fn map(
    board: &Board,
    release: Option<&Release>,
    plan: Option<&Plan>,
    progress: Progress,
) -> Option<Vec<Row>> {
    let boot = release.and_then(|r| r.boot.as_ref());
    let layout = match (plan, boot) {
        (Some(p), _) => p.layout.clone(),
        (None, Some(b)) => b.layout.clone(),
        (None, None) => board.layout()?,
    };
    let steps = plan.map_or(&[][..], |p| &p.steps);
    let cell = |r: Range<u32>, filled: bool| {
        let mut state = if filled { Cell::Kept } else { Cell::Empty };
        for (i, s) in steps.iter().enumerate() {
            if overlap(&s.range(), &r) {
                state = match s.data {
                    _ if i >= progress.done => return Cell::Planned,
                    Some(_) => Cell::Written,
                    None => Cell::Empty,
                };
            }
        }
        state
    };
    let word = |area: Area, cells: &[Cell]| {
        let mut own = steps.iter().enumerate().filter(|(_, s)| s.area == area);
        let failed = progress.failed && steps.get(progress.done).is_some_and(|s| s.area == area);
        if failed {
            "failed"
        } else if own.clone().next().is_none() {
            let held = cells.contains(&Cell::Kept);
            if held { "keep" } else { "empty" }
        } else {
            let left = own.any(|(i, _)| i >= progress.done);
            match (area, left) {
                (Area::Settings, true) => "erase",
                (Area::Settings, false) => "empty",
                (_, true) => "write",
                (_, false) => "done",
            }
        }
    };
    let sectors = |r: Range<u32>| {
        r.step_by(SECTOR as usize)
            .map(|at| at..at + SECTOR)
            .map(|r| cell(r.clone(), !board.sectors_blank(r)))
            .collect::<Vec<_>>()
    };

    let bootloader = boot.map_or_else(
        || check_image(&board.head.bytes()[..TABLE_OFFSET as usize]).unwrap_or(0),
        |b| b.bootloader.len(),
    );
    let mut startup = sectors(0..(bootloader as u32).next_multiple_of(SECTOR));
    startup.extend(sectors(TABLE_OFFSET..TABLE_OFFSET + SECTOR));
    startup.extend(sectors(layout.choice.clone()));
    let mut rows = vec![Row {
        name: "Startup",
        word: word(Area::Startup, &startup),
        cells: startup,
    }];

    let mut settings = sectors(layout.settings.clone());
    let mut settings_word = word(Area::Settings, &settings);
    if progress.started && settings_word == "empty" {
        // The board now keeps a new identity and network here.
        settings.fill(Cell::Kept);
        settings_word = "new";
    }
    rows.push(Row {
        name: "Settings",
        word: settings_word,
        cells: settings,
    });

    for (i, slot) in layout.slots.iter().enumerate() {
        let cells: Vec<_> = slot
            .clone()
            .step_by(BLOCK as usize)
            .map(|at| {
                let used = board.used.get((at / BLOCK) as usize);
                cell(at..(at + BLOCK).min(slot.end), used.is_none_or(|u| *u))
            })
            .collect();
        let mut word = word(Area::Slot(i), &cells);
        if word == "keep" && plan.is_some_and(|p| p.keeps_previous) {
            word = "old";
        }
        rows.push(Row {
            name: ["Slot A", "Slot B"][i],
            word,
            cells,
        });
    }
    Some(rows)
}
