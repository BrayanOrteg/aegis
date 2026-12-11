//! Which GPUs this PC has, according to Windows (DXCore). It only reads the
//! list: no GPU is opened.

use windows::Win32::Graphics::DXCore::{
    DXCORE_ADAPTER_ATTRIBUTE_D3D11_GRAPHICS, DXCoreAdapterProperty, DXCoreCreateAdapterFactory,
    DXCoreHardwareID, DedicatedAdapterMemory, DriverDescription, HardwareID, IDXCoreAdapter,
    IDXCoreAdapterFactory, IDXCoreAdapterList, IsHardware, IsIntegrated,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Amd,
    Nvidia,
    Intel,
    /// A virtual machine's adapter, mostly.
    Other,
}

impl Vendor {
    fn from_pci(id: u32) -> Vendor {
        match id {
            0x1002 => Vendor::Amd,
            0x10de => Vendor::Nvidia,
            0x8086 => Vendor::Intel,
            _ => Vendor::Other,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gpu {
    pub vendor: Vendor,
    pub vendor_id: u32,
    pub device_id: u32,
    pub name: String,
    pub integrated: bool,
    /// Its own memory, in bytes.
    pub memory: Option<u64>,
}

/// PCI device ids of one brand's discrete GPUs.
pub fn discrete(all: &[Gpu], vendor: Vendor) -> Vec<u32> {
    all.iter()
        .filter(|g| g.vendor == vendor && !g.integrated)
        .map(|g| g.device_id)
        .collect()
}

/// `None` when Windows cannot say, which is not the same as having none.
pub fn gpus() -> Option<Vec<Gpu>> {
    let mut out = Vec::new();
    unsafe {
        let factory: IDXCoreAdapterFactory = DXCoreCreateAdapterFactory().ok()?;
        let list: IDXCoreAdapterList = factory
            .CreateAdapterList(&[DXCORE_ADAPTER_ATTRIBUTE_D3D11_GRAPHICS])
            .ok()?;
        for i in 0..list.GetAdapterCount() {
            let a: IDXCoreAdapter = list.GetAdapter(i).ok()?;
            if !flag(&a, IsHardware)? {
                continue; // Microsoft's software renderer
            }
            let mut id = DXCoreHardwareID::default();
            a.GetProperty(
                HardwareID,
                size_of::<DXCoreHardwareID>(),
                (&raw mut id).cast(),
            )
            .ok()?;
            out.push(Gpu {
                vendor: Vendor::from_pci(id.vendorID),
                vendor_id: id.vendorID,
                device_id: id.deviceID,
                name: text(&a, DriverDescription).unwrap_or_default(),
                integrated: flag(&a, IsIntegrated)?,
                memory: number(&a, DedicatedAdapterMemory),
            });
        }
    }
    Some(out)
}

unsafe fn flag(a: &IDXCoreAdapter, p: DXCoreAdapterProperty) -> Option<bool> {
    let mut v = 0u8;
    unsafe { a.GetProperty(p, 1, (&raw mut v).cast()) }.ok()?;
    Some(v != 0)
}

unsafe fn number(a: &IDXCoreAdapter, p: DXCoreAdapterProperty) -> Option<u64> {
    let mut v = 0u64;
    unsafe { a.GetProperty(p, size_of::<u64>(), (&raw mut v).cast()) }.ok()?;
    Some(v)
}

unsafe fn text(a: &IDXCoreAdapter, p: DXCoreAdapterProperty) -> Option<String> {
    let mut buf = vec![0u8; unsafe { a.GetPropertySize(p) }.ok()?];
    unsafe { a.GetProperty(p, buf.len(), buf.as_mut_ptr().cast()) }.ok()?;
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    Some(String::from_utf8_lossy(&buf[..end]).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A laptop: the integrated GPU must not be read as a discrete one.
    #[test]
    fn integrated_gpus_are_left_out() {
        let gpu = |id, device_id, integrated| Gpu {
            vendor: Vendor::from_pci(id),
            vendor_id: id,
            device_id,
            name: String::new(),
            integrated,
            memory: None,
        };
        let all = [
            gpu(0x1002, 0x1681, true),
            gpu(0x1002, 0x7480, false),
            gpu(0x8086, 0x46a6, true),
        ];
        assert_eq!(discrete(&all, Vendor::Amd), [0x7480]);
        assert!(discrete(&all, Vendor::Intel).is_empty());
        assert!(discrete(&all, Vendor::Nvidia).is_empty());
    }
}
