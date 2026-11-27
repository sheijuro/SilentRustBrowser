// This file contains implementations inspired by or derived from the following
// sources:
// - https://github.com/ohchase/egui-directx/blob/master/egui-directx11/src/texture.rs
//
// Here I would express my gratitude for their contributions to the Rust
// community. Their work served as a valuable reference and inspiration for this
// project.
//
// Nekomaru, March 2024

use std::{collections::HashMap, mem};

use egui::{Color32, ImageData, TextureId, TexturesDelta};

use windows::{
    core::Result,
    Win32::Graphics::{Direct3D11::*, Dxgi::Common::*},
};

struct Texture {
    tex: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    width: usize,
    height: usize,
}

pub struct TexturePool {
    device: ID3D11Device,
    pool: HashMap<TextureId, Texture>,
}

impl TexturePool {
    pub fn new(device: &ID3D11Device) -> Self {
        Self {
            device: device.clone(),
            pool: HashMap::new(),
        }
    }

    pub fn get_srv(&self, tid: TextureId) -> Option<ID3D11ShaderResourceView> {
        self.pool.get(&tid).map(|t| t.srv.clone())
    }

    pub fn update(
        &mut self,
        ctx: &ID3D11DeviceContext,
        delta: TexturesDelta,
    ) -> Result<()> {
        for (tid, delta) in delta.set {
            if delta.is_whole() {
                self.pool.insert(
                    tid,
                    Self::create_texture(&self.device, delta.image)?,
                );
                // the old texture is returned and dropped here, freeing
                // all its gpu resource.
            } else if let Some(tex) = self.pool.get_mut(&tid) {
                Self::update_partial(
                    ctx,
                    tex,
                    delta.image,
                    delta.pos.unwrap(),
                )?;
            } else {
                log::warn!("egui wants to update a non-existing texture {tid:?}. this request will be ignored.");
            }
        }
        for tid in delta.free {
            self.pool.remove(&tid);
        }
        Ok(())
    }

    fn update_partial(
        ctx: &ID3D11DeviceContext,
        old: &mut Texture,
        image: ImageData,
        [nx, ny]: [usize; 2],
    ) -> Result<()> {
        let (w, h) = (image.width(), image.height());
        if nx > old.width || ny > old.height || w > old.width - nx || h > old.height - ny {
            return Err(windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG));
        }
        let pixels = Self::pixels(&image)?;
        let region = D3D11_BOX { left: nx as u32, top: ny as u32, front: 0,
            right: (nx + w) as u32, bottom: (ny + h) as u32, back: 1 };
        unsafe { ctx.UpdateSubresource(&old.tex, 0, Some(&region), pixels.as_ptr().cast(),
            (w * mem::size_of::<Color32>()) as u32, 0); }
        Ok(())
    }

    fn pixels(data: &ImageData) -> Result<Vec<Color32>> {
        let (width, height) = (data.width(), data.height());
        let len = match data { ImageData::Color(c) => c.pixels.len(), ImageData::Font(f) => f.pixels.len() };
        if width == 0 || height == 0 || width > 16384 || height > 16384 || width * height != len {
            return Err(windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG));
        }
        Ok(match data {
            ImageData::Color(c) => c.pixels.clone(),
            ImageData::Font(f) => f
                .pixels
                .iter()
                .map(|a| {
                    Color32::from_rgba_premultiplied(
                        255,
                        255,
                        255,
                        (a * 255.) as u8,
                    )
                })
                .collect(),
        })
    }

    fn create_texture(
        device: &ID3D11Device,
        data: ImageData,
    ) -> Result<Texture> {
        let width = data.width();

        let pixels = Self::pixels(&data)?;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: data.width() as _,
            Height: data.height() as _,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as _,
            CPUAccessFlags: 0,
            ..Default::default()
        };

        let subresource_data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr() as _,
            SysMemPitch: (width * mem::size_of::<Color32>()) as u32,
            SysMemSlicePitch: 0,
        };

        let mut tex = None;
        unsafe {
            device.CreateTexture2D(
                &desc,
                Some(&subresource_data),
                Some(&mut tex),
            )
        }?;
        let tex = tex.unwrap();

        let mut srv = None;
        unsafe { device.CreateShaderResourceView(&tex, None, Some(&mut srv)) }?;
        let srv = srv.unwrap();

        Ok(Texture {
            tex,
            srv,
            width,
            height: data.height(),
        })
    }
}
