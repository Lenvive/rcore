use alloc::{vec, vec::Vec};

use crate::sync::UPSafeCell;

/// Deadlock detector struct
pub struct DeadlockDetector {
    inner: UPSafeCell<DeadlockDetectorInner>,
}

pub struct DeadlockDetectorInner {
    /// whether deadlock detection is enabled for this process
    enabled: bool,
    /// available[resource_id]
    /// sync with mutex_list and semaphore_list in process
    mutex_available: Vec<usize>,
    sema_available: Vec<usize>,
    /// allocation[task_id][resource_id]
    mutex_allocation: Vec<Vec<usize>>,
    sema_allocation: Vec<Vec<usize>>,
    /// request[task_id][resource_id], only tracks current outstanding request
    mutex_request: Vec<Vec<usize>>,
    sema_request: Vec<Vec<usize>>,
}

impl DeadlockDetector {
    /// Create a new deadlock detector
    pub fn new() -> Self {
        trace!("kernel: DeadlockDetector::new");
        unsafe {
            Self {
                inner: UPSafeCell::new(DeadlockDetectorInner {
                    enabled: false,
                    mutex_available: Vec::new(),
                    sema_available: Vec::new(),
                    mutex_allocation: Vec::new(),
                    sema_allocation: Vec::new(),
                    mutex_request: Vec::new(),
                    sema_request: Vec::new(),
                }),
            }
        }
    }

    fn ensure_task_rows(inner: &mut DeadlockDetectorInner, task_id: usize) {
        while inner.mutex_allocation.len() <= task_id {
            inner
                .mutex_allocation
                .push(vec![0; inner.mutex_available.len()]);
            inner
                .mutex_request
                .push(vec![0; inner.mutex_available.len()]);
            inner
                .sema_allocation
                .push(vec![0; inner.sema_available.len()]);
            inner
                .sema_request
                .push(vec![0; inner.sema_available.len()]);
        }
    }

    fn resize_mutex_cols(inner: &mut DeadlockDetectorInner, resource_count: usize) {
        for row in &mut inner.mutex_allocation {
            if row.len() < resource_count {
                row.resize(resource_count, 0);
            }
        }
        for row in &mut inner.mutex_request {
            if row.len() < resource_count {
                row.resize(resource_count, 0);
            }
        }
    }

    fn resize_sema_cols(inner: &mut DeadlockDetectorInner, resource_count: usize) {
        for row in &mut inner.sema_allocation {
            if row.len() < resource_count {
                row.resize(resource_count, 0);
            }
        }
        for row in &mut inner.sema_request {
            if row.len() < resource_count {
                row.resize(resource_count, 0);
            }
        }
    }

    fn is_safe(allocation: &[Vec<usize>], request: &[Vec<usize>], available: &[usize]) -> bool {
        let mut work = available.to_vec();
        let mut finish = vec![false; allocation.len()];

        loop {
            let mut progressed = false;
            for i in 0..allocation.len() {
                if finish[i] {
                    continue;
                }
                let can_finish = request[i]
                    .iter()
                    .zip(work.iter())
                    .all(|(need, work_res)| *need <= *work_res);
                if can_finish {
                    for (w, alloc) in work.iter_mut().zip(allocation[i].iter()) {
                        *w += *alloc;
                    }
                    finish[i] = true;
                    progressed = true;
                }
            }
            if !progressed {
                break;
            }
        }

        finish.into_iter().all(|x| x)
    }

    /// Enable or disable deadlock detection for current process.
    pub fn set_enabled(&self, enabled: bool) {
        trace!("kernel: DeadlockDetector::set_enabled {}", enabled);
        let mut inner = self.inner.exclusive_access();
        inner.enabled = enabled;
    }

    /// Register or reset a mutex resource with capacity 1.
    pub fn create_mutex_resource(&self, resource_id: usize) {
        trace!(
            "kernel: DeadlockDetector::create_mutex_resource {}",
            resource_id
        );
        let mut inner = self.inner.exclusive_access();
        if inner.mutex_available.len() <= resource_id {
            inner.mutex_available.resize(resource_id + 1, 0);
            Self::resize_mutex_cols(&mut inner, resource_id + 1);
        }
        inner.mutex_available[resource_id] = 1;
    }

    /// Register or reset a semaphore resource with given initial capacity.
    pub fn create_semaphore_resource(&self, resource_id: usize, count: usize) {
        trace!(
            "kernel: DeadlockDetector::create_semaphore_resource {} count {}",
            resource_id,
            count
        );
        let mut inner = self.inner.exclusive_access();
        if inner.sema_available.len() <= resource_id {
            inner.sema_available.resize(resource_id + 1, 0);
            Self::resize_sema_cols(&mut inner, resource_id + 1);
        }
        inner.sema_available[resource_id] = count;
    }

