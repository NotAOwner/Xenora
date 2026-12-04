// SPDX-License-Identifier: GPL-3.0-or-later

//! Native media decoding boundary.
//!
//! This module contains the deterministic validation core and the bounded
//! object/unsafe AVFoundation/VideoToolbox decoder boundary. No guest ABI,
//! Media Foundation ABI, network input, codec bypass or rendering integration
//! is implemented here.

#![allow(unsafe_code)]

use std::fmt;

use objc2_core_media::{CMTime, CMTimeFlags};

use crate::MEDIA_UNITS_PER_SECOND;

/// Errors reported by the bounded native media backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeMediaError {
    /// The file cannot be read or is not a regular local file.
    Input(&'static str),
    /// The media container or track shape is unsupported.
    Unsupported(&'static str),
    /// A timestamp is invalid, infinite, indefinite, negative or non-numeric.
    InvalidTimestamp,
    /// A native media API returned an error status.
    OsStatus {
        /// Operation being performed.
        operation: &'static str,
        /// Native OSStatus code.
        status: i32,
    },
}

impl fmt::Display for NativeMediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(reason) => write!(f, "native media input error: {reason}"),
            Self::Unsupported(reason) => write!(f, "unsupported native media shape: {reason}"),
            Self::InvalidTimestamp => f.write_str("native media timestamp is invalid"),
            Self::OsStatus { operation, status } => {
                write!(
                    f,
                    "native media operation {operation} failed with OSStatus {status}"
                )
            }
        }
    }
}

impl std::error::Error for NativeMediaError {}

/// Converts one valid numeric CoreMedia timestamp to 100-nanosecond units.
///
/// The multiplication is performed in 128 bits and the division happens before
/// narrowing. The native slice is bounded to small original fixtures for now,
/// but this conversion is exact for any timestamp whose quotient fits in u64.
pub(crate) fn cm_time_units(time: CMTime) -> Result<u64, NativeMediaError> {
    let implied =
        CMTimeFlags::PositiveInfinity | CMTimeFlags::NegativeInfinity | CMTimeFlags::Indefinite;
    if !time.flags.contains(CMTimeFlags::Valid)
        || time.flags.intersects(implied)
        || time.timescale <= 0
        || time.value < 0
    {
        return Err(NativeMediaError::InvalidTimestamp);
    }
    let units =
        time.value as u128 * u128::from(MEDIA_UNITS_PER_SECOND) / u128::from(time.timescale as u32);
    u64::try_from(units).map_err(|_| NativeMediaError::InvalidTimestamp)
}

/// Returns the four big-endian bytes of a four-character code as a u32.
pub(crate) const fn fourcc(bytes: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*bytes)
}

use std::ffi::c_void;
use std::fs;
use std::path::Path;
use std::ptr::{self, NonNull};

use objc2::rc::Retained;
use objc2_av_foundation::{
    AVAssetReader, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVAssetTrack, AVMediaTypeVideo,
    AVURLAsset,
};
use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFRetained, CFString, CFType, kCFBooleanTrue,
    kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks,
};
use objc2_core_media::{CMSampleBuffer, CMVideoFormatDescriptionGetDimensions};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetHeight, CVPixelBufferGetIOSurface,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
};
use objc2_foundation::{NSArray, NSString, NSURL};
use objc2_video_toolbox::{
    VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionOutputCallbackRecord,
    VTDecompressionSession, VTSession, VTSessionCopyProperty,
    kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder,
    kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder,
};

/// Maximum size of one original local media input accepted by this decoder.
pub const MAX_NATIVE_MEDIA_INPUT_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum compressed bytes in one video sample.
pub const MAX_COMPRESSED_SAMPLE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum encoded width or height accepted by the bounded decoder.
pub const MAX_VIDEO_DIMENSION: i32 = 4096;
/// Maximum marker-only samples skipped before the stream is rejected.
pub const MAX_MARKER_SAMPLES: usize = 64;

struct CallbackResult {
    status: i32,
    image: Option<CFRetained<CVPixelBuffer>>,
    presentation: objc2_core_media::CMTime,
    duration: objc2_core_media::CMTime,
}

struct CallbackState {
    result: Option<CallbackResult>,
}

