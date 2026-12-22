//! MP3 and AAC (LC, HE-AAC / AAC+ v1 and v2) to PCM with the decoders Windows ships (Media Foundation transforms, the
//! same ones its media player uses). One whole frame per input sample (frames.rs). The output is interleaved stereo
//! f32 at the decoder's rate: mono is doubled, more channels are folded to their front pair. HE-AAC streams say their
//! core rate (22.05 kHz) in the ADTS header; the decoder then reports twice that (a stream change), which is followed.
//! The calling thread must have COM (MTA) initialized.
use crate::frames::{Codec, FrameInfo};
use windows::core::Interface;
use windows::Win32::Media::Audio::WAVEFORMATEX;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;

const WAVE_FORMAT_MPEGLAYER3: u16 = 0x0055;
const WAVE_FORMAT_MPEG_HEAAC: u16 = 0x1610;

/// MPEGLAYER3WAVEFORMAT (mmreg.h)
#[repr(C, packed(1))]
struct Mp3Format { wfx: WAVEFORMATEX, id: u16, flags: u32, block_size: u16, frames_per_block: u16, codec_delay: u16 }
/// HEAACWAVEFORMAT with no AudioSpecificConfig (ADTS carries it in every frame)
#[repr(C, packed(1))]
struct AacFormat { wfx: WAVEFORMATEX, payload_type: u16, profile_level: u16, struct_type: u16, reserved1: u16, reserved2: u32 }

pub struct Decoder {
    mft: IMFTransform,
    float: bool,
    bits: u16,
    rate: u32,
    channels: u16,
    provides: bool,
    out_size: u32,
    pub frames_in: u64,
}

fn err(what: &str, e: windows::core::Error) -> String { format!("{what}: {e}") }

fn startup() -> Result<(), String> {
    static ONCE: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    ONCE.get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE).map_err(|e| err("MFStartup", e)) }).clone()
}

unsafe fn input_type(f: &FrameInfo) -> Result<IMFMediaType, String> {
    let t = MFCreateMediaType().map_err(|e| err("MFCreateMediaType", e))?;
    match f.codec {
        Codec::Mp3 => {
            let fmt = Mp3Format {
                wfx: WAVEFORMATEX { wFormatTag: WAVE_FORMAT_MPEGLAYER3, nChannels: f.channels, nSamplesPerSec: f.sample_rate,
                    nAvgBytesPerSec: f.kbps * 125, nBlockAlign: 1, wBitsPerSample: 0, cbSize: 12 },
                id: 1, flags: 0, block_size: f.len as u16, frames_per_block: 1, codec_delay: 1393,
            };
            MFInitMediaTypeFromWaveFormatEx(&t, &fmt as *const _ as *const WAVEFORMATEX, std::mem::size_of::<Mp3Format>() as u32)
        }
        Codec::Aac => {
            let fmt = AacFormat {
                wfx: WAVEFORMATEX { wFormatTag: WAVE_FORMAT_MPEG_HEAAC, nChannels: f.channels, nSamplesPerSec: f.sample_rate,
                    nAvgBytesPerSec: 0, nBlockAlign: 1, wBitsPerSample: 0, cbSize: 12 },
                payload_type: 1, // ADTS
                profile_level: 0xfe, struct_type: 0, reserved1: 0, reserved2: 0,
            };
            MFInitMediaTypeFromWaveFormatEx(&t, &fmt as *const _ as *const WAVEFORMATEX, std::mem::size_of::<AacFormat>() as u32)
        }
    }.map_err(|e| err("input type", e))?;
    Ok(t)
}

/// The first audio decoder Windows has for `subtype`.
unsafe fn find_decoder(subtype: windows::core::GUID) -> Result<IMFTransform, String> {
    let info = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Audio, guidSubtype: subtype };
    let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut n = 0u32;
    MFTEnumEx(MFT_CATEGORY_AUDIO_DECODER, MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER,
              Some(&info), None, &mut list, &mut n).map_err(|e| err("MFTEnumEx", e))?;
    let acts: Vec<Option<IMFActivate>> = (0..n as usize).map(|i| std::ptr::read(list.add(i))).collect();
    if !list.is_null() { CoTaskMemFree(Some(list as *const _)); }
    let mut last = String::from("no decoder installed");
    for a in acts.into_iter().flatten() {
        match a.ActivateObject::<IMFTransform>() { Ok(t) => return Ok(t), Err(e) => last = err("ActivateObject", e) }
    }
    Err(last)
}

impl Decoder {
    pub fn new(f: &FrameInfo) -> Result<Self, String> {
        startup()?;
        unsafe {
            let subtype = match f.codec { Codec::Mp3 => MFAudioFormat_MP3, Codec::Aac => MFAudioFormat_AAC };
            let mft = find_decoder(subtype)?;
            let t = input_type(f)?;
            mft.SetInputType(0, &t, 0).map_err(|e| err("SetInputType", e))?;
            let mut d = Decoder { mft, float: false, bits: 16, rate: 0, channels: 0, provides: false, out_size: 0, frames_in: 0 };
            d.set_output()?;
            let _ = d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
            Ok(d)
        }
    }

