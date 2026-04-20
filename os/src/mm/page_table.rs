//! Implementation of [`PageTableEntry`] and [`PageTable`].
use crate::config::{ PAGE_SIZE, VIRTUAL_MEMORY_SIZE };
use super::{
    check_ptr_validsv39,
    frame_alloc,
    FrameTracker,
    PhysAddr,
    PhysPageNum,
    VirtAddr,
    VirtPageNum,
    StepByOne,
};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use bitflags::*;
use core::cmp::min;

bitflags! {
    /// page table entry flags
    pub struct PTEFlags: u8 {
        const V = 1 << 0;
        const R = 1 << 1;
        const W = 1 << 2;
        const X = 1 << 3;
        const U = 1 << 4;
        const G = 1 << 5;
        const A = 1 << 6;
        const D = 1 << 7;
    }
}

#[derive(Copy, Clone)]
#[repr(C)]
/// page table entry structure
pub struct PageTableEntry {
    /// bits of page table entry
    pub bits: usize,
}

impl PageTableEntry {
    /// Create a new page table entry
    pub fn new(ppn: PhysPageNum, flags: PTEFlags) -> Self {
        PageTableEntry {
            bits: (ppn.0 << 10) | (flags.bits as usize),
        }
    }
    /// Create an empty page table entry
    pub fn empty() -> Self {
        PageTableEntry { bits: 0 }
    }
    /// Get the physical page number from the page table entry
    pub fn ppn(&self) -> PhysPageNum {
        ((self.bits >> 10) & ((1usize << 44) - 1)).into()
    }
    /// Get the flags from the page table entry
    pub fn flags(&self) -> PTEFlags {
        PTEFlags::from_bits(self.bits as u8).unwrap()
    }
    /// The page pointered by page table entry is valid?
    pub fn is_valid(&self) -> bool {
        (self.flags() & PTEFlags::V) != PTEFlags::empty()
    }
    /// The page pointered by page table entry is readable?
    pub fn readable(&self) -> bool {
        (self.flags() & PTEFlags::R) != PTEFlags::empty()
    }
    /// The page pointered by page table entry is writable?
    pub fn writable(&self) -> bool {
        (self.flags() & PTEFlags::W) != PTEFlags::empty()
    }
    /// The page pointered by page table entry is executable?
    pub fn executable(&self) -> bool {
        (self.flags() & PTEFlags::X) != PTEFlags::empty()
    }
}

/// page table structure
pub struct PageTable {
    root_ppn: PhysPageNum,
    frames: Vec<FrameTracker>,
}