unsafe extern "C-unwind" fn decompression_output(
    refcon: *mut c_void,
    _source: *mut c_void,
    status: i32,
    _flags: VTDecodeInfoFlags,
    image: *mut objc2_core_video::CVImageBuffer,
    presentation: objc2_core_media::CMTime,
    duration: objc2_core_media::CMTime,
) {
    if refcon.is_null() {
        return;
    }
    // SAFETY: `refcon` is the stable boxed state whose address was supplied to
    // the session at creation. Decode is synchronous in this backend, so the
    // box outlives every callback and no concurrent callback can occur.
    let state = unsafe { &mut *(refcon.cast::<CallbackState>()) };
    let image = NonNull::new(image).map(|ptr| {
        // SAFETY: VideoToolbox passes a valid CVImageBuffer/CVPixelBuffer for
        // the duration of the callback. Retaining it extends that lifetime;
        // CVPixelBuffer is a type alias of CVImageBuffer in the bindings.
        unsafe { CFRetained::retain(ptr) }
    });
    state.result = Some(CallbackResult {
        status,
        image,
        presentation,
        duration,
    });
}

/// One hardware-decoded video frame. The pixel buffer is retained so the
/// metadata cannot outlive the native allocation it describes.
pub struct NativeVideoFrame {
    pixel: CFRetained<CVPixelBuffer>,
    presentation_units: u64,
    duration_units: u64,
}

impl NativeVideoFrame {
    /// Frame presentation timestamp in 100-nanosecond units.
    pub fn presentation_units(&self) -> u64 {
        self.presentation_units
    }

    /// Frame duration in 100-nanosecond units.
    pub fn duration_units(&self) -> u64 {
        self.duration_units
    }

    /// Decoded width in pixels.
    pub fn width(&self) -> usize {
        CVPixelBufferGetWidth(&self.pixel)
    }

    /// Decoded height in pixels.
    pub fn height(&self) -> usize {
        CVPixelBufferGetHeight(&self.pixel)
    }

    /// CoreVideo pixel format four-character code.
    pub fn pixel_format(&self) -> u32 {
        CVPixelBufferGetPixelFormatType(&self.pixel)
    }

    /// Whether the decoded buffer is backed by an IOSurface.
    pub fn has_io_surface(&self) -> bool {
        CVPixelBufferGetIOSurface(Some(&self.pixel)).is_some()
    }
}

/// Bounded synchronous H.264 decoder using AVFoundation for local container
/// reading and VideoToolbox for hardware decode. It accepts one video track,
/// one frame per compressed sample and original local files only.
pub struct NativeVideoDecoder {
    reader: Retained<AVAssetReader>,
    output: Retained<AVAssetReaderTrackOutput>,
    session: Option<CFRetained<VTDecompressionSession>>,
    callback_state: Box<CallbackState>,
    hardware_verified: bool,
    duration_units: u64,
    width: i32,
    height: i32,
}

