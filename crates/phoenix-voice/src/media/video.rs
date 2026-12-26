use super::{VideoEncoder, VideoEncoderFactory};
use crate::codec::{Codec, VideoEncoderConfig};
use crate::{Error, Result};

pub fn probe_capabilities() -> crate::codec::LocalCapabilities {
    let ffmpeg = super::ffmpeg::available();
    let enc = ffmpeg.then(super::ffmpeg::encoder_support);
    crate::codec::LocalCapabilities {
        hw_av1_encoder: false,
        h264_encoder: enc.is_some_and(|e| e.libx264 || e.h264_hw.is_some()),
        vp8_encoder: enc.is_some_and(|e| e.libvpx),
        decoders: if ffmpeg { super::ffmpeg::decoder_support().codecs.clone() } else { Vec::new() },
    }
}

#[derive(Default)]
pub struct SystemEncoderFactory;

impl VideoEncoderFactory for SystemEncoderFactory {
    fn create(&self, config: &VideoEncoderConfig) -> Result<Box<dyn VideoEncoder>> {
        if !config.codec.sendable() {
            return Err(Error::Unsupported(format!("{} is never used for sending", config.codec.name())));
        }
        match config.codec {
            Codec::H264 if super::ffmpeg::available() => Ok(Box::new(super::ffmpeg::FfmpegH264::spawn(config)?)),
            Codec::Vp8 if super::ffmpeg::available() && super::ffmpeg::encoder_support().libvpx => {
                Ok(Box::new(super::ffmpeg::FfmpegVp8::spawn(config)?))
            }
            c => Err(Error::Unsupported(format!("no {} encoder available", c.name()))),
        }
    }
}