/// Assume that it won't oom when creating/mapping.
impl PageTable {
    /// Create a new page table
    pub fn new() -> Self {
        let frame = frame_alloc().unwrap();
        PageTable {
            root_ppn: frame.ppn,
            frames: vec![frame],
        }
    }
    /// Temporarily used to get arguments from user space.
    pub fn from_token(satp: usize) -> Self {
        Self {
            root_ppn: PhysPageNum::from(satp & ((1usize << 44) - 1)),
            frames: Vec::new(),
        }
    }
    /// Find PageTableEntry by VirtPageNum, create a frame for a 4KB page table if not exist
    fn find_pte_create(&mut self, vpn: VirtPageNum) -> Option<&mut PageTableEntry> {
        let idxs = vpn.indexes();
        let mut ppn = self.root_ppn;
        let mut result: Option<&mut PageTableEntry> = None;
        for (i, idx) in idxs.iter().enumerate() {
            let pte = &mut ppn.get_pte_array()[*idx];
            if i == 2 {
                result = Some(pte);
                break;
            }
            if !pte.is_valid() {
                let frame = frame_alloc().unwrap();
                *pte = PageTableEntry::new(frame.ppn, PTEFlags::V);
                self.frames.push(frame);
            }
            ppn = pte.ppn();
        }
        result
    }
    /// Find PageTableEntry by VirtPageNum
    /// ## Note
    /// If the page table entry is not valid during the search, return None directly without continuing to search the lower level page table entries.
    fn find_pte(&self, vpn: VirtPageNum) -> Option<&mut PageTableEntry> {
        let idxs = vpn.indexes();
        let mut ppn = self.root_ppn;
        let mut result: Option<&mut PageTableEntry> = None;
        for (i, idx) in idxs.iter().enumerate() {
            let pte = &mut ppn.get_pte_array()[*idx];
            if !pte.is_valid() {
                return None;
            }
            if i == 2 {
                result = Some(pte);
                break;
            }
            ppn = pte.ppn();
        }
        result
    }
    /// set the map between virtual page number and physical page number
    #[allow(unused)]
    pub fn map(&mut self, vpn: VirtPageNum, ppn: PhysPageNum, flags: PTEFlags) {
        let pte = self.find_pte_create(vpn).unwrap();
        assert!(!pte.is_valid(), "vpn {:?} is mapped before mapping", vpn);
        *pte = PageTableEntry::new(ppn, flags | PTEFlags::V);
    }
    /// remove the map between virtual page number and physical page number
    #[allow(unused)]
    pub fn unmap(&mut self, vpn: VirtPageNum) {
        let pte = self.find_pte(vpn).unwrap();
        assert!(pte.is_valid(), "vpn {:?} is invalid before unmapping", vpn);
        *pte = PageTableEntry::empty();
    }
    /// get the page table entry from the virtual page number
    pub fn translate(&self, vpn: VirtPageNum) -> Option<PageTableEntry> {
        self.find_pte(vpn).map(|pte| *pte)
    }
    /// get the physical address from the virtual address
    pub fn translate_va(&self, va: VirtAddr) -> Option<PhysAddr> {
        self.find_pte(va.clone().floor()).map(|pte| {
            let aligned_pa: PhysAddr = pte.ppn().into();
            let offset = va.page_offset();
            let aligned_pa_usize: usize = aligned_pa.into();
            (aligned_pa_usize + offset).into()
        })
    }
    /// get the token from the page table
    pub fn token(&self) -> usize {
        (8usize << 60) | self.root_ppn.0
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum UserBufferMutAccess {
    Read,
    Write,
}

fn check_user_pte_access(pte: PageTableEntry, access: UserBufferMutAccess) -> bool {
    if !pte.is_valid() {
        return false;
    }
    let flags = pte.flags();
    if !flags.contains(PTEFlags::U) {
        return false;
    }
    match access {
        UserBufferMutAccess::Read => flags.contains(PTEFlags::R),
        UserBufferMutAccess::Write => flags.contains(PTEFlags::W),
    }
}

fn validate_user_range(ptr: usize, len: usize) -> Option<(usize, usize)> {
    if ptr == 0 || !check_ptr_validsv39(ptr) || len > VIRTUAL_MEMORY_SIZE {
        return None;
    }
    if len == 0 {
        return Some((ptr, ptr));
    }

    let end = ptr.checked_add(len)?;
    if !check_ptr_validsv39(end - 1) {
        return None;
    }
    Some((ptr, end))
}

fn for_each_user_page_chunk<F>(
    page_table: &PageTable,
    start: usize,
    end: usize,
    access: UserBufferMutAccess,
    mut f: F
) -> Option<()>
    where F: FnMut(&'static mut [u8]) -> Option<()>
{
    let mut current = start;
    while current < end {
        let start_va = VirtAddr::from(current);
        let mut vpn = start_va.floor();
        let pte = page_table.translate(vpn)?;
        if !check_user_pte_access(pte, access) {
            return None;
        }

        let ppn = pte.ppn();
        vpn.step();
        let mut end_va: VirtAddr = vpn.into();
        end_va = end_va.min(VirtAddr::from(end));

        let l = start_va.page_offset();
        let r = if end_va.page_offset() == 0 { PAGE_SIZE } else { end_va.page_offset() };
        f(&mut ppn.get_bytes_array()[l..r])?;
        current = end_va.into();
    }
    Some(())
}

fn translated_byte_buffer_inner(
    token: usize,
    ptr: usize,
    len: usize,
    access: UserBufferMutAccess
) -> Option<Vec<&'static mut [u8]>> {
    let (start, end) = validate_user_range(ptr, len)?;
    if start == end {
        return Some(Vec::new());
    }

    let page_table = PageTable::from_token(token);
    let mut v = Vec::new();

    for_each_user_page_chunk(&page_table, start, end, access, |chunk| {
        v.push(chunk);
        Some(())
    })?;

    Some(v)
}

/// Translate&Copy a ptr[u8] array with LENGTH len to a u8 Vec through page table for read access
pub fn translated_byte_buffer(
    token: usize,
    ptr: *const u8,
    len: usize
) -> Option<Vec<&'static [u8]>> {
    translated_byte_buffer_inner(token, ptr as usize, len, UserBufferMutAccess::Read).map(|buffers| {
        buffers
            .into_iter()
            .map(|s| &*s as &'static [u8])
            .collect()
    })
}

/// Translate&Copy a ptr[u8] array with LENGTH len to a mutable u8 Vec through page table for write access
pub fn translated_byte_buffer_mut(
    token: usize,
    ptr: *const u8,
    len: usize
) -> Option<Vec<&'static mut [u8]>> {
    translated_byte_buffer_inner(token, ptr as usize, len, UserBufferMutAccess::Write)
}

/// Translate&Copy a ptr[u8] array with LENGTH len to a mutable u8 Vec through page table for write access, and copy data to the buffer
pub fn copy_to_user(token: usize, dst: *mut u8, src: &[u8]) -> Option<()> {
    let mut buffers = translated_byte_buffer_mut(token, dst as *const u8, src.len())?;
    let mut offset = 0usize;

    for buffer in buffers.iter_mut() {
        if offset >= src.len() {
            break;
        }
        let n = min(buffer.len(), src.len() - offset);
        buffer[..n].copy_from_slice(&src[offset..offset + n]);
        offset += n;
    }

    if offset == src.len() { Some(()) } else { None }
}

/// Translate&Copy a ptr[u8] array with LENGTH len to a mutable u8 Vec through page table for write access, and copy data to the buffer, for multiple parts of data
pub fn copy_to_user_parts(token: usize, dst: *mut u8, parts: &[&[u8]]) -> Option<()> {
    let total_len: usize = parts.iter().map(|p| p.len()).sum();
    let mut buffers = translated_byte_buffer_mut(token, dst as *const u8, total_len)?;

    let mut part_idx = 0usize;
    let mut part_off = 0usize;

    for buffer in buffers.iter_mut() {
        let mut buf_off = 0usize;

        while buf_off < buffer.len() {
            if part_idx >= parts.len() {
                return None;
            }

            let part = parts[part_idx];
            let remain_buf = buffer.len() - buf_off;
            let remain_part = part.len() - part_off;
            let n = min(remain_buf, remain_part);

            buffer[buf_off..buf_off + n].copy_from_slice(&part[part_off..part_off + n]);

            buf_off += n;
            part_off += n;

            if part_off == part.len() {
                part_idx += 1;
                part_off = 0;
            }
        }
    }

    if part_idx == parts.len() && part_off == 0 { Some(()) } else { None }
}

/// Translate&Copy a ptr[u8] array end with `\0` to a `String` Vec through page table
pub fn translated_str(token: usize, ptr: *const u8) -> Option<String> {
    let mut start = ptr as usize;
    if validate_user_range(start, 1).is_none() {
        return None;
    }

    let page_table = PageTable::from_token(token);
    let mut string = String::new();
    let mut scanned = 0usize;

    loop {
        if scanned >= VIRTUAL_MEMORY_SIZE {
            return None;
        }

        let start_va = VirtAddr::from(start);
        let mut vpn = start_va.floor();
        let pte = page_table.translate(vpn)?;
        if !check_user_pte_access(pte, UserBufferMutAccess::Read) {
            return None;
        }

        let ppn = pte.ppn();
        vpn.step();
        let next_page_va: VirtAddr = vpn.into();
        let mut chunk = &ppn.get_bytes_array()[start_va.page_offset()..];

        let remain = VIRTUAL_MEMORY_SIZE - scanned;
        if chunk.len() > remain {
            chunk = &chunk[..remain];
        }

        if let Some(pos) = chunk.iter().position(|&b| b == 0) {
            for &b in &chunk[..pos] {
                string.push(b as char);
            }
            return Some(string);
        } else {
            for &b in chunk {
                string.push(b as char);
            }
            scanned = scanned.checked_add(chunk.len())?;
            start = next_page_va.into();
            if !check_ptr_validsv39(start) {
                return None;
            }
        }
    }
}

/// Translate a ptr[u8] array through page table and return a mutable reference of T
pub fn translated_refmut<T>(token: usize, ptr: *mut T) -> Option<&'static mut T> {
    //trace!("into translated_refmut!");
    let va = ptr as usize;
    if va % core::mem::align_of::<T>() != 0 {
        return None;
    }