impl NativeVideoDecoder {
    /// Opens and validates a bounded local H.264 MOV/MP4 input.
    pub fn open(path: &Path) -> Result<Self, NativeMediaError> {
        let metadata =
            fs::metadata(path).map_err(|_| NativeMediaError::Input("cannot stat input"))?;
        if !metadata.is_file() {
            return Err(NativeMediaError::Input("input is not a regular file"));
        }
        if metadata.len() > MAX_NATIVE_MEDIA_INPUT_BYTES {
            return Err(NativeMediaError::Unsupported(
                "input exceeds the 64 MiB bound",
            ));
        }
        if !matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("mov" | "mp4" | "m4v")
        ) {
            return Err(NativeMediaError::Unsupported(
                "only local MOV/MP4/M4V input is supported",
            ));
        }
        let text = path
            .to_str()
            .ok_or(NativeMediaError::Input("path is not valid UTF-8"))?;
        let ns_path = NSString::from_str(text);
        let url = NSURL::fileURLWithPath(&ns_path);
        // SAFETY: AVFoundation objects are used only on this thread, the URL is
        // a validated local file URL, and retained objects are stored in self.
        let asset = unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) };
        let tracks: Retained<NSArray<AVAssetTrack>> = unsafe { asset.tracks() };
        let video_type = unsafe { AVMediaTypeVideo }.ok_or(NativeMediaError::Unsupported(
            "AVMediaTypeVideo is unavailable",
        ))?;
        let mut video_track = None;
        for index in 0..tracks.count() {
            let track = tracks.objectAtIndex(index);
            if unsafe { track.mediaType() }.isEqualToString(video_type) {
                if video_track.is_some() {
                    return Err(NativeMediaError::Unsupported("multiple video tracks"));
                }
                video_track = Some(track);
            }
        }
        let track = video_track.ok_or(NativeMediaError::Unsupported("missing video track"))?;
        // SAFETY: the asset and track are live retained objects belonging to
        // the same local asset. Errors are converted without dereferencing them.
        let reader = unsafe { AVAssetReader::assetReaderWithAsset_error(&asset) }
            .map_err(|_| NativeMediaError::Input("AVAssetReader initialization failed"))?;
        // SAFETY: nil output settings intentionally request the stored compressed
        // samples; this backend performs explicit VideoToolbox decoding itself.
        let output = unsafe {
            AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(&track, None)
        };
        unsafe { reader.addOutput(&output) };
        if !unsafe { reader.startReading() } {
            return Err(NativeMediaError::Input("AVAssetReader failed to start"));
        }
        let duration_units = cm_time_units(unsafe { asset.duration() })?;
        Ok(Self {
            reader,
            output,
            session: None,
            callback_state: Box::new(CallbackState { result: None }),
            hardware_verified: false,
            duration_units,
            width: 0,
            height: 0,
        })
    }

    /// Container duration in 100-nanosecond units.
    pub fn duration_units(&self) -> u64 {
        self.duration_units
    }

    /// Whether the created VideoToolbox session reports hardware decoding.
    pub fn hardware_verified(&self) -> bool {
        self.hardware_verified
    }

    /// Validated encoded width, available after the first frame.
    pub fn width(&self) -> i32 {
        self.width
    }

    /// Validated encoded height, available after the first frame.
    pub fn height(&self) -> i32 {
        self.height
    }

    /// Reads, synchronously hardware-decodes and validates the next frame.
    pub fn next_frame(&mut self) -> Result<Option<NativeVideoFrame>, NativeMediaError> {
        let mut markers = 0usize;
        loop {
            // SAFETY: the output belongs to the started reader owned by self.
            let Some(sample) = (unsafe { self.output.copyNextSampleBuffer() }) else {
                return match unsafe { self.reader.status() } {
                    AVAssetReaderStatus::Completed => Ok(None),
                    AVAssetReaderStatus::Failed | AVAssetReaderStatus::Cancelled => Err(
                        NativeMediaError::Input("asset reader failed or was cancelled"),
                    ),
                    _ => Err(NativeMediaError::Input("asset reader stopped unexpectedly")),
                };
            };
            // SAFETY: sample is retained and valid for the duration of this loop.
            let samples = unsafe { sample.num_samples() };
            if samples == 0 {
                markers += 1;
                if markers > MAX_MARKER_SAMPLES {
                    return Err(NativeMediaError::Unsupported(
                        "too many marker-only samples",
                    ));
                }
                continue;
            }
            if samples != 1 {
                return Err(NativeMediaError::Unsupported("multi-frame video sample"));
            }
            return self.decode_sample(&sample).map(Some);
        }
    }

    fn decode_sample(
        &mut self,
        sample: &CMSampleBuffer,
    ) -> Result<NativeVideoFrame, NativeMediaError> {
        // SAFETY: sample is a valid retained object supplied by AVAssetReader.
        if !unsafe { sample.data_is_ready() } || unsafe { sample.data_buffer() }.is_none() {
            return Err(NativeMediaError::Unsupported(
                "compressed sample data is not ready",
            ));
        }
        if unsafe { sample.total_sample_size() } > MAX_COMPRESSED_SAMPLE_BYTES {
            return Err(NativeMediaError::Unsupported(
                "compressed sample exceeds bound",
            ));
        }
        let expected_pts = cm_time_units(unsafe { sample.presentation_time_stamp() })?;
        let expected_duration = cm_time_units(unsafe { sample.duration() })?;
        let format = unsafe { sample.format_description() }.ok_or(
            NativeMediaError::Unsupported("missing video format description"),
        )?;
        // SAFETY: format is a valid CMFormatDescription from the sample.
        if unsafe { format.media_sub_type() } != fourcc(b"avc1") {
            return Err(NativeMediaError::Unsupported(
                "only H.264/avc1 video is supported",
            ));
        }
        let dimensions = unsafe { CMVideoFormatDescriptionGetDimensions(&format) };
        if dimensions.width <= 0
            || dimensions.height <= 0
            || dimensions.width > MAX_VIDEO_DIMENSION
            || dimensions.height > MAX_VIDEO_DIMENSION
        {
            return Err(NativeMediaError::Unsupported(
                "video dimensions outside bounds",
            ));
        }
        if self.session.is_none() {
            let (session, hardware) = create_hardware_session(&format, &mut self.callback_state)?;
            self.session = Some(session);
            self.hardware_verified = hardware;
            self.width = dimensions.width;
            self.height = dimensions.height;
        }
        let session = self.session.as_ref().expect("session initialized");
        self.callback_state.result = None;
        let mut info = VTDecodeInfoFlags(0);
        // SAFETY: both async and temporal flags are clear, so VideoToolbox must
        // invoke the output callback before returning. The sample and session
        // are valid, and `info` is valid writable memory.
        let status = unsafe {
            session.decode_frame_with_options(
                sample,
                VTDecodeFrameFlags(0),
                None,
                ptr::null_mut(),
                &mut info,
            )
        };
        if status != 0 {
            return Err(NativeMediaError::OsStatus {
                operation: "VTDecompressionSessionDecodeFrameWithOptions",
                status,
            });
        }
        let result = self
            .callback_state
            .result
            .take()
            .ok_or(NativeMediaError::Unsupported(
                "synchronous decode produced no callback",
            ))?;
        if result.status != 0 {
            return Err(NativeMediaError::OsStatus {
                operation: "VideoToolbox output callback",
                status: result.status,
            });
        }
        let pixel = result
            .image
            .ok_or(NativeMediaError::Unsupported("decode produced no image"))?;
        let presentation_units = cm_time_units(result.presentation)?;
        let duration_units = cm_time_units(result.duration)?;
        if presentation_units != expected_pts || duration_units != expected_duration {
            return Err(NativeMediaError::InvalidTimestamp);
        }
        let frame = NativeVideoFrame {
            pixel,
            presentation_units,
            duration_units,
        };
        if frame.width() != dimensions.width as usize
            || frame.height() != dimensions.height as usize
        {
            return Err(NativeMediaError::Unsupported(
                "decoded dimensions do not match format",
            ));
        }
        if !frame.has_io_surface() {
            return Err(NativeMediaError::Unsupported(
                "decoded frame is not IOSurface-backed",
            ));
        }
        Ok(frame)
    }
}

