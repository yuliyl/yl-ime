//! 候选窗的共享内存槽。
//!
//! `wl_shm` 池背后是 memfd，客户端与合成器共享同一片页缓存，所以绘制结果
//! 不需要任何一次额外拷贝。这里开两格轮换：这一帧写 A 格、下一帧写 B 格，
//! 合成器还在合成 A 格时不会被下一帧改脏。

use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd};

use wayland_client::protocol::{wl_buffer, wl_shm, wl_shm_pool};
use wayland_client::{Dispatch, QueueHandle};

use yl_ime_ui::Bitmap;

use crate::Error;

pub struct Slot {
    /// 只用来撑住映射，映射本身在 `Drop` 里单独解除。
    _file: File,
    map: *mut u8,
    len: usize,
    pool: wl_shm_pool::WlShmPool,
    buffers: [wl_buffer::WlBuffer; 2],
    width: u32,
    height: u32,
    stride: usize,
    next: usize,
}

impl Slot {
    pub fn new<D>(
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<D>,
        width: u32,
        height: u32,
    ) -> Result<Self, Error>
    where
        D: Dispatch<wl_buffer::WlBuffer, ()> + Dispatch<wl_shm_pool::WlShmPool, ()> + 'static,
    {
        let stride = width as usize * 4;
        let frame = stride * height as usize;
        let len = frame * 2;
        let file = create_memfd("yl-ime", len).map_err(|e| Error::Shm(e.to_string()))?;
        let map = map_file(&file, len).map_err(|e| Error::Shm(e.to_string()))?;
        let pool = shm.create_pool(file.as_fd(), len as i32, qh, ());
        let buffers = [0usize, 1].map(|index| {
            pool.create_buffer(
                (index * frame) as i32,
                width as i32,
                height as i32,
                stride as i32,
                wl_shm::Format::Argb8888,
                qh,
                (),
            )
        });
        Ok(Self {
            _file: file,
            map,
            len,
            pool,
            buffers,
            width,
            height,
            stride,
            next: 0,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// 把位图逐行搬进下一格，返回可以直接 attach 的 buffer。
    ///
    /// 调用方保证位图尺寸与本槽一致（尺寸变了就重建槽），所以行宽严格对齐。
    pub fn write(&mut self, bitmap: &Bitmap) -> wl_buffer::WlBuffer {
        debug_assert_eq!(bitmap.width, self.width);
        debug_assert_eq!(bitmap.height, self.height);

        let index = self.next;
        self.next = (index + 1) % self.buffers.len();
        let frame = self.stride * self.height as usize;
        let width = self.width as usize;
        // SAFETY: 映射总长是两格之和，`index * frame` 必然落在其中一格内；
        // 每行写入 `width` 个 u32，也不会越过该格的行宽。
        unsafe {
            let base = self.map.add(index * frame).cast::<u32>();
            for row in 0..self.height as usize {
                let src = bitmap.pixels[row * width..(row + 1) * width].as_ptr();
                std::ptr::copy_nonoverlapping(src, base.add(row * width), width);
            }
        }
        self.buffers[index].clone()
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        for buffer in &self.buffers {
            buffer.destroy();
        }
        self.pool.destroy();
        // SAFETY: `map`/`len` 是本结构独占的 mmap 结果。
        unsafe {
            libc::munmap(self.map.cast(), self.len);
        }
    }
}

fn create_memfd(name: &str, size: usize) -> io::Result<File> {
    let mut bytes = Vec::with_capacity(name.len() + 1);
    bytes.extend_from_slice(name.as_bytes());
    bytes.push(0);
    // SAFETY: `bytes` 以 NUL 结尾，长度足够作为 C 字符串。
    let fd = unsafe { libc::memfd_create(bytes.as_ptr().cast(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` 刚刚创建且归本次调用所有。
    let file = unsafe { File::from_raw_fd(fd) };
    file.set_len(size as u64)?;
    Ok(file)
}

fn map_file(file: &File, len: usize) -> io::Result<*mut u8> {
    // SAFETY: `file` 长度已设为 `len`，映射只覆盖这段范围。
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    if ptr == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    Ok(ptr.cast())
}
