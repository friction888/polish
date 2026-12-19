//! REAPER's own API: which clips sit on the track Polish Pitch is on, so a clip opens without capturing or a script.
//! CLAP reaches it through the host's `cockos.reaper_extension` (reaper_plugin.h), VST3 through
//! `IReaperHostApplication` on the host context (reaper_vst3_interfaces.h; nice-plug patched to pass it on).
//!
//! nice-plug's CLAP export doesn't hand the host to the plugin, so this module exports the CLAP entry itself (the
//! same factory as `nice_export_clap!`) and notes the host while the plugin is created.

use nice_plug::wrapper::clap::{CLAP_PLUGIN_FACTORY_ID, CLAP_VERSION, PluginDescriptor, Wrapper, clap_host, clap_plugin, clap_plugin_descriptor, clap_plugin_entry, clap_plugin_factory};
use std::cell::Cell;
use std::ffi::{CStr, c_char, c_void};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

const EXTENSION_ID: &CStr = c"cockos.reaper_extension";
/// `clap_get_reaper_context(host, PARENT_TRACK)` / `getReaperParent(PARENT_TRACK)` is the track a track FX sits on.
const PARENT_TRACK: i32 = 1;
/// `IReaperHostApplication`'s interface ID (DECLARE_CLASS_IID in reaper_vst3_interfaces.h).
const REAPER_HOST_IID: [u32; 4] = [0x79655E36, 0x77EE4267, 0xA573FEF7, 0x4912C27C];
const PATH_BUFFER: usize = 4096;
/// GetPlayState bits: 1 playing, 2 paused.
const PLAYING_OR_PAUSED: i32 = 3;

thread_local! {
    /// The host of the plugin being created on this thread, for `PolishPitch::default()`.
    static CREATING_HOST: Cell<*const clap_host> = const { Cell::new(std::ptr::null()) };
}

/// How this plugin can reach its host's REAPER API, if at all.
#[derive(Clone, Copy)]
pub enum Host {
    None,
    Clap(*const clap_host),
    Vst3(*mut ReaperHostApplication),
}

// SAFETY: the host outlives the plugin; it is only used from the host's main thread.
unsafe impl Send for Host {}
unsafe impl Sync for Host {}

impl Host {
    /// The CLAP host of the plugin being created on this thread, if any.
    pub fn creating() -> Host {
        let host = CREATING_HOST.with(Cell::get);
        if host.is_null() { Host::None } else { Host::Clap(host) }
    }

    /// REAPER's interface on a VST3 host context; `None` in other hosts.
    ///
    /// # Safety
    /// `context` must be the `FUnknown*` a VST3 host passed to `initialize()`.
    pub unsafe fn from_vst3(context: *mut c_void) -> Option<Host> {
        let mut found: *mut c_void = std::ptr::null_mut();
        // queryInterface is FUnknown's first method.
        // ponytail: the reference queryInterface adds is never released (one per plugin, the host app outlives it).
        unsafe {
            let unknown = context as *mut ReaperHostApplication;
            let query = (*(*unknown).vtable).query_interface;
            let ok = query(context, &interface_id(REAPER_HOST_IID), &mut found) == 0;
            (ok && !found.is_null()).then_some(Host::Vst3(found as *mut ReaperHostApplication))
        }
    }
}

