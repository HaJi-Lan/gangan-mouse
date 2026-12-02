use windows_sys::Win32::{Foundation::CloseHandle, System::Memory::*};

struct Mapping(MEMORY_MAPPED_VIEW_ADDRESS);

impl Drop for Mapping {
    fn drop(&mut self) { unsafe { UnmapViewOfFile(self.0); } }
}

pub(super) fn write(name: &str, len: usize, fill: impl FnOnce(&mut [u8]) -> Result<(), String>) -> Result<(), String> {
    if !name.starts_with("Local\\GanganMouseFrame-") || name.len() > 100 || name.contains('\0') {
        return Err("invalid shared frame name".into());
    }
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    unsafe {
        let handle = OpenFileMappingW(FILE_MAP_WRITE, 0, name.as_ptr());
        if handle.is_null() { return Err("shared frame mapping unavailable".into()); }
        let view = MapViewOfFile(handle, FILE_MAP_WRITE, 0, 0, len);
        CloseHandle(handle);
        if view.Value.is_null() { return Err("shared frame mapping unavailable".into()); }
        let mapping = Mapping(view);
        fill(std::slice::from_raw_parts_mut(mapping.0.Value.cast::<u8>(), len))
    }
}
