//! File and filesystem-related syscalls
use alloc::vec;

use crate::fs::{ OpenFlags, Stat, linkat_file, open_file, unlinkat_file };
use crate::mm::{ UserBuffer, UserBufferMut, copy_to_user_parts, translated_byte_buffer, translated_byte_buffer_mut, translated_str };
use crate::task::{ current_task, current_user_token };

pub fn sys_write(fd: usize, buf: *const u8, len: usize) -> isize {
    trace!("kernel:pid[{}] sys_write", current_task().unwrap().pid.0);
    let token = current_user_token();
    let task = current_task().unwrap();
    let inner = task.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if let Some(file) = &inner.fd_table[fd] {
        if !file.writable() {
            return -1;
        }
        let file = file.clone();
        // release current task TCB manually to avoid multi-borrow
        drop(inner);
        let Some(buffers) = translated_byte_buffer(token, buf, len) else {
            return -1;
        };
        file.write(UserBuffer::new(buffers)) as isize
    } else {
        -1
    }
}

pub fn sys_read(fd: usize, buf: *const u8, len: usize) -> isize {
    trace!("kernel:pid[{}] sys_read", current_task().unwrap().pid.0);
    let token = current_user_token();
    let task = current_task().unwrap();
    let inner = task.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if let Some(file) = &inner.fd_table[fd] {
        let file = file.clone();
        if !file.readable() {
            return -1;
        }
        // release current task TCB manually to avoid multi-borrow
        drop(inner);
        trace!("kernel: sys_read .. file.read");
        let Some(buffers) = translated_byte_buffer_mut(token, buf, len) else {
            return -1;
        };
        file.read(UserBufferMut::new(buffers)) as isize
    } else {
        -1
    }
}

pub fn sys_open(path: *const u8, flags: u32) -> isize {
    trace!("kernel:pid[{}] sys_open", current_task().unwrap().pid.0);
    let task = current_task().unwrap();
    let token = current_user_token();
    let Some(path) = translated_str(token, path) else {
        return -1;
    };
    if let Some(inode) = open_file(path.as_str(), OpenFlags::from_bits(flags).unwrap()) {
        let mut inner = task.inner_exclusive_access();
        let fd = inner.alloc_fd();
        inner.fd_table[fd] = Some(inode);
        fd as isize
    } else {
        -1
    }
}

pub fn sys_close(fd: usize) -> isize {
    trace!("kernel:pid[{}] sys_close", current_task().unwrap().pid.0);
    let task = current_task().unwrap();
    let mut inner = task.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if inner.fd_table[fd].is_none() {
        return -1;
    }
    inner.fd_table[fd].take();
    0
}

/// YOUR JOB: Implement fstat.
pub fn sys_fstat(fd: usize, st: *mut Stat) -> isize {
    trace!("kernel:pid[{}] sys_fstat", current_task().unwrap().pid.0);
    let token = current_user_token();
    let task = current_task().unwrap();
    let inner = task.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if let Some(file) = &inner.fd_table[fd] {
        let file = file.clone();
        // release current task TCB manually to avoid multi-borrow
        drop(inner);

        let stat = file.fstat();
        
        let dev = stat.dev.to_ne_bytes();
        let ino = stat.ino.to_ne_bytes();
        let mode = stat.mode.bits().to_ne_bytes();
        let nlink = stat.nlink.to_ne_bytes();

        let pad_len = core::mem::size_of::<Stat>() - (dev.len() + ino.len() + mode.len() + nlink.len());
        let pad = vec![0u8; pad_len];
        
        if copy_to_user_parts(token, st as *mut u8, &[&dev, &ino, &mode, &nlink, &pad]).is_some() {
            0
        } else {
            -1
        }
    } else {
        -1
    }
}

/// YOUR JOB: Implement linkat.
pub fn sys_linkat(old_name: *const u8, new_name: *const u8) -> isize {
    trace!("kernel:pid[{}] sys_linkat", current_task().unwrap().pid.0);
    let token = current_user_token();
    let Some(old_name) = translated_str(token, old_name) else {
        return -1;
    };
    let Some(new_name) = translated_str(token, new_name) else {
        return -1;
    };
    if let Some(_inode) = linkat_file(old_name.as_str(), new_name.as_str()) {
        0
    } else {
        -1
    }    
}

/// YOUR JOB: Implement unlinkat.
pub fn sys_unlinkat(_name: *const u8) -> isize {
    trace!("kernel:pid[{}] sys_unlinkat", current_task().unwrap().pid.0);
    let token = current_user_token();
    let Some(name) = translated_str(token, _name) else {
        return -1;
    };
    if unlinkat_file(name.as_str()) {
        0
    } else {
        -1
    }
}