impl Drop for NativeVideoDecoder {
    fn drop(&mut self) {
        if let Some(session) = self.session.take() {
            // SAFETY: the session was created by this object and is invalidated
            // exactly once before its CFRetained ownership is released.
            unsafe { session.invalidate() };
        }
        // SAFETY: the reader is a live object owned by this decoder.
        unsafe { self.reader.cancelReading() };
    }
}

type SessionParts = (CFRetained<VTDecompressionSession>, bool);

fn create_hardware_session(
    format: &objc2_core_media::CMVideoFormatDescription,
    state: &mut CallbackState,
) -> Result<SessionParts, NativeMediaError> {
    let specification = hardware_decoder_specification()?;
    let callback = VTDecompressionOutputCallbackRecord {
        decompressionOutputCallback: Some(decompression_output),
        decompressionOutputRefCon: (state as *mut CallbackState).cast(),
    };
    let mut raw_session = ptr::null_mut();
    // SAFETY: all pointers are valid for the duration of the call. The output
    // callback record references a static function and stable boxed state. On
    // success, the returned session follows the Create rule and is wrapped in
    // CFRetained exactly once.
    let status = unsafe {
        VTDecompressionSession::create(
            None,
            format,
            Some(&specification),
            None,
            &callback,
            NonNull::from(&mut raw_session),
        )
    };
    if status != 0 {
        return Err(NativeMediaError::OsStatus {
            operation: "VTDecompressionSessionCreate",
            status,
        });
    }
    let session = NonNull::new(raw_session)
        .map(|ptr| unsafe { CFRetained::from_raw(ptr) })
        .ok_or(NativeMediaError::Unsupported(
            "VideoToolbox returned no session",
        ))?;
    let hardware = verify_hardware_decoder(&session)?;
    if !hardware {
        return Err(NativeMediaError::Unsupported(
            "VideoToolbox did not select a hardware decoder",
        ));
    }
    Ok((session, hardware))
}

