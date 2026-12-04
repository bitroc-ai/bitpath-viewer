use super::{
    ColorTransform, Info, Level, Reader, Slide, apply_color, checked_pixels, color_transform,
    from_argb, valid_mpp,
};
use crate::i18n::Text;
use anyhow::{Context, Result, bail, ensure};
use image::RgbaImage;
use libloading::Library;
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    path::{Path, PathBuf},
    ptr::NonNull,
};

type Handle = *mut c_void;

macro_rules! api {
    ($($name:ident: $ty:ty),+ $(,)?) => {
        struct Api {
            $($name: $ty,)+
            _library: Library,
        }

        impl Api {
            fn load(library: Library) -> Result<Self> {
                Ok(Self {
                    $($name: unsafe { *library.get::<$ty>(concat!("openslide_", stringify!($name), "\0").as_bytes())? },)+
                    _library: library,
                })
            }
        }
    }
}

// Resolve the OpenSlide 4 C ABI from the copy shipped beside the application.
api! {
    detect_vendor: unsafe extern "C" fn(*const c_char) -> *const c_char,
    open: unsafe extern "C" fn(*const c_char) -> Handle,
    close: unsafe extern "C" fn(Handle),
    get_error: unsafe extern "C" fn(Handle) -> *const c_char,
    get_level_count: unsafe extern "C" fn(Handle) -> c_int,
    get_level_dimensions: unsafe extern "C" fn(Handle, c_int, *mut i64, *mut i64),
    get_level_downsample: unsafe extern "C" fn(Handle, c_int) -> f64,
    get_property_value: unsafe extern "C" fn(Handle, *const c_char) -> *const c_char,
    read_region: unsafe extern "C" fn(Handle, *mut u32, i64, i64, c_int, i64, i64),
    get_associated_image_names: unsafe extern "C" fn(Handle) -> *const *const c_char,
    get_associated_image_dimensions: unsafe extern "C" fn(Handle, *const c_char, *mut i64, *mut i64),
    read_associated_image: unsafe extern "C" fn(Handle, *const c_char, *mut u32),
    get_icc_profile_size: unsafe extern "C" fn(Handle) -> i64,
    read_icc_profile: unsafe extern "C" fn(Handle, *mut c_void),
    get_associated_image_icc_profile_size: unsafe extern "C" fn(Handle, *const c_char) -> i64,
    read_associated_image_icc_profile: unsafe extern "C" fn(Handle, *const c_char, *mut c_void),
    cache_create: unsafe extern "C" fn(usize) -> Handle,
    set_cache: unsafe extern "C" fn(Handle, Handle),
    cache_release: unsafe extern "C" fn(Handle),
}

fn library_paths() -> Result<Vec<PathBuf>> {
    let executable = std::env::current_exe()?;
    let bin = executable.parent().context(Text::pair(
        "无法获取应用目录",
        "Couldn’t locate the application directory",
    ))?;
    #[cfg(target_os = "macos")]
    let paths = vec![
        bin.join("../Frameworks/libopenslide.1.dylib"),
        PathBuf::from("/opt/homebrew/opt/openslide/lib/libopenslide.1.dylib"),
        PathBuf::from("/usr/local/opt/openslide/lib/libopenslide.1.dylib"),
        PathBuf::from("libopenslide.1.dylib"),
    ];
    #[cfg(target_os = "windows")]
    let paths = vec![
        bin.join("bin/libopenslide-1.dll"),
        bin.join("libopenslide-1.dll"),
    ];
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let paths = vec![
        bin.join("libopenslide.so.1"),
        PathBuf::from("libopenslide.so.1"),
    ];
    Ok(paths)
}

fn load() -> Result<Api> {
    let mut failures = Vec::new();
    for path in library_paths()? {
        #[cfg(target_os = "windows")]
        let library = unsafe {
            use libloading::os::windows::{
                LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
                Library as WindowsLibrary,
            };
            WindowsLibrary::load_with_flags(
                &path,
                LOAD_LIBRARY_SEARCH_DEFAULT_DIRS | LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
            )
            .map(Into::into)
        };
        #[cfg(not(target_os = "windows"))]
        let library = unsafe { Library::new(&path) };

        match library.map_err(anyhow::Error::from).and_then(Api::load) {
            Ok(api) => return Ok(api),
            Err(error) => failures.push(format!("{}: {error}", path.display())),
        }
    }
    bail!(Text::pair(
        format!("无法加载 OpenSlide 4：{}", failures.join(" | ")),
        format!("Couldn’t load OpenSlide 4: {}", failures.join(" | "))
    ));
}

struct NativeSlide {
    handle: NonNull<c_void>,
    api: Api,
    levels: Vec<Level>,
    color: Option<ColorTransform>,
}

impl Drop for NativeSlide {
    fn drop(&mut self) {
        unsafe { (self.api.close)(self.handle.as_ptr()) };
    }
}

fn string(ptr: *const c_char) -> Option<String> {
    (!ptr.is_null()).then(|| {
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    })
}

