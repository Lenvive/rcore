//! Process management syscalls
use crate::{
    config::PAGE_SIZE,
    mm::{ check_ptr_validsv39, translated_byte_buffer, translated_byte_buffer_mut, MapPermission },
    task::{
        change_program_brk,
        current_user_token,
        exit_current_and_run_next,
        get_current_syscall_count,
        suspend_current_and_run_next,
        mmap_current,
        munmap_current,
    },
    timer::{ get_time_sec, get_time_us },
};

#[repr(C)]
#[derive(Debug)]
pub struct TimeVal {
    pub sec: usize,
    pub usec: usize,
}

#[repr(C)]
#[derive(Debug)]
pub enum TraceRequest {
    Read,
    Write,
    Syscall,
}

impl TraceRequest {
    pub fn from_usize(value: usize) -> Option<Self> {
        match value {
            0 => Some(TraceRequest::Read),
            1 => Some(TraceRequest::Write),
            2 => Some(TraceRequest::Syscall),
            _ => None,
        }
    }
}

/// task exits and submit an exit code
pub fn sys_exit(_exit_code: i32) -> ! {
    trace!("kernel: sys_exit");
    exit_current_and_run_next();
    panic!("Unreachable in sys_exit!");
}

/// current task gives up resources for other tasks
pub fn sys_yield() -> isize {
    trace!("kernel: sys_yield");
    suspend_current_and_run_next();
    0
}

/// YOUR JOB: get time with second and microsecond
/// HINT: You might reimplement it with virtual memory management.
/// HINT: What if [`TimeVal`] is splitted by two pages ?
pub fn sys_get_time(ts: *mut TimeVal, _tz: usize) -> isize {
    trace!("kernel: sys_get_time");
    let Some(buffers) = translated_byte_buffer_mut(
        current_user_token(),
        ts as *mut u8,
        core::mem::size_of::<TimeVal>()
    ) else {
        return -1;
    };
    let sec = get_time_sec().to_ne_bytes();
    let usec = (get_time_us() % 1_000_000).to_ne_bytes();

    let mut bytes = [0u8; core::mem::size_of::<TimeVal>()];
    bytes[..sec.len()].copy_from_slice(&sec);
    bytes[sec.len()..sec.len() + usec.len()].copy_from_slice(&usec);

    let mut offset = 0;
    for buffer in buffers {
        let end = offset + buffer.len();
        buffer.copy_from_slice(&bytes);
        offset = end;
    }
    0
}

/// TODO: Finish sys_trace to pass testcases
/// HINT: You might reimplement it with virtual memory management.
pub fn sys_trace(trace_request: usize, id: usize, data: usize) -> isize {
    match TraceRequest::from_usize(trace_request) {
        Some(TraceRequest::Read) => {
            trace!(
                "kernel: sys_trace read. call translated_byte_buffer with id: {}, len: {}",
                id,
                core::mem::size_of::<u8>()
            );
            let Some(buffers) = translated_byte_buffer(
                current_user_token(),
                id as *const u8,
                core::mem::size_of::<u8>()
            ) else {
                trace!("kernel: sys_trace read failed. translated_byte_buffer returned None");
                return -1;
            };
            trace!("kernel: sys_trace read result: {}", buffers[0][0]);
            buffers[0][0] as isize
        }
        Some(TraceRequest::Write) => {
            trace!("kernel: sys_trace write");
            let bytes = data.to_ne_bytes();
            let Some(mut buffers) = translated_byte_buffer_mut(
                current_user_token(),
                id as *mut u8,
                core::mem::size_of::<u8>()
            ) else {
                trace!("kernel: sys_trace write failed. translated_byte_buffer returned None");
                return -1;
            };
            buffers[0][0] = bytes[0];
            trace!("kernel: sys_trace write data: {}", bytes[0]);
            0
        }
        Some(TraceRequest::Syscall) => {
            trace!("kernel: sys_trace syscall");
            let count = get_current_syscall_count(id);
            trace!("kernel: sys_trace syscall count: {}", count);
            count as isize
        }
        None => -1,
    }
}

// YOUR JOB: Implement mmap.
pub fn sys_mmap(start: usize, len: usize, prot: usize) -> isize {
    trace!("kernel: sys_mmap");

    if !check_ptr_validsv39(start) {
        return -1;
    }
    if start % PAGE_SIZE != 0 {
        return -1;
    }
    if (prot & !0x7) != 0 || (prot & 0x7) == 0 {
        return -1;
    }
    let Some(end) = start.checked_add(len) else {
        return -1;
    };
    if len > 0 && !check_ptr_validsv39(end - 1) {
        return -1;
    }

    let mut perm = MapPermission::U;
    if (prot & 0b001) != 0 {
        perm |= MapPermission::R;
    }
    if (prot & 0b010) != 0 {
        perm |= MapPermission::W;
    }
    if (prot & 0b100) != 0 {
        perm |= MapPermission::X;
    }

    if mmap_current(start, len, perm) {
        0
    } else {
        -1
    }
}

// YOUR JOB: Implement munmap.
pub fn sys_munmap(start: usize, len: usize) -> isize {
    trace!("kernel: sys_munmap");

    if !check_ptr_validsv39(start) {
        return -1;
    }
    if start % PAGE_SIZE != 0 {
        return -1;
    }
    let Some(end) = start.checked_add(len) else {
        return -1;
    };
    if len > 0 && !check_ptr_validsv39(end - 1) {
        return -1;
    }

    if munmap_current(start, len) {
        0
    } else {
        -1
    }
}

/// change data segment size
pub fn sys_sbrk(size: i32) -> isize {
    trace!("kernel: sys_sbrk");
    if let Some(old_brk) = change_program_brk(size) {
        old_brk as isize
    } else {
        -1
    }
}