fn hardware_decoder_specification() -> Result<CFRetained<CFDictionary>, NativeMediaError> {
    // SAFETY: these immutable CoreFoundation constants are valid for the life
    // of the process. Raw arrays live for the CFDictionaryCreate call, which
    // retains both key and value through the standard callbacks.
    unsafe {
        let key = kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder;
        let value = kCFBooleanTrue.ok_or(NativeMediaError::Unsupported(
            "kCFBooleanTrue is unavailable",
        ))?;
        let mut keys = [(key as *const CFString).cast::<c_void>()];
        let mut values = [(value as *const CFBoolean).cast::<c_void>()];
        CFDictionary::new(
            None,
            keys.as_mut_ptr(),
            values.as_mut_ptr(),
            1,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        )
        .ok_or(NativeMediaError::Unsupported(
            "cannot create hardware decoder specification",
        ))
    }
}

fn verify_hardware_decoder(
    session: &CFRetained<VTDecompressionSession>,
) -> Result<bool, NativeMediaError> {
    // SAFETY: VTSession is an opaque CFType view of the same valid session
    // object. No ownership is transferred by this reference cast.
    let session_cf = unsafe { &*(CFRetained::as_ptr(session).as_ptr() as *const VTSession) };
    let mut raw_value: *mut CFType = ptr::null_mut();
    // SAFETY: `raw_value` is valid writable memory and receives a copy-rule
    // CF object on success. The property key is a static VideoToolbox constant.
    let status = unsafe {
        VTSessionCopyProperty(
            session_cf,
            kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder,
            None,
            (&mut raw_value as *mut *mut CFType).cast::<c_void>(),
        )
    };
    if status != 0 {
        return Err(NativeMediaError::OsStatus {
            operation: "VTSessionCopyProperty",
            status,
        });
    }
    let value = NonNull::new(raw_value)
        .map(|ptr| unsafe { CFRetained::from_raw(ptr) })
        .ok_or(NativeMediaError::Unsupported(
            "hardware decoder property is missing",
        ))?;
    let boolean = value.downcast::<CFBoolean>().map_err(|_| {
        NativeMediaError::Unsupported("hardware decoder property is not a CFBoolean")
    })?;
    Ok(boolean.value())
}
#[cfg(test)]
mod tests {
    use super::*;

    fn time(value: i64, timescale: i32) -> CMTime {
        CMTime {
            value,
            timescale,
            flags: CMTimeFlags::Valid,
            epoch: 0,
        }
    }

    #[test]
    fn core_media_time_converts_to_exact_hundred_nanosecond_units() {
        assert_eq!(cm_time_units(time(1, 30)).unwrap(), 333_333);
        assert_eq!(cm_time_units(time(1, 48_000)).unwrap(), 208);
        assert_eq!(cm_time_units(time(0, 600)).unwrap(), 0);
    }

    #[test]
    fn invalid_core_media_time_is_rejected() {
        let mut invalid = time(1, 30);
        invalid.flags = CMTimeFlags(0);
        assert_eq!(
            cm_time_units(invalid),
            Err(NativeMediaError::InvalidTimestamp)
        );
        let mut indefinite = time(1, 30);
        indefinite.flags |= CMTimeFlags::Indefinite;
        assert_eq!(
            cm_time_units(indefinite),
            Err(NativeMediaError::InvalidTimestamp)
        );
        assert_eq!(
            cm_time_units(time(-1, 30)),
            Err(NativeMediaError::InvalidTimestamp)
        );
        assert_eq!(
            cm_time_units(time(1, 0)),
            Err(NativeMediaError::InvalidTimestamp)
        );
    }

    #[test]
    fn fourcc_uses_big_endian_media_order() {
        assert_eq!(fourcc(b"avc1"), 0x6176_6331);
    }
}
