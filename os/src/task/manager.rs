//!Implementation of [`TaskManager`]
use super::TaskControlBlock;
use crate::sync::UPSafeCell;
use alloc::{ sync::Arc, vec::Vec };
use lazy_static::*;
use core::{ cmp::Ordering, ops::{ Add } };
///A array of `TaskControlBlock` that is thread-safe
pub struct TaskManager {
    readys: Vec<Arc<TaskControlBlock>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Stride struct for stride scheduling
pub struct Stride(u64);

impl Stride {
    /// Create a new Stride with the given stride value
    pub fn new(stride: u64) -> Self {
        Stride(stride)
    }
}

impl PartialOrd for Stride {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        let diff = self.0.wrapping_sub(other.0);
        let half = BIG_STRIDE / 2;
        if diff < half {
            Some(Ordering::Less)
        } else {
            Some(Ordering::Greater)
        }
    }
}

impl Ord for Stride {
    fn cmp(&self, other: &Self) -> Ordering {
        self.partial_cmp(other).unwrap()
    }
}

impl Add<u64> for Stride {
    type Output = Self;

    fn add(self, rhs: u64) -> Self::Output {
        Stride(self.0.wrapping_add(rhs))
    }
}

const DEFAULT_PRIORITY: u64 = 16;
const BIG_STRIDE: u64 = u64::MAX;
/// A simple FIFO scheduler.
impl TaskManager {
    ///Create an empty TaskManager
    pub fn new() -> Self {
        Self {
            readys: Vec::new(),
        }
    }
    /// Add process back to ready queue
    pub fn add(&mut self, task: Arc<TaskControlBlock>) {
        self.readys.push(task);
    }

    /// Take a process out of the ready queue
    pub fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        let min_index = self.readys
            .iter()
            .enumerate()
            .min_by_key(|(_, x)| x.inner_exclusive_access().stride)
            .unwrap().0;
        Some(self.readys.remove(min_index))
    }

    /// Handle time interrupt
    pub fn time_interrupt(&self) {
        for task in self.readys.iter() {
            let mut inner = task.inner_exclusive_access();
            inner.stride = inner.stride + TaskManager::calc_pass(inner.priority);
        }
    }

    /// Set the priority of a process
    pub fn set_priority(task: &Arc<TaskControlBlock>, priority: u64) {
        let mut inner = task.inner_exclusive_access();
        inner.priority = priority;
        inner.pass = TaskManager::calc_pass(priority);
    }

    /// Get the default priority of a process
    pub fn default_priority() -> u64 {
        DEFAULT_PRIORITY
    }

    /// Calculate the pass of a process according to its priority
    pub fn calc_pass(priority: u64) -> u64 {
        if priority == 0 { BIG_STRIDE } else { BIG_STRIDE / priority }
    }
}

lazy_static! {
    /// TASK_MANAGER instance through lazy_static!
    pub static ref TASK_MANAGER: UPSafeCell<TaskManager> = unsafe {
        UPSafeCell::new(TaskManager::new())
    };
}

/// Add process to ready queue
pub fn add_task(task: Arc<TaskControlBlock>) {
    //trace!("kernel: TaskManager::add_task");
    TASK_MANAGER.exclusive_access().add(task);
}

/// Take a process out of the ready queue
pub fn fetch_task() -> Option<Arc<TaskControlBlock>> {
    //trace!("kernel: TaskManager::fetch_task");
    TASK_MANAGER.exclusive_access().fetch()
}

/// Handle time interrupt, called by trap handler
pub fn time_interrupt() {
    //trace!("kernel: TaskManager::time_interrupt");
    TASK_MANAGER.exclusive_access().time_interrupt();
}