/// A VST3 TUID from its four 32-bit words, in the byte order of this platform's VST3 SDK (COM order on Windows).
fn interface_id(words: [u32; 4]) -> [u8; 16] {
    let mut bytes = [0; 16];
    for (index, word) in words.iter().enumerate() {
        bytes[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    if cfg!(target_os = "windows") {
        bytes[0..4].reverse();
        bytes[4..8].swap(0, 1);
        bytes[4..8].swap(2, 3);
        bytes[4..8].rotate_left(2);
    }
    bytes
}

/// REAPER's `IReaperHostApplication`: FUnknown's three methods, then its own.
#[repr(C)]
pub struct ReaperHostApplication {
    vtable: *const ReaperHostVtable,
}

/// Layout only: every slot must be here for the later ones to line up.
#[repr(C)]
#[allow(dead_code)]
struct ReaperHostVtable {
    query_interface: unsafe extern "system" fn(*mut c_void, *const [u8; 16], *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_reaper_api: unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_void,
    get_reaper_parent: unsafe extern "system" fn(*mut c_void, u32) -> *mut c_void,
}

/// One clip on the plugin's track.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub name: String,
    pub path: PathBuf,
    pub position: f64,
    pub length: f64,
    pub offset: f64,
    pub play_rate: f64,
    /// Quarter notes per minute and quarter-note position at the clip's start.
    pub tempo: f64,
    pub beats: f64,
}

impl Clip {
    /// Polish Pitch reads WAV files at their own speed; anything else must be glued first.
    pub fn can_open(&self) -> bool {
        let is_wav = self.path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("wav"));
        is_wav && (self.play_rate - 1.0).abs() < 1e-9
    }

    /// Loading this clip where it sits.
    pub fn request(&self) -> crate::import::Request {
        crate::import::Request {
            path: self.path.clone(),
            position: Some(self.position),
            offset: self.offset,
            length: Some(self.length),
            tempo: (self.tempo > 0.0).then_some(self.tempo),
            beats: Some(self.beats),
        }
    }

    /// Names this clip's audio (file and stretch), for remembering its waveform.
    pub fn key(&self) -> String {
        format!("{}|{}|{}", self.path.display(), self.offset, self.length)
    }
}

type GetFunc = unsafe extern "C" fn(*const c_char) -> *mut c_void;

#[repr(C)]
struct ReaperPluginInfo {
    caller_version: i32,
    hwnd_main: *mut c_void,
    register: Option<unsafe extern "C" fn(*const c_char, *mut c_void) -> i32>,
    get_func: Option<GetFunc>,
}

enum Api {
    Clap(GetFunc),
    Vst3(*mut ReaperHostApplication),
}

/// REAPER's API for the track this plugin sits on.
pub struct Reaper {
    api: Api,
    track: *mut c_void,
}

// SAFETY: plain pointers into REAPER, used from REAPER's main thread only.
unsafe impl Send for Reaper {}

impl Reaper {
    /// Fails outside REAPER, before REAPER 6.80 (CLAP), or for a plugin that isn't a track FX. Main thread, after
    /// the plugin sits on its track (LESSONS 2026-11-27).
    pub fn connect(host: Host) -> Result<Reaper, &'static str> {
        let host = match host {
            Host::None => return Err("not REAPER"),
            Host::Clap(host) => host,
            Host::Vst3(reaper) => {
                // SAFETY: an IReaperHostApplication REAPER handed out; it lives as long as REAPER.
                let track = unsafe { ((*(*reaper).vtable).get_reaper_parent)(reaper as *mut c_void, PARENT_TRACK as u32) };
                return if track.is_null() { Err("not on a track") } else { Ok(Reaper { api: Api::Vst3(reaper), track }) };
            }
        };
        // SAFETY: a valid host per CLAP; the extension, when there, is a reaper_plugin_info_t.
        unsafe {
            let get_extension = (*host).get_extension.ok_or("host has no get_extension")?;
            let info = get_extension(host, EXTENSION_ID.as_ptr()) as *const ReaperPluginInfo;
            let get_func = info.as_ref().ok_or("not REAPER")?.get_func.ok_or("no GetFunc")?;
            let context = get_func(c"clap_get_reaper_context".as_ptr());
            if context.is_null() {
                return Err("REAPER older than 6.80");
            }
            let context: unsafe extern "C" fn(*const clap_host, i32) -> *mut c_void = std::mem::transmute(context);
            let track = context(host, PARENT_TRACK);
            if track.is_null() { Err("not on a track") } else { Ok(Reaper { api: Api::Clap(get_func), track }) }
        }
    }

    unsafe fn function<F: Copy>(&self, name: &CStr) -> Option<F> {
        let pointer = match self.api {
            Api::Clap(get_func) => unsafe { get_func(name.as_ptr()) },
            Api::Vst3(reaper) => unsafe { ((*(*reaper).vtable).get_reaper_api)(reaper as *mut c_void, name.as_ptr()) },
        };
        // SAFETY: the caller names F as the function's signature in reaper_plugin_functions.h.
        (!pointer.is_null()).then(|| unsafe { std::mem::transmute_copy(&pointer) })
    }

    /// REAPER's edit cursor (the yellow line) in song seconds, while REAPER is stopped; `None` while it plays.
    pub fn stopped_cursor(&self) -> Option<f64> {
        type PlayState = unsafe extern "C" fn() -> i32;
        type Cursor = unsafe extern "C" fn() -> f64;
        // SAFETY: signatures as in reaper_plugin_functions.h.
        unsafe {
            let playing = self.function::<PlayState>(c"GetPlayState")?() & PLAYING_OR_PAUSED != 0;
            if playing { None } else { Some(self.function::<Cursor>(c"GetCursorPosition")?()) }
        }
    }

    /// Moves REAPER's edit cursor to `seconds`, scrolling its view there.
    pub fn set_cursor(&self, seconds: f64) {
        type SetCursor = unsafe extern "C" fn(f64, bool, bool);
        // SAFETY: SetEditCurPos(double time, bool moveview, bool seekplay).
        unsafe {
            if let Some(set) = self.function::<SetCursor>(c"SetEditCurPos") {
                set(seconds, true, true);
            }
        }
    }

    /// The audio clips on this track, in timeline order.
    pub fn clips(&self) -> Vec<Clip> {
        type Count = unsafe extern "C" fn(*mut c_void) -> i32;
        type ItemAt = unsafe extern "C" fn(*mut c_void, i32) -> *mut c_void;
        type Pointer = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
        type FileName = unsafe extern "C" fn(*mut c_void, *mut c_char, i32);
        type Value = unsafe extern "C" fn(*mut c_void, *const c_char) -> f64;
        type Name = unsafe extern "C" fn(*mut c_void) -> *const c_char;
        type IsMidi = unsafe extern "C" fn(*mut c_void) -> bool;
        type TimeMap = unsafe extern "C" fn(*mut c_void, f64) -> f64;
        // SAFETY: signatures as in reaper_plugin_functions.h; pointers come from REAPER for this track.
        unsafe {
            let (Some(count), Some(item_at), Some(active_take), Some(source), Some(file_name), Some(item_value), Some(take_value), Some(take_name), Some(is_midi), Some(time_to_beats), Some(beats_to_time)) = (
                self.function::<Count>(c"CountTrackMediaItems"),
                self.function::<ItemAt>(c"GetTrackMediaItem"),
                self.function::<Pointer>(c"GetActiveTake"),
                self.function::<Pointer>(c"GetMediaItemTake_Source"),
                self.function::<FileName>(c"GetMediaSourceFileName"),
                self.function::<Value>(c"GetMediaItemInfo_Value"),
                self.function::<Value>(c"GetMediaItemTakeInfo_Value"),
                self.function::<Name>(c"GetTakeName"),
                self.function::<IsMidi>(c"TakeIsMIDI"),
                self.function::<TimeMap>(c"TimeMap2_timeToQN"),
                self.function::<TimeMap>(c"TimeMap2_QNToTime"),
            ) else {
                return Vec::new();
            };
            let mut clips = Vec::new();
            for index in 0..count(self.track) {
                let item = item_at(self.track, index);
                let take = if item.is_null() { item } else { active_take(item) };
                if take.is_null() || is_midi(take) {
                    continue;
                }
                let mut buffer = vec![0 as c_char; PATH_BUFFER];
                file_name(source(take), buffer.as_mut_ptr(), PATH_BUFFER as i32);
                let path = CStr::from_ptr(buffer.as_ptr()).to_string_lossy().into_owned();
                let name = take_name(take);
                let position = item_value(item, c"D_POSITION".as_ptr());
                // A null project is the current one.
                let beats = time_to_beats(std::ptr::null_mut(), position);
                let beat_seconds = beats_to_time(std::ptr::null_mut(), beats + 1.0) - position;
                clips.push(Clip {
                    name: if name.is_null() { String::new() } else { CStr::from_ptr(name).to_string_lossy().into_owned() },
                    path: PathBuf::from(path),
                    position,
                    length: item_value(item, c"D_LENGTH".as_ptr()),
                    offset: take_value(take, c"D_STARTOFFS".as_ptr()),
                    play_rate: take_value(take, c"D_PLAYRATE".as_ptr()),
                    tempo: if beat_seconds > 0.0 { 60.0 / beat_seconds } else { 0.0 },
                    beats,
                });
            }
            clips
        }
    }
}

