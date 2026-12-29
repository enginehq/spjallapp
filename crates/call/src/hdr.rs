//! Windows' screen when it is in HDR. Taken with 8 bits a colour everything bright would come out
//! as one white, so it is taken with 16, and the graphics card makes of it what a usual screen
//! would show.

use anyhow::{Context, Result};
use windows::Win32::Devices::Display::*;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput6};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::core::{Interface, PCSTR, s};

/// Says when a display is put into HDR or out of it.
pub struct Light {
    display: HMONITOR,
    /// It knows whether anything of the displays has changed since it was made.
    known: IDXGIFactory1,
    /// How bright white is, when the display is in HDR.
    pub white: Option<f32>,
}

impl Light {
    pub fn of(display: HMONITOR) -> Result<Self> {
        // SAFETY: may be called from anywhere.
        let known: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
        let white = white(&known, display);
        Ok(Self { display, known, white })
    }

    pub fn has_changed(&self) -> bool {
        // SAFETY: a live object.
        let same = unsafe { self.known.IsCurrent() }.as_bool();
        !same && Self::of(self.display).is_ok_and(|now| now.white != self.white)
    }
}

/// How bright white is on a display in HDR, where 1 is that of a usual screen in the dark: the user
/// sets it in Windows' settings. Nothing when the display is not in HDR.
fn white(known: &IDXGIFactory1, display: HMONITOR) -> Option<f32> {
    // SAFETY: live objects, asked for what they have.
    let output = unsafe {
        let cards = (0..).map_while(|at| known.EnumAdapters1(at).ok());
        let mut outputs =
            cards.flat_map(|card| (0..).map_while(move |at| card.EnumOutputs(at).ok()));
        outputs.find_map(|output| {
            let output = output.cast::<IDXGIOutput6>().ok()?.GetDesc1().ok()?;
            (output.Monitor == display).then_some(output)
        })
    }?;
    if output.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
        return None;
    }
    // Two and a half times is what many are set to, should Windows not say it.
    Some(white_by_name(&output.DeviceName).filter(|white| *white > 0.1).unwrap_or(2.5))
}

fn white_by_name(name: &[u16; 32]) -> Option<f32> {
    let header = |kind, size: usize, of: windows::Win32::Foundation::LUID, id| {
        DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: kind, size: size as u32, adapterId: of, id }
    };
    let (mut paths, mut modes) = (0, 0);
    // SAFETY: the lists are as long as is said, and every question has its own size in it.
    unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes).ok().ok()?;
        let mut path = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        let (path_at, mode_at) = (path.as_mut_ptr(), mode.as_mut_ptr());
        QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut paths, path_at, &mut modes, mode_at, None)
            .ok()
            .ok()?;
        path.iter().take(paths as usize).find_map(|path| {
            let (from, to) = (path.sourceInfo, path.targetInfo);
            let mut called = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: header(
                    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(),
                    from.adapterId,
                    from.id,
                ),
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut called.header) != 0
                || called.viewGdiDeviceName != *name
            {
                return None;
            }
            let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
                header: header(
                    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                    size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(),
                    to.adapterId,
                    to.id,
                ),
                ..Default::default()
            };
            // In thousandths.
            (DisplayConfigGetDeviceInfo(&mut white.header) == 0)
                .then(|| white.SDRWhiteLevel as f32 / 1000.0)
        })
    }
}

/// Draws one triangle that covers all of the picture. White becomes white; what is brighter keeps
/// its hue and becomes as bright as it can be. Then the curve of a usual screen.
const SHADERS: &str = "
Texture2D<float4> screen : register(t0);

float4 corner(uint i : SV_VertexID) : SV_Position {
    return float4(i == 1 ? 3 : -1, i == 2 ? -3 : 1, 0, 1);
}

float4 look(float4 at : SV_Position) : SV_Target {
    float3 c = max(screen.Load(int3(at.xy, 0)).rgb / WHITE, 0);
    c /= max(1, max(c.r, max(c.g, c.b)));
    float3 low = c * 12.92, high = 1.055 * pow(c, 1 / 2.4) - 0.055;
    return float4(lerp(high, low, step(c, 0.0031308)), 1);
}
";

/// Turns pictures with 16 bits a colour into usual ones.
pub struct Tone {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    corner: ID3D11VertexShader,
    look: ID3D11PixelShader,
    made: ID3D11Texture2D,
    view: ID3D11RenderTargetView,
    size: (u32, u32),
}

impl Tone {
    pub fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        white: f32,
        size: (u32, u32),
    ) -> Result<Self> {
        let source = SHADERS.replace("WHITE", &format!("{white:.4}"));
        let bind = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
        let format = DXGI_FORMAT_B8G8R8A8_UNORM;
        let made = crate::windows::texture(device, size, format, D3D11_USAGE_DEFAULT, bind, 0)?;
        let (mut corner, mut look, mut view) = (None, None, None);
        // SAFETY: live objects of one device, and places that are there for as long as the calls.
        unsafe {
            let code = compiled(&source, s!("corner"), s!("vs_4_0"))?;
            device.CreateVertexShader(bytes(&code), None, Some(&mut corner))?;
            let code = compiled(&source, s!("look"), s!("ps_4_0"))?;
            device.CreatePixelShader(bytes(&code), None, Some(&mut look))?;
            device.CreateRenderTargetView(&made, None, Some(&mut view))?;
        }
        Ok(Self {
            device: device.clone(),
            context: context.clone(),
            corner: corner.context("no shader")?,
            look: look.context("no shader")?,
            view: view.context("no view")?,
            made,
            size,
        })
    }

    /// What is given back is the same one each time.
    pub fn picture(&self, from: &ID3D11Texture2D) -> Result<ID3D11Texture2D> {
        let mut screen = None;
        let whole = D3D11_VIEWPORT {
            Width: self.size.0 as f32,
            Height: self.size.1 as f32,
            MaxDepth: 1.0,
            ..Default::default()
        };
        // SAFETY: live objects of one device. Neither picture stays tied to the card's work, or the
        // next thing done with it would be refused.
        unsafe {
            self.device.CreateShaderResourceView(from, None, Some(&mut screen))?;
            self.context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.context.VSSetShader(&self.corner, None);
            self.context.PSSetShader(&self.look, None);
            self.context.PSSetShaderResources(0, Some(&[screen]));
            self.context.RSSetViewports(Some(&[whole]));
            self.context.OMSetRenderTargets(Some(&[Some(self.view.clone())]), None);
            self.context.Draw(3, 0);
            self.context.OMSetRenderTargets(Some(&[None]), None);
            self.context.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(self.made.clone())
    }
}

fn compiled(source: &str, entry: PCSTR, kind: PCSTR) -> Result<ID3DBlob> {
    let (mut code, mut said) = (None, None);
    // SAFETY: the source is as long as is said, and the places are there for as long as the call.
    let done = unsafe {
        let from = source.as_ptr().cast();
        let (code, said) = (&mut code, Some(&raw mut said));
        D3DCompile(from, source.len(), None, None, None, entry, kind, 0, 0, code, said)
    };
    let said = said.map(|said: ID3DBlob| String::from_utf8_lossy(bytes(&said)).into_owned());
    done.with_context(|| format!("a shader: {}", said.unwrap_or_default()))?;
    code.context("no shader")
}

fn bytes(blob: &ID3DBlob) -> &[u8] {
    // SAFETY: as long as it says, and there for as long as the blob.
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}