    /// The rate of what feed() puts out (it can change after the first frames: HE-AAC).
    pub fn rate(&self) -> u32 { self.rate }

    /// Float output if the decoder offers it, else 16-bit PCM.
    unsafe fn set_output(&mut self) -> Result<(), String> {
        let mut pcm: Option<IMFMediaType> = None;
        let mut chosen: Option<(IMFMediaType, bool)> = None;
        for i in 0.. {
            let Ok(t) = self.mft.GetOutputAvailableType(0, i) else { break };
            let sub = t.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default();
            if sub == MFAudioFormat_Float { chosen = Some((t, true)); break; }
            if sub == MFAudioFormat_PCM && pcm.is_none() && t.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).unwrap_or(0) == 16 { pcm = Some(t); }
        }
        let (t, float) = chosen.or(pcm.map(|t| (t, false))).ok_or("the decoder offers neither float nor 16-bit PCM")?;
        self.mft.SetOutputType(0, &t, 0).map_err(|e| err("SetOutputType", e))?;
        self.float = float;
        self.bits = t.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).unwrap_or(if float { 32 } else { 16 }) as u16;
        self.rate = t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).map_err(|e| err("output rate", e))?;
        self.channels = t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).map_err(|e| err("output channels", e))? as u16;
        let info = self.mft.GetOutputStreamInfo(0).map_err(|e| err("GetOutputStreamInfo", e))?;
        self.provides = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0 as u32) != 0;
        self.out_size = info.cbSize.max(1 << 16);
        Ok(())
    }

    /// Decode one whole frame, appending interleaved stereo f32 to `out`.
    pub fn feed(&mut self, frame: &[u8], out: &mut Vec<f32>) -> Result<(), String> {
        unsafe {
            let buf = MFCreateMemoryBuffer(frame.len() as u32).map_err(|e| err("MFCreateMemoryBuffer", e))?;
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None).map_err(|e| err("Lock", e))?;
            std::ptr::copy_nonoverlapping(frame.as_ptr(), p, frame.len());
            let _ = buf.Unlock();
            buf.SetCurrentLength(frame.len() as u32).map_err(|e| err("SetCurrentLength", e))?;
            let s = MFCreateSample().map_err(|e| err("MFCreateSample", e))?;
            s.AddBuffer(&buf).map_err(|e| err("AddBuffer", e))?;
            if let Err(e) = self.mft.ProcessInput(0, &s, 0) {
                if e.code() != MF_E_NOTACCEPTING { return Err(err("ProcessInput", e)); }
                self.drain(out)?; // full: take what it has, then give it the frame again
                self.mft.ProcessInput(0, &s, 0).map_err(|e| err("ProcessInput", e))?;
            }
            self.frames_in += 1;
            self.drain(out)
        }
    }

    unsafe fn drain(&mut self, out: &mut Vec<f32>) -> Result<(), String> {
        for _ in 0..64 {
            let sample = if self.provides { None } else {
                let s = MFCreateSample().map_err(|e| err("MFCreateSample", e))?;
                let b = MFCreateMemoryBuffer(self.out_size).map_err(|e| err("MFCreateMemoryBuffer", e))?;
                s.AddBuffer(&b).map_err(|e| err("AddBuffer", e))?;
                Some(s)
            };
            let mut odb = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: std::mem::ManuallyDrop::new(sample),
                dwStatus: 0, pEvents: std::mem::ManuallyDrop::new(None) }];
            let mut status = 0u32;
            let r = self.mft.ProcessOutput(0, &mut odb, &mut status);
            let sample = std::mem::ManuallyDrop::take(&mut odb[0].pSample);
            drop(std::mem::ManuallyDrop::take(&mut odb[0].pEvents));
            match r {
                Ok(()) => if let Some(s) = sample { self.convert(&s, out)?; },
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.set_output()?,
                Err(e) => return Err(err("ProcessOutput", e)),
            }
        }
        Ok(())
    }

    unsafe fn convert(&self, s: &IMFSample, out: &mut Vec<f32>) -> Result<(), String> {
        let b = s.ConvertToContiguousBuffer().map_err(|e| err("ConvertToContiguousBuffer", e))?;
        let mut p = std::ptr::null_mut();
        let mut len = 0u32;
        b.Lock(&mut p, None, Some(&mut len)).map_err(|e| err("Lock", e))?;
        let bytes = std::slice::from_raw_parts(p, len as usize);
        let ch = self.channels.max(1) as usize;
        let width = (self.bits / 8).max(1) as usize;
        let frames = bytes.len() / (width * ch);
        out.reserve(frames * 2);
        let at = |i: usize| -> f32 {
            let o = i * width;
            if self.float { f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]) }
            else { i16::from_le_bytes([bytes[o], bytes[o + 1]]) as f32 / 32768.0 }
        };
        for f in 0..frames {
            let l = at(f * ch);
            let r = if ch >= 2 { at(f * ch + 1) } else { l };
            out.push(l); out.push(r);
        }
        let _ = b.Unlock();
        Ok(())
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            // a decoder that wraps a DMO keeps resources until it is shut down
            if let Ok(s) = self.mft.cast::<IMFShutdown>() { let _ = s.Shutdown(); }
        }
    }
}