pub(super) fn probe(path: &Path) -> Result<Option<Slide>> {
    let api = load()?;
    #[cfg(unix)]
    let name = {
        use std::os::unix::ffi::OsStrExt;
        CString::new(path.as_os_str().as_bytes())?
    };
    #[cfg(not(unix))]
    let name = CString::new(path.to_str().context(Text::pair(
        "OpenSlide 需要可表示为 UTF-8 的 Windows 路径",
        "OpenSlide requires a Windows path that can be encoded as UTF-8",
    ))?)?;

    let Some(vendor) = string(unsafe { (api.detect_vendor)(name.as_ptr()) }) else {
        return Ok(None);
    };
    let handle = NonNull::new(unsafe { (api.open)(name.as_ptr()) }).with_context(|| {
        Text::pair(
            format!("OpenSlide 无法打开 {vendor} 切片或其配套文件"),
            format!("OpenSlide couldn’t open the {vendor} slide or its companion files"),
        )
    })?;
    let mut reader = NativeSlide {
        handle,
        api,
        levels: Vec::new(),
        color: None,
    };
    reader.check()?;

    let count = unsafe { (reader.api.get_level_count)(handle.as_ptr()) };
    ensure!(
        (1..=256).contains(&count),
        Text::pair(
            "OpenSlide 层级数量无效",
            "Invalid OpenSlide pyramid level count"
        )
    );
    for index in 0..count {
        let (mut w, mut h) = (0, 0);
        let ds = unsafe {
            (reader.api.get_level_dimensions)(handle.as_ptr(), index, &mut w, &mut h);
            (reader.api.get_level_downsample)(handle.as_ptr(), index)
        };
        reader.check()?;
        ensure!(
            w > 0 && h > 0 && ds.is_finite() && ds >= 1.0,
            Text::pair(
                "OpenSlide 层级尺寸或下采样倍率无效",
                "Invalid OpenSlide level dimensions or downsampling factor"
            )
        );
        reader.levels.push(Level {
            width: w.try_into()?,
            height: h.try_into()?,
            downsample: [ds; 2],
        });
    }
    unsafe {
        let cache = (reader.api.cache_create)(48 * 1024 * 1024);
        if !cache.is_null() {
            (reader.api.set_cache)(handle.as_ptr(), cache);
            (reader.api.cache_release)(cache);
        }
    }
    let mpp = reader
        .property(c"openslide.mpp-x")
        .zip(reader.property(c"openslide.mpp-y"))
        .and_then(|(x, y)| valid_mpp(x.parse().ok()?, y.parse().ok()?));
    let mut names = unsafe { (reader.api.get_associated_image_names)(handle.as_ptr()) };
    let mut associated = Vec::new();
    if !names.is_null() {
        while let Some(name) = string(unsafe { *names }) {
            associated.push(name);
            names = unsafe { names.add(1) };
        }
    }
    reader.color = reader.profile(None)?;
    let info = Info {
        format: format!("OpenSlide · {vendor}"),
        levels: reader.levels.clone(),
        mpp,
        associated,
        has_icc: reader.color.is_some(),
    };
    Ok(Some(Slide {
        info,
        reader: Box::new(reader),
    }))
}

impl NativeSlide {
    fn check(&self) -> Result<()> {
        if let Some(error) = string(unsafe { (self.api.get_error)(self.handle.as_ptr()) }) {
            bail!("OpenSlide：{error}");
        }
        Ok(())
    }

    fn property(&self, key: &CStr) -> Option<String> {
        string(unsafe { (self.api.get_property_value)(self.handle.as_ptr(), key.as_ptr()) })
    }

    fn profile(&self, name: Option<&CStr>) -> Result<Option<ColorTransform>> {
        let handle = self.handle.as_ptr();
        let len = unsafe {
            match name {
                Some(name) => {
                    (self.api.get_associated_image_icc_profile_size)(handle, name.as_ptr())
                }
                None => (self.api.get_icc_profile_size)(handle),
            }
        };
        self.check()?;
        if len == 0 {
            return Ok(None);
        }
        ensure!(
            (1..=16 * 1024 * 1024).contains(&len),
            Text::pair(
                "OpenSlide ICC 配置长度无效",
                "Invalid OpenSlide ICC profile length"
            )
        );
        let mut bytes = vec![0u8; len as usize];
        unsafe {
            match name {
                Some(name) => (self.api.read_associated_image_icc_profile)(
                    handle,
                    name.as_ptr(),
                    bytes.as_mut_ptr().cast(),
                ),
                None => (self.api.read_icc_profile)(handle, bytes.as_mut_ptr().cast()),
            }
        }
        self.check()?;
        color_transform(&bytes).map(Some)
    }
}

impl Reader for NativeSlide {
    fn region(&mut self, index: usize, [x, y, w, h]: [u32; 4]) -> Result<RgbaImage> {
        let ds = self.levels[index].downsample;
        let mut pixels = vec![0; checked_pixels(w, h)?];
        unsafe {
            (self.api.read_region)(
                self.handle.as_ptr(),
                pixels.as_mut_ptr(),
                (f64::from(x) * ds[0]).round() as i64,
                (f64::from(y) * ds[1]).round() as i64,
                index as c_int,
                w.into(),
                h.into(),
            );
        }
        self.check()?;
        let mut image = from_argb(w, h, pixels);
        apply_color(&mut image, self.color.as_ref());
        Ok(image)
    }

    fn associated(&mut self, name: &str) -> Result<RgbaImage> {
        let name = CString::new(name)?;
        let (mut w, mut h) = (0, 0);
        unsafe {
            (self.api.get_associated_image_dimensions)(
                self.handle.as_ptr(),
                name.as_ptr(),
                &mut w,
                &mut h,
            )
        };
        self.check()?;
        let (w, h) = (u32::try_from(w)?, u32::try_from(h)?);
        let mut pixels = vec![0; checked_pixels(w, h)?];
        unsafe {
            (self.api.read_associated_image)(
                self.handle.as_ptr(),
                name.as_ptr(),
                pixels.as_mut_ptr(),
            )
        };
        self.check()?;
        let mut image = from_argb(w, h, pixels);
        let color = self.profile(Some(&name))?;
        apply_color(&mut image, color.as_ref());
        Ok(image)
    }
}