    let size = core::mem::size_of::<T>();
    let (start, end) = validate_user_range(va, size.max(1))?;
    let page_table = PageTable::from_token(token);

    if end > start {
        let start_vpn = VirtAddr::from(start).floor();
        let end_vpn = VirtAddr::from(end - 1).floor();
        if start_vpn != end_vpn {
            return None;
        }
    }

    let pte = page_table.translate(VirtAddr::from(start).floor())?;
    if !check_user_pte_access(pte, UserBufferMutAccess::Write) {
        return None;
    }

    //trace!("translated_refmut: before translate_va");
    Some(page_table.translate_va(VirtAddr::from(start))?.get_mut())
}

/// An abstraction over a buffer passed from user space to kernel space
pub struct UserBufferMut {
    /// A list of buffers
    pub buffers: Vec<&'static mut [u8]>,
}

impl UserBufferMut {
    /// Constuct UserBufferMut
    pub fn new(buffers: Vec<&'static mut [u8]>) -> Self {
        Self { buffers }
    }
    /// Get the length of the buffer
    pub fn len(&self) -> usize {
        let mut total: usize = 0;
        for b in self.buffers.iter() {
            total += b.len();
        }
        total
    }
}

impl IntoIterator for UserBufferMut {
    type Item = *mut u8;
    type IntoIter = UserBufferMutIterator;
    fn into_iter(self) -> Self::IntoIter {
        UserBufferMutIterator {
            buffers: self.buffers,
            current_buffer: 0,
            current_idx: 0,
        }
    }
}