    /// Register a pending mutex request and check whether it keeps system safe.
    pub fn request_mutex(&self, task_id: usize, resource_id: usize) -> bool {
        trace!(
            "kernel: DeadlockDetector::request_mutex task_id {} resource_id {}",
            task_id,
            resource_id
        );
        let mut inner = self.inner.exclusive_access();
        if !inner.enabled {
            return true;
        }
        if resource_id >= inner.mutex_available.len() {
            return false;
        }
        Self::ensure_task_rows(&mut inner, task_id);
        inner.mutex_request[task_id][resource_id] += 1;
        let safe = Self::is_safe(
            &inner.mutex_allocation,
            &inner.mutex_request,
            &inner.mutex_available,
        );
        if !safe {
            inner.mutex_request[task_id][resource_id] -= 1;
        }
        safe
    }

    /// Register a pending semaphore request and check whether it keeps system safe.
    pub fn request_semaphore(&self, task_id: usize, resource_id: usize) -> bool {
        trace!(
            "kernel: DeadlockDetector::request_semaphore task_id {} resource_id {}",
            task_id,
            resource_id
        );
        let mut inner = self.inner.exclusive_access();
        if !inner.enabled {
            return true;
        }
        if resource_id >= inner.sema_available.len() {
            return false;
        }
        Self::ensure_task_rows(&mut inner, task_id);
        inner.sema_request[task_id][resource_id] += 1;
        let safe = Self::is_safe(
            &inner.sema_allocation,
            &inner.sema_request,
            &inner.sema_available,
        );
        if !safe {
            inner.sema_request[task_id][resource_id] -= 1;
        }
        safe
    }

    /// Commit a granted mutex request into allocation/available state.
    pub fn mutex_acquired(&self, task_id: usize, resource_id: usize) {
        trace!(
            "kernel: DeadlockDetector::mutex_acquired task_id {} resource_id {}",
            task_id,
            resource_id
        );
        let mut inner = self.inner.exclusive_access();
        if resource_id >= inner.mutex_available.len() {
            return;
        }
        Self::ensure_task_rows(&mut inner, task_id);
        if inner.mutex_request[task_id][resource_id] > 0 {
            inner.mutex_request[task_id][resource_id] -= 1;
        }
        inner.mutex_allocation[task_id][resource_id] += 1;
        if inner.mutex_available[resource_id] > 0 {
            inner.mutex_available[resource_id] -= 1;
        }
    }

    /// Commit a granted semaphore request into allocation/available state.
    pub fn semaphore_acquired(&self, task_id: usize, resource_id: usize) {
        trace!(
            "kernel: DeadlockDetector::semaphore_acquired task_id {} resource_id {}",
            task_id,
            resource_id
        );
        let mut inner = self.inner.exclusive_access();
        if resource_id >= inner.sema_available.len() {
            return;
        }
        Self::ensure_task_rows(&mut inner, task_id);
        if inner.sema_request[task_id][resource_id] > 0 {
            inner.sema_request[task_id][resource_id] -= 1;
        }
        inner.sema_allocation[task_id][resource_id] += 1;
        if inner.sema_available[resource_id] > 0 {
            inner.sema_available[resource_id] -= 1;
        }
    }

    /// Release one mutex allocation from task_id on resource_id.
    pub fn mutex_released(&self, task_id: usize, resource_id: usize) {
        trace!(
            "kernel: DeadlockDetector::mutex_released task_id {} resource_id {}",
            task_id,
            resource_id
        );
        let mut inner = self.inner.exclusive_access();
        if resource_id >= inner.mutex_available.len() || task_id >= inner.mutex_allocation.len() {
            return;
        }
        if inner.mutex_allocation[task_id][resource_id] > 0 {
            inner.mutex_allocation[task_id][resource_id] -= 1;
            inner.mutex_available[resource_id] += 1;
        }
    }

    /// Release one semaphore allocation from task_id on resource_id.
    pub fn semaphore_released(&self, task_id: usize, resource_id: usize) {
        trace!(
            "kernel: DeadlockDetector::semaphore_released task_id {} resource_id {}",
            task_id,
            resource_id
        );
        let mut inner = self.inner.exclusive_access();
        if resource_id >= inner.sema_available.len() || task_id >= inner.sema_allocation.len() {
            return;
        }
        if inner.sema_allocation[task_id][resource_id] > 0 {
            inner.sema_allocation[task_id][resource_id] -= 1;
            inner.sema_available[resource_id] += 1;
        }
    }

    /// Clear all request/allocation states of a task, returning held resources.
    pub fn clear_task(&self, task_id: usize) {
        trace!("kernel: DeadlockDetector::clear_task task_id {}", task_id);
        let mut inner = self.inner.exclusive_access();
        if task_id >= inner.mutex_allocation.len() {
            return;
        }
        for j in 0..inner.mutex_available.len() {
            inner.mutex_available[j] += inner.mutex_allocation[task_id][j];
            inner.mutex_allocation[task_id][j] = 0;
            inner.mutex_request[task_id][j] = 0;
        }
        if task_id < inner.sema_allocation.len() {
            for j in 0..inner.sema_available.len() {
                inner.sema_available[j] += inner.sema_allocation[task_id][j];
                inner.sema_allocation[task_id][j] = 0;
                inner.sema_request[task_id][j] = 0;
            }
        }
    }
}
