use crate::{profile::Result, wide};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::windows::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
};
use windows::{
    core::{w, BOOL, PCWSTR},
    Win32::{
        Foundation::*,
        System::{Com::*, Registry::*},
        UI::{Controls::*, TextServices::*, WindowsAndMessaging::*},
    },
};
mod cleanup_task;
mod journal;
mod language_list;
mod logon_task;
mod permissions;
pub mod progress;
mod transaction;
mod update_task;
pub const SERVICE: &str = "{8912696E-8A31-4DF3-A7BC-0261F3B6A147}";
pub fn install_root() -> PathBuf {
    PathBuf::from(std::env::var_os("ProgramFiles").expect("Program Files")).join(crate::brand::FOLDER)
}
/// Where builds before the rename installed. An update retires it once the new install is in place.
pub fn legacy_root() -> PathBuf {
    PathBuf::from(std::env::var_os("ProgramFiles").expect("Program Files")).join(crate::brand::LEGACY_FOLDER)
}
/// A registered DLL this installer may replace or remove: the current install's or the one from before the rename.
fn owned_dll(dll: &Path, target: &Path) -> bool {
    dll.starts_with(target) || dll.starts_with(legacy_root())
}
/// The recorded choices of this install, or of the one from before the rename that it updates.
fn installed_state(target: &Path) -> Result<Option<crate::installation::Installed>> {
    match crate::installation::load(target)? {
        Some(state) => Ok(Some(state)),
        None if target == install_root() => crate::installation::load(&legacy_root()),
        None => Ok(None),
    }
}
fn safe_tree(root: &Path) -> Result<()> {
    if root.exists() && fs::symlink_metadata(root)?.file_attributes() & 0x400 != 0 {
        return Err(format!("目錄是連結或 junction，未進行清理：{}", root.display()).into());
    }
    Ok(())
}
fn children(root: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    safe_tree(root)?;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            children(&path, out)?;
        }
        out.push(path);
    }
    Ok(())
}
/// Deletes a file or folder for good. What is still in use, such as a DLL loaded by an open
/// program, stays and is queued for Windows to delete at the next restart (that needs an
/// administrator; elsewhere it simply stays). Returns how many files stayed. Never follows
/// reparse points.
pub fn remove_tree(root: &Path) -> Result<usize> {
    if !root.exists() {
        return Ok(0);
    }
    let mut paths = Vec::new();
    if fs::symlink_metadata(root)?.is_dir() {
        children(root, &mut paths)?;
    }
    paths.push(root.to_owned());
    let mut busy = 0;
    for path in paths {
        let directory = path.is_dir();
        let remove = |path: &Path| {
            if directory {
                fs::remove_dir(path)
            } else {
                fs::remove_file(path)
            }
        };
        if remove(&path).is_ok() {
            continue;
        }
        if let Ok(metadata) = fs::metadata(&path) {
            let mut permissions = metadata.permissions();
            if permissions.readonly() {
                #[allow(clippy::permissions_set_readonly_false)]
                permissions.set_readonly(false);
                if fs::set_permissions(&path, permissions).is_ok() && remove(&path).is_ok() {
                    continue;
                }
            }
        }
        if path.exists() {
            busy += usize::from(!directory);
            let _ = delete_once_at_reboot(&path);
        }
    }
    Ok(busy)
}
/// Versions before 0.12.1 moved removed items into a `.deleted_files` folder beside them,
/// uninstalls the whole program; only those `<hex stamp>-<name>` entries are removed.
fn purge_parked(target: &Path) -> usize {
    let (Some(parent), Some(name)) = (target.parent(), target.file_name()) else {
        return 0;
    };
    let archive = parent.join(".deleted_files");
    let suffix = format!("-{}", name.to_string_lossy());
    let Ok(entries) = fs::read_dir(&archive) else {
        return 0;
    };
    let mut busy = 0;
    for entry in entries.flatten() {
        let entry_name = entry.file_name().to_string_lossy().into_owned();
        if entry_name.strip_suffix(&suffix).is_some_and(|stamp| {
            !stamp.is_empty() && stamp.bytes().all(|b| b.is_ascii_hexdigit())
        }) {
            busy += remove_tree(&entry.path()).unwrap_or(1);
        }
    }
    // Only an archive left empty goes; anything else in it is not ours.
    let _ = fs::remove_dir(&archive);
    busy
}
fn files(root: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    children(root, &mut out)?;
    Ok(out.into_iter().filter(|p| p.is_file()).collect())
}
fn digest(path: &Path) -> Result<String> {
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut block = [0u8; 65536];
    loop {
        let read = file.read(&mut block)?;
        if read == 0 {
            break;
        }
        hash.update(&block[..read]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
pub fn verified_package(package: &Path) -> Result<Vec<PathBuf>> {
    let mut listed = Vec::new();
    for line in fs::read_to_string(package.join("SHA256SUMS.txt"))?.lines() {
        let (hash, name) = line.split_once("  ").ok_or("校驗清單格式有誤。")?;
        let relative = Path::new(name);
        if relative.is_absolute()
            || relative
                .components()
                .any(|p| !matches!(p, std::path::Component::Normal(_)))
        {
            return Err("安裝包含有不合法的路徑。".into());
        }
        let source = package.join(relative);
        if digest(&source)? != hash {
            return Err(format!("安裝包檔案校驗失敗：{name}").into());
        }
        listed.push(relative.to_owned());
    }
    for required in [
        "x64/Featherkey.dll",
        "x86/Featherkey.dll",
        "ui/Featherkey.UI.exe",
        // The built-in model set of MODEL-SOURCES.json, as upstream's app carries it.
        "data/models/builtin/bigram.winmap",
        "data/models/builtin/classes.sjc",
        "data/models/builtin/kn.sjkn",
        "data/models/builtin/trigram.sjt3",
        "data/models/builtin/trigram-chat.sjt3",
        "data/models/builtin/tinylm.sjtl",
        "data/models/builtin/colloquial.sjlm",
        // Optional to the core (a missing file silently turns its feature off), so the package must
        // carry them, as upstream's check-app requires the image and digits.tsv.
        "data/lexicon-core.sjlx",
        "data/digits.tsv",
        "data/english.tsv",
        "data/packs/acg-add.tsv",
        "data/packs/quotes-add.tsv",
        "data/packs/it-add.tsv",
        "data/packs/beauty-add.tsv",
        "data/packs/meme-add.tsv",
        "data/mixed-words.tsv",
        "tools/featherkey-manager.exe",
        "tools/featherkey-core.exe",
        "安裝輕羽注音.exe",
        // Copied beside the installed versions as launchers.
        "scripts/settings.cmd",
        "scripts/uninstall.cmd",
    ] {
        if !listed.contains(&PathBuf::from(required)) {
            return Err(format!("安裝包缺少 {required}").into());
        }
    }
    if listed
        .iter()
        .any(|p| p.starts_with("data/models") && !p.starts_with("data/models/builtin/"))
    {
        return Err("安裝包只內建一套模型；其他配套由使用者另行取得。".into());
    }
    Ok(listed)
}
fn regsvr(dll: &Path, arch: &str, remove: bool) -> Result<()> {
    regsvr_selected(dll, arch, remove, 3)
}
fn regsvr_selected(dll: &Path, arch: &str, remove: bool, keyboards: u32) -> Result<()> {
    let system = if arch == "x64" {
        "System32"
    } else {
        "SysWOW64"
    };
    let executable = PathBuf::from(std::env::var_os("WINDIR").unwrap())
        .join(system)
        .join("regsvr32.exe");
    let mut command = Command::new(executable);
    command.env("SHANJIE_INSTALL_KEYBOARDS", keyboards.to_string());
    command.creation_flags(0x08000000).arg("/s");
    if remove {
        command.arg("/u");
    }
    let status = command.arg(dll).status()?;
    if !status.success() {
        return Err(format!("TSF {arch} 註冊操作失敗：{status}").into());
    }
    Ok(())
}
fn registry_dll(view: REG_SAM_FLAGS) -> Result<Option<PathBuf>> {
    unsafe {
        let key = wide(&format!(
            "SOFTWARE\\Classes\\CLSID\\{SERVICE}\\InprocServer32"
        ));
        let mut handle = HKEY::default();
        let result = RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            Some(0),
            KEY_READ | view,
            &mut handle,
        );
        if result == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        result.ok()?;
        let mut data = [0u16; 32768];
        let mut size = (data.len() * 2) as u32;
        let result = RegQueryValueExW(
            handle,
            None,
            None,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        );
        let _ = RegCloseKey(handle);
        result.ok()?;
        Ok(Some(PathBuf::from(String::from_utf16(
            &data[..size as usize / 2 - 1],
        )?)))
    }
}
/// Uninstalling may not take a language's last input method: Windows would drop the language.
pub fn check_removable() -> Result<()> {
    if let Some(tag) = language_list::sole_language(&language_list::read()?) {
        let name = if tag.eq_ignore_ascii_case("zh-Hant-TW") { "中文（台灣）" } else { tag };
        return Err(format!(
            "{name}目前只有輕羽注音一種輸入法，移除後 Windows 會把這個語言一併拿掉。\n請先到「設定 > 時間與語言 > 語言與地區」為{name}加入其他輸入法（例如微軟注音），再解除安裝。沒有修改任何設定。"
        )
        .into());
    }
    Ok(())
}
/// Adds the chosen keyboards to the user's input list (removing the other one), or removes both.
pub fn profiles(remove: bool) -> Result<()> {
    reject_live_test_mutation()?;
    let mask = if remove {
        0
    } else {
        crate::installation::load(&install_root())?
            .and_then(|state| state.keyboards)
            .ok_or("請先透過安裝工具選擇鍵盤配置。")?
    };
    set_listed(mask)
}
/// Leaves exactly `mask` of Shanjie's keyboards in the user's input list. Windows appends what
/// it adds; everything else in the list is left to Windows.
fn set_listed(mask: u32) -> Result<()> {
    let removed = language_list::mask(&language_list::read()?) & !mask;
    if removed != 0 {
        profiles_selected(removed, true)?;
    }
    profiles_selected(mask, false)?;
    let listed = language_list::mask(&language_list::read()?);
    if listed != mask {
        return Err(format!("Windows 輸入法清單未更新：預期輕羽注音配置 {mask}，實際 {listed}。").into());
    }
    Ok(())
}
fn profiles_selected(mask: u32, remove: bool) -> Result<()> {
    if mask == 0 {
        return Ok(());
    }
    unsafe {
        use windows::{
            core::PCSTR,
            Win32::System::LibraryLoader::{
                GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
            },
        };
        let module = LoadLibraryExW(w!("input.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        let address = GetProcAddress(module, PCSTR(c"InstallLayoutOrTip".as_ptr().cast()))
            .ok_or("Windows 缺少 InstallLayoutOrTip。")?;
        let install: unsafe extern "system" fn(PCWSTR, u32) -> BOOL = std::mem::transmute(address);
        let result = install(
            PCWSTR(wide(&crate::installation::tips(mask)).as_ptr()),
            remove as u32,
        );
        FreeLibrary(module)?;
        if !result.as_bool() {
            return Err("Windows 無法更新輕羽注音清單。".into());
        }
    }
    Ok(())
}
const APP_KEY: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Featherkey";
const LEGACY_APP_KEY: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Shanjie";
/// The logon, update-check and cleanup tasks of builds before the rename.
const LEGACY_TASKS: [&str; 3] = ["\\ShanjieCore", "\\ShanjieUpdateCheck", "\\ShanjieCleanup"];
const RUN_KEY: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run";
/// Versions before the logon task started the core from this Run value; removing it keeps one launcher.
unsafe fn remove_run_entry() -> Result<()> {
    let mut key = HKEY::default();
    let status = RegOpenKeyExW(
        HKEY_LOCAL_MACHINE,
        PCWSTR(wide(RUN_KEY).as_ptr()),
        Some(0),
        KEY_SET_VALUE | KEY_WOW64_64KEY,
        &mut key,
    );
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    status.ok()?;
    let status = RegDeleteValueW(key, w!("ShanjieCore"));
    let _ = RegCloseKey(key);
    if status == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        status.ok().map_err(Into::into)
    }
}
unsafe fn app_entry(target: &Path, binaries: &Path) -> Result<()> {
    let mut key = HKEY::default();
    RegCreateKeyExW(
        HKEY_LOCAL_MACHINE,
        PCWSTR(wide(APP_KEY).as_ptr()),
        Some(0),
        None,
        REG_OPTION_NON_VOLATILE,
        KEY_ALL_ACCESS | KEY_WOW64_64KEY,
        None,
        &mut key,
        None,
    )
    .ok()?;
    let result = (|| -> Result<()> {
        for (name, value) in [
            ("DisplayName", crate::brand::NAME.to_owned()),
            ("DisplayVersion", env!("CARGO_PKG_VERSION").to_owned()),
            ("InstallLocation", target.to_string_lossy().into_owned()),
            (
                "DisplayIcon",
                format!("{},0", binaries.join("ui").join("Featherkey.UI.exe").display()),
            ),
            (
                "UninstallString",
                format!(
                    "\"{}\" --uninstall",
                    binaries.join("ui").join("Featherkey.UI.exe").display()
                ),
            ),
        ] {
            let value = wide(&value);
            RegSetValueExW(
                key,
                PCWSTR(wide(name).as_ptr()),
                Some(0),
                REG_SZ,
                Some(std::slice::from_raw_parts(
                    value.as_ptr().cast(),
                    value.len() * 2,
                )),
            )
            .ok()?;
        }
        for name in ["NoModify", "NoRepair"] {
            RegSetValueExW(
                key,
                PCWSTR(wide(name).as_ptr()),
                Some(0),
                REG_DWORD,
                Some(&1u32.to_le_bytes()),
            )
            .ok()?;
        }
        Ok(())
    })();
    RegCloseKey(key).ok()?;
    result
}
pub fn choose_keyboard(target: &Path, explicit: Option<u32>, choose: bool) -> Result<Option<u32>> {
    if let Some(mask) = explicit {
        if !matches!(mask, 1 | 2) {
            return Err("請選擇 standard 或 eten。".into());
        }
        return Ok(Some(mask));
    }
    if !choose {
        if let Some(mask) = installed_state(target)?
            .and_then(|state| state.keyboards)
            .filter(|mask| matches!(mask, 1 | 2))
        {
            return Ok(Some(mask));
        }
    }
    let standard = crate::installation::registered(KEY_WOW64_64KEY)?;
    let eten = crate::installation::registered(KEY_WOW64_32KEY)?;
    let user = crate::registry_snapshot::capture(transaction::locations()[6].clone())?;
    let listed = crate::installation::listed(&user);
    let current = if standard != eten {
        "目前鍵盤註冊不一致，這次會依你的選擇修復。"
    } else if listed == 3 {
        "目前清單有標準注音與倚天。"
    } else if listed == 1 {
        "目前清單有標準注音。"
    } else if listed == 2 {
        "目前清單有倚天。"
    } else {
        "請選擇要安裝的鍵盤配置。"
    };
    let content = wide(&format!(
        "{current}\n只安裝選定的配置，個人詞庫與輸入偏好會保留。"
    ));
    let standard_label = wide("標準注音\n大千式排列，一般注音鍵盤");
    let eten_label = wide("倚天注音\n倚天式排列");
    let buttons = [
        TASKDIALOG_BUTTON {
            nButtonID: 101,
            pszButtonText: PCWSTR(standard_label.as_ptr()),
        },
        TASKDIALOG_BUTTON {
            nButtonID: 102,
            pszButtonText: PCWSTR(eten_label.as_ptr()),
        },
    ];
    let config = TASKDIALOGCONFIG {
        cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_USE_COMMAND_LINKS | TDF_ALLOW_DIALOG_CANCELLATION,
        dwCommonButtons: TDCBF_CANCEL_BUTTON,
        pszWindowTitle: w!("安裝輕羽注音"),
        pszMainInstruction: w!("選擇要安裝的鍵盤配置"),
        pszContent: PCWSTR(content.as_ptr()),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        nDefaultButton: 101,
        ..Default::default()
    };
    let mut pressed = 0;
    unsafe { TaskDialogIndirect(&config, Some(&mut pressed), None, None)? };
    Ok(match pressed {
        101 => Some(1),
        102 => Some(2),
        _ => None,
    })
}
/// What the setup window shows before installing. Reads only, so it runs unelevated.
pub fn status(target: &Path) -> Result<serde_json::Value> {
    let locations = transaction::locations();
    let mut app = crate::registry_snapshot::capture(locations[7].clone())?;
    if app.tree.is_none() {
        // An update from before the rename still counts as an update.
        app = crate::registry_snapshot::capture(crate::registry_snapshot::Location::tree(false, KEY_WOW64_64KEY, LEGACY_APP_KEY))?;
    }
    let installed = app
        .tree
        .as_ref()
        .and_then(|tree| tree.values.get("DisplayVersion"))
        .map(|value| {
            let units: Vec<u16> = value
                .bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16_lossy(&units).trim_end_matches('\0').to_owned()
        });
    let user = crate::registry_snapshot::capture(locations[6].clone())?;
    Ok(serde_json::json!({
        "package_version": env!("CARGO_PKG_VERSION"),
        "installed_version": installed,
        "target": target,
        // A damaged record is reported by the install itself; here it only hides the choice.
        "keyboards": installed_state(target).ok().flatten().and_then(|state| state.keyboards),
        "registered64": crate::installation::registered(KEY_WOW64_64KEY)?,
        "registered32": crate::installation::registered(KEY_WOW64_32KEY)?,
        "listed": crate::installation::listed(&user),
    }))
}
pub fn install(
    package: &Path,
    target: &Path,
    explicit: Option<u32>,
    choose: bool,
) -> Result<Option<usize>> {
    reject_live_test_mutation()?;
    if !unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() } {
        return Err("請以系統管理員身分安裝輕羽注音。".into());
    }
    let _owner = install_owner()?;
    progress::step("Verify", "started", "");
    let entries = verified_package(package)?;
    progress::step("Verify", "succeeded", "");
    let Some(keyboards) = choose_keyboard(target, explicit, choose)? else {
        return Ok(None);
    };
    safe_tree(target)?;
    safe_tree(&target.join("versions"))?;
    // Reject external registrations before staging any version.
    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        if registry_dll(view)?
            .as_ref()
            .is_some_and(|path| !owned_dll(path, target))
        {
            return Err("既有輕羽注音 DLL 路徑超出安裝目錄。".into());
        }
    }
    fs::create_dir_all(target)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let version = format!(
        "{}-{stamp:x}",
        &digest(&package.join("x64/Featherkey.dll"))?[..16]
    );
    let binaries = target.join("versions").join(&version);
    fs::create_dir_all(&binaries)?;
    progress::step("Copy", "started", "");
    let staging = (|| -> Result<()> {
        for (done, relative) in entries.iter().enumerate() {
            let destination = binaries.join(relative);
            fs::create_dir_all(destination.parent().unwrap())?;
            fs::copy(package.join(relative), destination)?;
            if done % 25 == 0 {
                progress::count("Copy", done, entries.len());
            }
        }
        fs::copy(
            package.join("SHA256SUMS.txt"),
            binaries.join("SHA256SUMS.txt"),
        )?;
        Ok(())
    })();
    if let Err(error) = staging {
        let _ = remove_tree(&binaries);
        return Err(error);
    }
    progress::step("Copy", "succeeded", "");
    let backup = target
        .join(".installer-recovery")
        .join(format!("{stamp:x}"));
    safe_tree(&target.join(".installer-recovery"))?;
    let result = transaction::execute(&mut transaction::Native {
        target,
        package,
        binaries: &binaries,
        version: &version,
        keyboards,
        backup: &backup,
        previous: None,
    });
    if let Err(error) = result {
        if transaction::rolled_back(&backup) {
            let _ = remove_tree(&binaries);
        }
        return Err(error);
    }
    // Only a fully validated transaction may retire an old version.
    progress::step("Cleanup", "started", "");
    let mut left = retire_superseded(target, &version, &backup)?;
    let empty = retire_legacy(target, &mut left)?;
    // A reinstall over an earlier uninstall replaces its cleanup with this one.
    cleanup_task::schedule(&left.paths, &empty)?;
    let pending = left.files;
    progress::step("Cleanup", "succeeded", "");
    Ok(Some(pending))
}
/// What a cleanup could not delete yet: files open programs still hold, and the top-level
/// paths that contain them.
#[derive(Default)]
struct Leftover {
    files: usize,
    paths: Vec<PathBuf>,
}
impl Leftover {
    fn remove(&mut self, path: &Path) -> Result<()> {
        let busy = remove_tree(path)?;
        if busy > 0 || path.exists() {
            self.files += busy;
            self.paths.push(path.to_owned());
        }
        Ok(())
    }
    /// A client DLL or an open mapped lexicon can still depend on the core and other data beside it.
    /// Keep the version together until the cleanup task can remove it at the next sign-in or boot.
    fn retire_version(&mut self, path: &Path) -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{
            DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE,
        };

        safe_tree(path)?;
        let data = path.join("data");
        safe_tree(&data)?;
        let lexicon = data.join("lexicon-core.sjlx");
        // DELETE access conflicts with the mapper's FILE_SHARE_READ. Keep that access
        // until the image has been unlinked so a new mapper cannot begin in between.
        let lexicon_guard = match fs::OpenOptions::new()
            .access_mode(DELETE.0)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&lexicon)
        {
            Ok(file) => Some(file),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => {
                self.files += 1;
                self.paths.push(path.to_owned());
                return Ok(());
            }
        };

        let mut held = 0;
        for arch in ["x64", "x86", "arm64"] {
            for name in [crate::brand::DLL, crate::brand::LEGACY_DLL] {
                let dll = path.join(arch).join(name);
                if dll.exists() && fs::remove_file(&dll).is_err() {
                    held += 1;
                }
            }
        }
        if held == 0 {
            if let Some(guard) = lexicon_guard {
                let removed = fs::remove_file(&lexicon);
                drop(guard);
                if removed.is_err_and(|error| error.kind() != std::io::ErrorKind::NotFound) {
                    self.files += 1;
                    self.paths.push(path.to_owned());
                    return Ok(());
                }
            }
            return self.remove(path);
        }
        self.files += held;
        self.paths.push(path.to_owned());
        Ok(())
    }
}
/// After a fully validated update only the newest install remains: other versions, files
/// earlier versions left in the install folder, and older recovery checkpoints all go.
fn retire_superseded(target: &Path, version: &str, current_backup: &Path) -> Result<Leftover> {
    let mut left = Leftover::default();
    for entry in fs::read_dir(target.join("versions"))? {
        let entry = entry?;
        if entry.file_name() != version {
            left.retire_version(&entry.path())?;
        }
    }
    for entry in fs::read_dir(target)? {
        let entry = entry?;
        if ![
            "versions",
            "installed.json",
            "ui-path.txt",
            "manager-path.txt",
            "settings.cmd",
            "uninstall.cmd",
            ".installer-recovery",
        ]
        .contains(&entry.file_name().to_string_lossy().as_ref())
        {
            left.remove(&entry.path())?;
        }
    }
    let recovery = target.join(".installer-recovery");
    if recovery.exists() {
        for entry in fs::read_dir(&recovery)? {
            let path = entry?.path();
            if path != current_backup {
                left.remove(&path)?;
            }
        }
    }
    left.files += purge_parked(target);
    Ok(left)
}
/// Retires an install from before the rename (`%ProgramFiles%\\Shanjie`) once this one is in place:
/// its Installed Apps entry, scheduled tasks and files. Returns the folders to remove once empty;
/// what open programs still hold is added to `left` for the cleanup task.
fn retire_legacy(target: &Path, left: &mut Leftover) -> Result<Vec<PathBuf>> {
    let legacy = legacy_root();
    if legacy == target {
        return Ok(Vec::new());
    }
    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        delete_key(HKEY_LOCAL_MACHINE, LEGACY_APP_KEY, view)?;
    }
    for task in LEGACY_TASKS {
        logon_task::delete(task)?;
    }
    if !legacy.exists() {
        return Ok(Vec::new());
    }
    safe_tree(&legacy)?;
    let versions = legacy.join("versions");
    safe_tree(&versions)?;
    if versions.exists() {
        for entry in fs::read_dir(&versions)? {
            left.retire_version(&entry?.path())?;
        }
    }
    for entry in fs::read_dir(&legacy)? {
        let path = entry?.path();
        if path != versions {
            left.remove(&path)?;
        }
    }
    let _ = fs::remove_dir(&versions);
    let _ = fs::remove_dir(&legacy);
    left.files += purge_parked(&legacy);
    Ok(vec![versions, legacy])
}
fn delete_once_at_reboot(path: &Path) -> Result<()> {
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
    unsafe {
        MoveFileExW(
            PCWSTR(crate::wide(&path.to_string_lossy()).as_ptr()),
            PCWSTR::null(),
            MOVEFILE_DELAY_UNTIL_REBOOT,
        )?;
    }
    Ok(())
}
fn install_owner() -> Result<InstallOwner> {
    use windows::Win32::System::Threading::*;
    let handle = unsafe { CreateMutexW(None, false, w!("Global\\ShanjieWindowsInstaller"))? };
    let status = unsafe { WaitForSingleObject(handle, 0) };
    if status != WAIT_OBJECT_0 && status != WAIT_ABANDONED {
        unsafe {
            CloseHandle(handle)?;
        }
        return Err("另一個輕羽注音安裝或移除作業正在進行，請稍後重試。".into());
    }
    Ok(InstallOwner(handle))
}
struct InstallOwner(HANDLE);
impl Drop for InstallOwner {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::System::Threading::ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}
pub enum UserData {
    Ask,
    Keep,
    Delete,
}
fn choose_data(policy: UserData) -> Option<bool> {
    match policy {
        UserData::Keep => Some(false),
        UserData::Delete => Some(true),
        UserData::Ask => unsafe {
            match MessageBoxW(None,w!("要一併移除個人詞庫、選字學習與設定嗎？\n\n是：移除程式與全部個人資料。\n否：移除程式與設定，保留詞庫和學習供重新安裝使用。\n取消：不進行解除安裝。"),w!("解除安裝輕羽注音"),MB_YESNOCANCEL|MB_ICONQUESTION|MB_DEFBUTTON3){IDYES=>Some(true),IDNO=>Some(false),_=>None}
        },
    }
}
fn delete_key(root: HKEY, name: &str, view: REG_SAM_FLAGS) -> Result<()> {
    unsafe {
        let mut h = HKEY::default();
        let status = RegOpenKeyExW(
            root,
            PCWSTR(wide(name).as_ptr()),
            Some(0),
            KEY_ALL_ACCESS | view,
            &mut h,
        );
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        status.ok()?;
        let result = RegDeleteTreeW(h, None);
        let _ = RegCloseKey(h);
        result.ok()?;
        let status = RegDeleteKeyExW(root, PCWSTR(wide(name).as_ptr()), view.0, None);
        if status != ERROR_FILE_NOT_FOUND {
            status.ok()?;
        }
        Ok(())
    }
}
unsafe fn remove_user_profiles() -> Result<()> {
    use windows::core::PWSTR;
    let mut root = HKEY::default();
    let status = RegOpenKeyExW(
        HKEY_CURRENT_USER,
        w!("Control Panel\\International\\User Profile"),
        Some(0),
        KEY_READ,
        &mut root,
    );
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    status.ok()?;
    let result = (|| -> Result<()> {
        let mut index = 0;
        loop {
            let mut language = [0u16; 256];
            let mut length = language.len() as u32;
            let status = RegEnumKeyExW(
                root,
                index,
                Some(PWSTR(language.as_mut_ptr())),
                &mut length,
                None,
                None,
                None,
                None,
            );
            if status == ERROR_NO_MORE_ITEMS {
                break;
            }
            status.ok()?;
            index += 1;
            let mut key = HKEY::default();
            RegOpenKeyExW(
                root,
                PCWSTR(language.as_ptr()),
                Some(0),
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                &mut key,
            )
            .ok()?;
            let result = (|| -> Result<()> {
                let mut index = 0;
                loop {
                    let mut name = [0u16; 16384];
                    let mut length = name.len() as u32;
                    let status = RegEnumValueW(
                        key,
                        index,
                        Some(PWSTR(name.as_mut_ptr())),
                        &mut length,
                        None,
                        None,
                        None,
                        None,
                    );
                    if status == ERROR_NO_MORE_ITEMS {
                        break;
                    }
                    status.ok()?;
                    if String::from_utf16(&name[..length as usize])?
                        .to_ascii_uppercase()
                        .contains(&format!(":{SERVICE}"))
                    {
                        RegDeleteValueW(key, PCWSTR(name.as_ptr())).ok()?;
                    } else {
                        index += 1;
                    }
                }
                Ok(())
            })();
            RegCloseKey(key).ok()?;
            result?;
        }
        Ok(())
    })();
    RegCloseKey(root).ok()?;
    result
}
/// Version folder that TSF currently loads, from the 64-bit registration.
pub fn current_binaries() -> Result<Option<PathBuf>> {
    Ok(registry_dll(KEY_WOW64_64KEY)?
        .and_then(|dll| Some(dll.parent()?.parent()?.to_owned())))
}
/// Shell hosts that never exit on their own and restart themselves when ended.
const SHELL_HOSTS: [&str; 4] = [
    "SearchHost.exe",
    "StartMenuExperienceHost.exe",
    "TextInputHost.exe",
    "ShellExperienceHost.exe",
];
/// Ends this user's shell hosts that still hold a retired Shanjie DLL. Runs unelevated.
pub fn restart_stale_hosts(current: &Path) -> Result<Vec<String>> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    let session = |pid: u32| {
        let mut id = 0;
        unsafe { windows::Win32::System::RemoteDesktop::ProcessIdToSessionId(pid, &mut id) }
            .ok()
            .map(|_| id)
    };
    let mine = session(std::process::id());
    let mut ended = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            let pid = entry.th32ProcessID;
            if SHELL_HOSTS.iter().any(|h| h.eq_ignore_ascii_case(&name))
                && session(pid) == mine
                && holds_retired(pid, current)
            {
                if let Ok(process) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                    if TerminateProcess(process, 0).is_ok() {
                        ended.push(name);
                    }
                    let _ = CloseHandle(process);
                }
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    Ok(ended)
}
unsafe fn holds_retired(pid: u32, current: &Path) -> bool {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid)
    else {
        return false;
    };
    let mut module = MODULEENTRY32W {
        dwSize: std::mem::size_of::<MODULEENTRY32W>() as u32,
        ..Default::default()
    };
    let mut retired = false;
    let mut more = Module32FirstW(snapshot, &mut module).is_ok();
    while more {
        let len = module.szExePath.iter().position(|&c| c == 0).unwrap_or(0);
        let path = PathBuf::from(String::from_utf16_lossy(&module.szExePath[..len]));
        if path
            .file_name()
            .is_some_and(crate::brand::is_dll)
            && !path.starts_with(current)
        {
            retired = true;
            break;
        }
        more = Module32NextW(snapshot, &mut module).is_ok();
    }
    let _ = CloseHandle(snapshot);
    retired
}
pub fn uninstall(target: &Path, policy: UserData) -> Result<Option<usize>> {
    reject_live_test_mutation()?;
    if !unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() } {
        return Err("請以系統管理員身分解除安裝輕羽注音。".into());
    }
    let _owner = install_owner()?;
    check_removable()?;
    let Some(delete) = choose_data(policy) else {
        return Ok(None);
    };
    progress::step("Stop", "started", "");
    unsafe {
        remove_run_entry()?;
    }
    logon_task::remove()?;
    update_task::remove()?;
    if let Ok(entries) = fs::read_dir(target.join("versions")) {
        for entry in entries.flatten() {
            if entry.file_name() == ".deleted_files" {
                continue;
            }
            let core = entry.path().join("tools/featherkey-core.exe");
            if core.exists() {
                let _ = Command::new(core)
                    .arg("--stop")
                    .creation_flags(0x08000000)
                    .status();
            }
        }
    }
    progress::step("Stop", "succeeded", "");
    progress::step("Unregister", "started", "");
    safe_tree(target)?;
    profiles(true)?;
    unsafe {
        remove_user_profiles()?;
    }
    for (arch, view) in [("x64", KEY_WOW64_64KEY), ("x86", KEY_WOW64_32KEY)] {
        if let Some(dll) = registry_dll(view)? {
            if !owned_dll(&dll, target) {
                return Err("註冊 DLL 路徑超出輕羽注音安裝目錄。".into());
            }
            if dll.exists() {
                regsvr(&dll, arch, true)?;
            }
        }
        delete_key(
            HKEY_LOCAL_MACHINE,
            &format!("SOFTWARE\\Classes\\CLSID\\{SERVICE}"),
            view,
        )?;
        delete_key(HKEY_LOCAL_MACHINE, APP_KEY, view)?;
        delete_key(
            HKEY_LOCAL_MACHINE,
            &format!("SOFTWARE\\Microsoft\\CTF\\TIP\\{SERVICE}"),
            view,
        )?;
    }
    // Native TSF cleanup also works when the registered DLL has already disappeared.
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // The interfaces are released inside, before COM is uninitialized.
        let unregistered = (|| -> Result<()> {
            let p: ITfInputProcessorProfiles =
                CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
            let id = windows::core::GUID::from_u128(0x8912696e8a314df3a7bc0261f3b6a147);
            let _ = p.Unregister(&id);
            let categories: ITfCategoryMgr =
                CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER)?;
            for category in crate::registration::CATEGORIES {
                let _ = categories.UnregisterCategory(&id, &category, &id);
            }
            Ok(())
        })();
        if initialized.is_ok() {
            CoUninitialize();
        }
        unregistered?;
    }
    delete_key(
        HKEY_CURRENT_USER,
        &format!("SOFTWARE\\Microsoft\\CTF\\TIP\\{SERVICE}"),
        REG_SAM_FLAGS(0),
    )?;
    progress::step("Unregister", "succeeded", "");
    progress::step("Remove", "started", "");
    let mut left = Leftover::default();
    let versions = target.join("versions");
    safe_tree(&versions)?;
    if versions.exists() {
        for entry in fs::read_dir(&versions)? {
            left.remove(&entry?.path())?;
        }
    }
    if target.exists() {
        for entry in fs::read_dir(target)? {
            let path = entry?.path();
            if path != versions {
                left.remove(&path)?;
            }
        }
    }
    let _ = fs::remove_dir(&versions);
    let _ = fs::remove_dir(target);
    let mut empty = vec![versions, target.to_owned()];
    empty.extend(retire_legacy(target, &mut left)?);
    // What open programs still hold goes at the next sign-in or restart, with the folders.
    cleanup_task::schedule(&left.paths, &empty)?;
    let mut pending = left.files + purge_parked(target);
    // A leftover exclusion is harmless; it must not stop the personal-data step.
    if let Err(error) = crate::wer::uninstall(pending != 0 || target.join("versions").exists()) {
        crate::runtime_log::io("wer.uninstall", &error);
    }
    progress::step("Remove", "succeeded", "");
    progress::step("Data", "started", "");
    let personal = crate::profile::folder();
    safe_tree(&personal)?;
    if delete {
        pending += remove_tree(&personal)? + purge_parked(&personal);
    } else if personal.exists() {
        // Backups that versions before 0.12.1 kept of retired files.
        pending += remove_tree(&personal.join(".deleted_files"))? + purge_parked(&personal);
        for file in files(&personal)? {
            let name = file.file_name().unwrap().to_string_lossy();
            if removed_with_settings(&name) {
                pending += remove_tree(&file)?;
            }
        }
    }
    progress::step("Data", "succeeded", "");
    Ok(Some(pending))
}