/// An iterator over a UserBufferMut
pub struct UserBufferMutIterator {
    buffers: Vec<&'static mut [u8]>,
    current_buffer: usize,
    current_idx: usize,
}

impl Iterator for UserBufferMutIterator {
    type Item = *mut u8;
    fn next(&mut self) -> Option<Self::Item> {
        if self.current_buffer >= self.buffers.len() {
            None
        } else {
            let r = &mut self.buffers[self.current_buffer][self.current_idx] as *mut _;
            if self.current_idx + 1 == self.buffers[self.current_buffer].len() {
                self.current_idx = 0;
                self.current_buffer += 1;
            } else {
                self.current_idx += 1;
            }
            Some(r)
        }
    }
}

/// An abstraction over a buffer passed from user space to kernel space for read access
pub struct UserBuffer {
    /// A list of buffers
    pub buffers: Vec<&'static [u8]>,
}

impl UserBuffer {
    /// Constuct UserBuffer
    pub fn new(buffers: Vec<&'static [u8]>) -> Self {
        Self { buffers }
    }
    /// Get the length of the buffer
    pub fn len(&self) -> usize {
        let mut total: usize = 0;
        for b in self.buffers.iter() {
            total += b.len();
        }
        total
    }
}

impl IntoIterator for UserBuffer {
    type Item = *const u8;
    type IntoIter = UserBufferIterator;
    fn into_iter(self) -> Self::IntoIter {
        UserBufferIterator {
            buffers: self.buffers,
            current_buffer: 0,
            current_idx: 0,
        }
    }
}

/// An iterator over a UserBuffer
pub struct UserBufferIterator {
    buffers: Vec<&'static [u8]>,
    current_buffer: usize,
    current_idx: usize,
}

impl Iterator for UserBufferIterator {
    type Item = *const u8;
    fn next(&mut self) -> Option<Self::Item> {
        if self.current_buffer >= self.buffers.len() {
            None
        } else {
            let r = &self.buffers[self.current_buffer][self.current_idx] as *const _;
            if self.current_idx + 1 == self.buffers[self.current_buffer].len() {
                self.current_idx = 0;
                self.current_buffer += 1;
            } else {
                self.current_idx += 1;
            }
            Some(r)
        }
    }
}