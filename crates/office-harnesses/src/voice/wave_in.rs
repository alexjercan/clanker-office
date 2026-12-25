//! The default input of Windows with the `waveIn` functions.

use std::path::Path;
use std::ptr::{NonNull, null_mut};
use std::sync::atomic::{Ordering, fence};

use windows_sys::Win32::Media::Audio::{
    CALLBACK_NULL, HWAVEIN, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR, WAVERR_BADFORMAT,
    WHDR_DONE, waveInAddBuffer, waveInClose, waveInOpen, waveInPrepareHeader, waveInReset,
    waveInStart, waveInStop, waveInUnprepareHeader,
};
use windows_sys::Win32::Media::{
    MMSYSERR_ALLOCATED, MMSYSERR_BADDEVICEID, MMSYSERR_ERROR, MMSYSERR_NODRIVER, MMSYSERR_NOERROR,
    MMSYSERR_NOMEM, MMSYSERR_NOTENABLED,
};

use super::device::{BUFFER_BYTES, BUFFERS, Device, DeviceError, Recorder};
use super::{CHANNELS, DictationError, SAMPLE_BYTES, SAMPLE_RATE, SECOND_BYTES};
use crate::environment::Environment;
use crate::process::ErrorOutput;

/// The name of the recorder in messages.
pub const RECORDER: &str = "Windows audio";
const HEADER_BYTES: u32 = size_of::<WAVEHDR>() as u32;

/// Why the microphone cannot start. Windows always has its recorder.
pub fn recorder_unavailable(_environment: &Environment) -> Option<DictationError> {
    None
}

/// The driver writes into it. The alignment lets us read the flags in one step.
#[repr(C, align(16))]
struct Buffer {
    header: WAVEHDR,
    samples: [u8; BUFFER_BYTES],
}

type Buffers = [Buffer; BUFFERS];

fn check(result: u32) -> Result<(), DeviceError> {
    Err(match result {
        MMSYSERR_NOERROR => return Ok(()),
        MMSYSERR_BADDEVICEID | MMSYSERR_NODRIVER => DeviceError::Missing,
        MMSYSERR_ALLOCATED => DeviceError::Busy,
        WAVERR_BADFORMAT => DeviceError::Format,
        MMSYSERR_NOMEM => DeviceError::Memory,
        // Windows has no own code for the privacy settings. It gives the error without a cause.
        MMSYSERR_ERROR | MMSYSERR_NOTENABLED => DeviceError::Refused,
        other => DeviceError::Other(other),
    })
}

struct WaveIn {
    device: HWAVEIN,
    /// Our own memory. Only a good [`Device::close`] frees it, because the driver writes into it.
    buffers: NonNull<Buffers>,
}

impl WaveIn {
    fn open() -> Result<Self, DeviceError> {
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: CHANNELS,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SECOND_BYTES as u32,
            nBlockAlign: CHANNELS * SAMPLE_BYTES,
            wBitsPerSample: 8 * SAMPLE_BYTES,
            cbSize: 0,
        };
        let mut device = null_mut();
        // SAFETY: both pointers are valid for the call, and there is no callback.
        check(unsafe {
            waveInOpen(
                &raw mut device,
                WAVE_MAPPER,
                &raw const format,
                0,
                0,
                CALLBACK_NULL,
            )
        })?;
        let buffers: Box<Buffers> = Box::new(std::array::from_fn(|_| Buffer {
            header: WAVEHDR::default(),
            samples: [0; BUFFER_BYTES],
        }));
        Ok(Self {
            device,
            buffers: NonNull::from(Box::leak(buffers)),
        })
    }

    fn buffer(&self, index: usize) -> *mut Buffer {
        assert!(index < BUFFERS);
        // SAFETY: the memory has `BUFFERS` buffers, and it lives as long as `self`.
        unsafe { self.buffers.as_ptr().cast::<Buffer>().add(index) }
    }

    fn header(&self, index: usize) -> *mut WAVEHDR {
        // SAFETY: the pointer is valid. The header is the first field.
        unsafe { &raw mut (*self.buffer(index)).header }
    }
}

impl Device for WaveIn {
    fn prepare(&mut self, buffer: usize) -> Result<(), DeviceError> {
        let header = self.header(buffer);
        // SAFETY: the driver does not have this buffer yet. Its samples live as long as the header.
        check(unsafe {
            (*header).lpData = (&raw mut (*self.buffer(buffer)).samples).cast();
            (*header).dwBufferLength = BUFFER_BYTES as u32;
            waveInPrepareHeader(self.device, header, HEADER_BYTES)
        })
    }

    fn add(&mut self, buffer: usize) -> Result<(), DeviceError> {
        let header = self.header(buffer);
        // SAFETY: the buffer is prepared, and the driver does not have it.
        check(unsafe {
            (*header).dwBytesRecorded = 0;
            waveInAddBuffer(self.device, header, HEADER_BYTES)
        })
    }

    fn start(&mut self) -> Result<(), DeviceError> {
        // SAFETY: the device is open.
        check(unsafe { waveInStart(self.device) })
    }

    fn done(&self, buffer: usize) -> Option<Vec<u8>> {
        let header = self.header(buffer);
        // SAFETY: the pointer is valid. The driver can change the flags at each moment.
        let flags = unsafe { (&raw const (*header).dwFlags).read_volatile() };
        if flags & WHDR_DONE == 0 {
            return None;
        }
        // The driver sets the flag after it wrote the samples.
        fence(Ordering::Acquire);
        // SAFETY: the driver gave the buffer back. It does not write to it now.
        unsafe {
            let count = (*header).dwBytesRecorded as usize;
            let samples = &raw const (*self.buffer(buffer)).samples;
            Some((&(*samples))[..count.min(BUFFER_BYTES)].to_vec())
        }
    }

    fn stop(&mut self) {
        // SAFETY: the device is open. The reset after it reports an error.
        unsafe { waveInStop(self.device) };
    }

    fn reset(&mut self) -> Result<(), DeviceError> {
        // SAFETY: the device is open.
        check(unsafe { waveInReset(self.device) })
    }

    fn unprepare(&mut self, buffer: usize) {
        // SAFETY: the buffer is prepared. If the driver still has it, the call and the close fail.
        unsafe { waveInUnprepareHeader(self.device, self.header(buffer), HEADER_BYTES) };
    }

    fn close(self) -> Result<(), DeviceError> {
        // SAFETY: the device is open, and nobody uses it after this.
        check(unsafe { waveInClose(self.device) })?;
        // SAFETY: the memory is from a box, and the closed device does not use it.
        drop(unsafe { Box::from_raw(self.buffers.as_ptr()) });
        Ok(())
    }
}

pub(super) fn open(
    _folder: &Path,
    _environment: &Environment,
    _errors: ErrorOutput,
) -> Result<Recorder, DictationError> {
    Recorder::start(WaveIn::open)
}