/// Uninstalling with "keep personal data" still removes the settings. Quick Setup's marker goes with them, so a reinstall starts over.
fn removed_with_settings(name: &str) -> bool {
    name.starts_with("profile.") || name == "quick-setup.txt"
}
fn reject_live_test_mutation() -> Result<()> {
    if std::env::var("SHANJIE_TEST_PROFILE").as_deref() == Ok("1") {
        return Err("隔離驗證不可變更真實輸入法安裝或語言清單。".into());
    }
    Ok(())
}
pub fn record_manager_failure(message: &str) -> Result<PathBuf> {
    let root = crate::profile::folder().join("installer-logs");
    safe_tree(&root)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let folder = root.join(format!("{}-{stamp:x}", std::process::id()));
    fs::create_dir_all(&folder)?;
    journal::error(&folder, "Manager", message)?;
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_setup_marker_goes_with_the_settings_and_personal_files_stay() {
        for name in ["profile.ini", "profile.ini.bak", "quick-setup.txt"] {
            assert!(removed_with_settings(name), "{name}");
        }
        for name in ["update-channel.txt", "my-words.tsv", "quick-setup-notes.txt"] {
            assert!(!removed_with_settings(name), "{name}");
        }
    }
    #[test]
    fn cleanup_removes_retired_nested_payload() {
        let root = std::env::temp_dir().join(format!("shanjie-cleanup-{}", std::process::id()));
        fs::create_dir_all(root.join("old/data/models/model-v1")).unwrap();
        fs::write(root.join("old/data/models/model-v1/model"), b"old").unwrap();
        assert_eq!(remove_tree(&root).unwrap(), 0);
        assert!(!root.exists());
    }
    #[test]
    fn removal_deletes_the_tree_and_counts_files_in_use() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = std::env::temp_dir().join(format!("shanjie-purge-tree-{}", std::process::id()));
        fs::create_dir_all(root.join("versions/1/tools")).unwrap();
        fs::write(root.join("versions/1/tools/a.exe"), b"a").unwrap();
        fs::write(root.join("installed.json"), b"{}").unwrap();
        let locked = root.join("versions/1/Featherkey.dll");
        fs::write(&locked, b"dll").unwrap();
        let readonly = root.join("versions/1/readonly.txt");
        fs::write(&readonly, b"r").unwrap();
        let mut permissions = fs::metadata(&readonly).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&readonly, permissions).unwrap();
        // No FILE_SHARE_DELETE: deleting fails like a DLL loaded by an open program.
        let hold = fs::OpenOptions::new().read(true).share_mode(1).open(&locked).unwrap();
        assert_eq!(remove_tree(&root).unwrap(), 1);
        assert!(locked.exists() && !readonly.exists());
        assert!(!root.join("versions/1/tools").exists() && !root.join("installed.json").exists());
        drop(hold);
        assert_eq!(remove_tree(&root).unwrap(), 0);
        assert!(!root.exists());
    }
    #[test]
    fn a_version_in_use_leaves_only_the_files_in_use_and_is_reported() {
        use std::os::windows::fs::OpenOptionsExt;
        let version = std::env::temp_dir()
            .join(format!("shanjie-retire-{}", std::process::id()))
            .join("versions/old");
        fs::create_dir_all(version.join("ui")).unwrap();
        fs::write(version.join("ui/Featherkey.UI.exe"), b"ui").unwrap();
        fs::write(version.join("Featherkey.dll"), b"dll").unwrap();
        let hold =
            fs::OpenOptions::new().read(true).share_mode(1).open(version.join("Featherkey.dll")).unwrap();
        let mut left = Leftover::default();
        left.remove(&version).unwrap();
        assert_eq!((left.files, left.paths), (1, vec![version.clone()]));
        assert!(version.join("Featherkey.dll").exists() && !version.join("ui").exists());
        drop(hold);
        fs::remove_dir_all(version.parent().unwrap().parent().unwrap()).unwrap();
    }
    #[test]
    fn a_retired_version_whose_dll_is_loaded_stays_whole() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = std::env::temp_dir().join(format!("shanjie-retire-whole-{}", std::process::id()));
        let (held, free) = (root.join("held"), root.join("free"));
        for version in [&held, &free] {
            fs::create_dir_all(version.join("x64")).unwrap();
            fs::create_dir_all(version.join("tools")).unwrap();
            fs::write(version.join("x64/Featherkey.dll"), b"dll").unwrap();
            fs::write(version.join("tools/featherkey-core.exe"), b"core").unwrap();
        }
        let hold = fs::OpenOptions::new().read(true).share_mode(1).open(held.join("x64/Featherkey.dll")).unwrap();
        let mut left = Leftover::default();
        left.retire_version(&held).unwrap();
        left.retire_version(&free).unwrap();
        assert_eq!((left.files, left.paths), (1, vec![held.clone()]));
        assert!(held.join("tools/featherkey-core.exe").exists() && !free.exists());
        drop(hold);
        fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn a_retired_version_with_an_open_lexicon_stays_whole_until_it_closes() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

        let version = std::env::temp_dir().join(format!("shanjie-retire-lexicon-{}", std::process::id()));
        for folder in ["data", "tools", "x64"] {
            fs::create_dir_all(version.join(folder)).unwrap();
        }
        let image = version.join("data/lexicon-core.sjlx");
        let model = version.join("data/model.winmap");
        let resident = version.join("tools/featherkey-core.exe");
        let dll = version.join("x64/Featherkey.dll");
        for file in [&image, &model, &resident, &dll] {
            fs::write(file, b"fixture").unwrap();
        }
        let hold = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&image)
            .unwrap();
        let mut left = Leftover::default();
        left.retire_version(&version).unwrap();
        assert_eq!((left.files, left.paths), (1, vec![version.clone()]));
        assert!(image.exists() && model.exists() && resident.exists() && dll.exists());
        drop(hold);

        let mut left = Leftover::default();
        left.retire_version(&version).unwrap();
        assert_eq!((left.files, left.paths), (0, vec![]));
        assert!(!version.exists());
    }
    #[test]
    fn parked_uninstalls_are_removed_but_other_archived_items_stay() {
        let parent = std::env::temp_dir().join(format!("shanjie-parked-{}", std::process::id()));
        let archive = parent.join(".deleted_files");
        for name in ["18f2a3b4c5-Featherkey/versions", "18f2a3b4c6-Featherkey", "18f2a3b4c7-Other", "note-Featherkey"] {
            fs::create_dir_all(archive.join(name)).unwrap();
        }
        assert_eq!(purge_parked(&parent.join("Featherkey")), 0);
        let mut left: Vec<_> =
            fs::read_dir(&archive).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["18f2a3b4c7-Other", "note-Featherkey"]);
        for name in left {
            fs::remove_dir(archive.join(name)).unwrap();
        }
        assert_eq!(purge_parked(&parent.join("Featherkey")), 0);
        assert!(!archive.exists());
        fs::remove_dir(&parent).unwrap();
    }
    #[test]
    fn update_keeps_only_the_newest_install() {
        let target = std::env::temp_dir().join(format!("shanjie-retire-all-{}", std::process::id()));
        let _ = fs::remove_dir_all(&target);
        for old in ["versions/old/tools", "versions/.deleted_files/a", ".deleted_files/b", "ui"] {
            fs::create_dir_all(target.join(old)).unwrap();
            fs::write(target.join(old).join("f"), b"x").unwrap();
        }
        fs::create_dir_all(target.join("versions/current")).unwrap();
        fs::write(target.join("installed.json"), b"{}").unwrap();
        for id in ["1", "2", "3"] {
            fs::create_dir_all(target.join(".installer-recovery").join(id)).unwrap();
        }
        let keep = target.join(".installer-recovery/3");
        let left = retire_superseded(&target, "current", &keep).unwrap();
        assert_eq!((left.files, left.paths.len()), (0, 0));
        let names = |p: PathBuf| {
            let mut v: Vec<_> = fs::read_dir(p).unwrap().map(|e| e.unwrap().file_name()).collect();
            v.sort();
            v
        };
        assert_eq!(names(target.join("versions")), ["current"]);
        assert_eq!(names(target.join(".installer-recovery")), ["3"]);
        assert_eq!(names(target.clone()), [".installer-recovery", "installed.json", "versions"]);
        fs::remove_dir_all(&target).unwrap();
    }
}