// The CLAP entry, as `nice_export_clap!(PolishPitch)` makes it, plus noting the host in `create_plugin`.
static DESCRIPTOR: OnceLock<PluginDescriptor> = OnceLock::new();

fn descriptor() -> &'static PluginDescriptor {
    DESCRIPTOR.get_or_init(PluginDescriptor::for_plugin::<crate::PolishPitch>)
}

unsafe extern "C" fn get_plugin_count(_factory: *const clap_plugin_factory) -> u32 {
    1
}

unsafe extern "C" fn get_plugin_descriptor(_factory: *const clap_plugin_factory, index: u32) -> *const clap_plugin_descriptor {
    if index == 0 { descriptor().clap_plugin_descriptor() } else { std::ptr::null() }
}

unsafe extern "C" fn create_plugin(_factory: *const clap_plugin_factory, host: *const clap_host, plugin_id: *const c_char) -> *const clap_plugin {
    if plugin_id.is_null() || unsafe { CStr::from_ptr(plugin_id) } != descriptor().clap_id() {
        return std::ptr::null();
    }
    CREATING_HOST.with(|cell| cell.set(host));
    // SAFETY: as in nice_export_clap!: the Arc is released again in the wrapper's destroy().
    let plugin = unsafe { (*Arc::into_raw(Wrapper::<crate::PolishPitch>::new(host))).clap_plugin.as_ptr() };
    CREATING_HOST.with(|cell| cell.set(std::ptr::null()));
    plugin
}

static FACTORY: clap_plugin_factory = clap_plugin_factory {
    get_plugin_count: Some(get_plugin_count),
    get_plugin_descriptor: Some(get_plugin_descriptor),
    create_plugin: Some(create_plugin),
};

extern "C" fn init(_plugin_path: *const c_char) -> bool {
    nice_plug::wrapper::setup_logger::<crate::PolishPitch>();
    true
}

extern "C" fn deinit() {}

extern "C" fn get_factory(factory_id: *const c_char) -> *const c_void {
    if !factory_id.is_null() && unsafe { CStr::from_ptr(factory_id) } == CLAP_PLUGIN_FACTORY_ID {
        &FACTORY as *const _ as *const c_void
    } else {
        std::ptr::null()
    }
}

#[unsafe(no_mangle)]
#[used]
pub static clap_entry: clap_plugin_entry = clap_plugin_entry { clap_version: CLAP_VERSION, init: Some(init), deinit: Some(deinit), get_factory: Some(get_factory) };
