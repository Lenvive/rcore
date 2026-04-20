use super::{BlockDevice, BLOCK_SZ};
use alloc::sync::Arc;
use lazy_static::*;
use spin::Mutex;
/// Cached block inside memory
pub struct BlockCache {
    /// cached block data
    cache: [u8; BLOCK_SZ],
    /// underlying block id
    block_id: usize,
    /// underlying block device
    block_device: Arc<dyn BlockDevice>,
    /// whether the block is dirty
    modified: bool,
}

impl BlockCache {
    /// Load a new BlockCache from disk.
    pub fn new(block_id: usize, block_device: Arc<dyn BlockDevice>) -> Self {
        let mut cache = [0u8; BLOCK_SZ];
        block_device.read_block(block_id, &mut cache);
        Self {
            cache,
            block_id,
            block_device,
            modified: false,
        }
    }
    /// Get the address of an offset inside the cached block data
    fn addr_of_offset(&self, offset: usize) -> usize {
        &self.cache[offset] as *const _ as usize
    }

    pub fn get_ref<T>(&self, offset: usize) -> &T
    where
        T: Sized,
    {
        let type_size = core::mem::size_of::<T>();
        assert!(offset + type_size <= BLOCK_SZ);
        let addr = self.addr_of_offset(offset);
        unsafe { &*(addr as *const T) }
    }

    pub fn get_mut<T>(&mut self, offset: usize) -> &mut T
    where
        T: Sized,
    {
        let type_size = core::mem::size_of::<T>();
        assert!(offset + type_size <= BLOCK_SZ);
        self.modified = true;
        let addr = self.addr_of_offset(offset);
        unsafe { &mut *(addr as *mut T) }
    }

    pub fn read<T, V>(&self, offset: usize, f: impl FnOnce(&T) -> V) -> V {
        f(self.get_ref(offset))
    }

    pub fn modify<T, V>(&mut self, offset: usize, f: impl FnOnce(&mut T) -> V) -> V {
        f(self.get_mut(offset))
    }

    pub fn sync(&mut self) {
        if self.modified {
            self.modified = false;
            self.block_device.write_block(self.block_id, &self.cache);
        }
    }
}

impl Drop for BlockCache {
    fn drop(&mut self) {
        self.sync()
    }
}
/// Use a block cache of 16 blocks
const BLOCK_CACHE_SIZE: usize = 16;

struct CacheSlot {
    block_id: usize,
    cache: Option<Arc<Mutex<BlockCache>>>,
    valid: bool,
    referenced: bool,
}

impl CacheSlot {
    fn empty() -> Self {
        Self {
            block_id: 0,
            cache: None,
            valid: false,
            referenced: false,
        }
    }
}

pub struct BlockCacheManager {
    slots: [CacheSlot; BLOCK_CACHE_SIZE],
    clock_hand: usize,
}

impl BlockCacheManager {
    pub fn new() -> Self {
        Self {
            slots: core::array::from_fn(|_| CacheSlot::empty()),
            clock_hand: 0,
        }
    }

    fn advance_clock(&mut self) {
        self.clock_hand = (self.clock_hand + 1) % BLOCK_CACHE_SIZE;
    }

    fn find_slot_by_block_id(&self, block_id: usize) -> Option<usize> {
        self.slots
            .iter()
            .position(|slot| slot.valid && slot.block_id == block_id)
    }

    fn find_invalid_slot(&self) -> Option<usize> {
        self.slots.iter().position(|slot| !slot.valid)
    }

    fn choose_victim_by_clock(&mut self) -> Option<usize> {
        let mut scanned = 0usize;
        while scanned < BLOCK_CACHE_SIZE * 2 {
            let idx = self.clock_hand;
            let slot = &mut self.slots[idx];
            if slot.valid {
                if let Some(cache) = slot.cache.as_ref() {
                    if Arc::strong_count(cache) == 1 {
                        if slot.referenced {
                            slot.referenced = false;
                        } else {
                            self.advance_clock();
                            return Some(idx);
                        }
                    }
                }
            }
            self.advance_clock();
            scanned += 1;
        }
        None
    }

    pub fn get_block_cache(
        &mut self,
        block_id: usize,
        block_device: Arc<dyn BlockDevice>,
    ) -> Arc<Mutex<BlockCache>> {
        if let Some(idx) = self.find_slot_by_block_id(block_id) {
            let slot = &mut self.slots[idx];
            slot.referenced = true;
            Arc::clone(slot.cache.as_ref().unwrap())
        } else {
            let idx = if let Some(idx) = self.find_invalid_slot() {
                idx
            } else if let Some(idx) = self.choose_victim_by_clock() {
                idx
            } else {
                panic!("Run out of BlockCache!");
            };

            let block_cache = Arc::new(Mutex::new(BlockCache::new(
                block_id,
                Arc::clone(&block_device),
            )));
            self.slots[idx] = CacheSlot {
                block_id,
                cache: Some(Arc::clone(&block_cache)),
                valid: true,
                referenced: true,
            };
            self.clock_hand = (idx + 1) % BLOCK_CACHE_SIZE;
            block_cache
        }
    }

    /// Unuse the block cache of the given block id, so that it can be substituted if necessary.
    pub fn unuse_block_cache(&mut self, block_id: usize) {
        if let Some(idx) = self.find_slot_by_block_id(block_id) {
            self.slots[idx].valid = false;
            self.slots[idx].referenced = false;
            self.slots[idx].cache = None;
        }
    }
}

lazy_static! {
    /// The global block cache manager
    pub static ref BLOCK_CACHE_MANAGER: Mutex<BlockCacheManager> =
        Mutex::new(BlockCacheManager::new());
}
/// Get the block cache corresponding to the given block id and block device
pub fn get_block_cache(
    block_id: usize,
    block_device: Arc<dyn BlockDevice>,
) -> Arc<Mutex<BlockCache>> {
    BLOCK_CACHE_MANAGER
        .lock()
        .get_block_cache(block_id, block_device)
}
/// Unuse the block cache of the given block id, so that it can be substituted if necessary.
pub fn unuse_block_cache(block_id: usize) {
    BLOCK_CACHE_MANAGER.lock().unuse_block_cache(block_id);
}
/// Sync all block cache to block device
pub fn block_cache_sync_all() {
    let manager = BLOCK_CACHE_MANAGER.lock();
    for slot in manager.slots.iter() {
        if slot.valid {
            if let Some(cache) = slot.cache.as_ref() {
                cache.lock().sync();
            }
        }
    }
}
