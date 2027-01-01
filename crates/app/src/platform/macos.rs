//! macOS: Cmd shortcuts, the Dock icon, AppKit window dragging, `open` for files.

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Div, Entity, InteractiveElement, MouseButton, MouseDownEvent, Stateful,
    StatefulInteractiveElement, TitlebarOptions, Window, WindowControlArea, WindowOptions, point,
    px,
};
use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication, NSPasteboard, NSWorkspace,
};
use objc2_foundation::{NSArray, NSString, NSURL};

pub use super::cmd::{
    FULL_SCREEN_KEYS, MODIFIER_HINT, PASTE_KEYS, QUIT_KEYS, ZOOM_KEYS, alt_gr, default_shortcut,
    fixed_bindings, font_exists, format_keys, is_fixed, link_click, quote_path, remote_shortcut,
    terminal_chord, terminal_paste, terminal_shortcut, types_char, view_shortcut,
};
use crate::workspace::Workspace;

/// How gpui spells keystrokes here (`cmd-` rather than `ctrl-`).
pub const OS: gpui::OperatingSystem = gpui::OperatingSystem::Mac;

/// Programs on this device (a shell, Docker, an editor, an SSH agent) can be used.
pub const LOCAL_SHELL: bool = true;

/// Wiz updates itself from the releases on GitHub.
pub const UPDATES: bool = true;

/// Wiz runs in windows on a desktop: they have window buttons, more can open, the app quits,
/// and the desktop can show through.
pub const DESKTOP: bool = true;

/// Input is touch: typing arrives from the on-screen keyboard as text, not key presses,
/// and there is no right click.
pub const TOUCH: bool = false;

/// Large transfers between this Mac and a server can run through rsync.
pub const RSYNC: bool = true;

/// Placeholder of the agent socket setting: what an empty one uses.
pub const AGENT_DEFAULT: &str = "SSH_AUTH_SOCK";
pub const AGENT_HINT: &str = "Socket of the agent used by hosts that log in with the SSH agent. Empty uses the system agent (ssh-add).";
pub const ONEPASSWORD_AGENT: Option<&str> =
    Some("~/Library/Group Containers/2BUA8C4S2C.com.1password/t/agent.sock");
pub const EDITOR_HINT: &str = "App that opens files with Enter. Pick one below, browse, or type any app name. Empty uses the default text editor.";

pub fn leave_terminal() {}

/// Show the hat in the Dock even when running unbundled (cargo run).
pub fn on_launch(open_folders: impl Fn(Vec<String>) + 'static) {
    use objc2::AnyThread;
    use objc2_app_kit::NSImage;
    use objc2_foundation::NSData;
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let data = NSData::with_bytes(include_bytes!("../../assets/brand/icon-512.png"));
    if let Some(img) = NSImage::initWithData(NSImage::alloc(), &data) {
        // SAFETY: called on the main thread with a valid image.
        unsafe { app.setApplicationIconImage(Some(&img)) };
    }
    let provider = FolderService::new(Box::new(open_folders), mtm);
    // SAFETY: the provider answers the `openFolder` message the Info.plist declares.
    unsafe { app.setServicesProvider(Some(&provider)) };
    std::mem::forget(provider);
}

objc2::define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WizFolderService"]
    #[ivars = Box<dyn Fn(Vec<String>)>]
    struct FolderService;

    impl FolderService {
        #[unsafe(method(openFolder:userData:error:))]
        fn open_folder(
            &self,
            pasteboard: &NSPasteboard,
            _: Option<&NSString>,
            _: *mut *mut NSString,
        ) {
            let classes = NSArray::from_slice(&[NSURL::class()]);
            // SAFETY: NSURL reads file URLs from a pasteboard, and no options are passed.
            let Some(items) = (unsafe { pasteboard.readObjectsForClasses_options(&classes, None) })
            else {
                return;
            };
            let urls = items
                .iter()
                .filter_map(|o| o.downcast::<NSURL>().ok()?.absoluteString())
                .map(|u| u.to_string())
                .collect();
            (self.ivars())(urls);
        }
    }
);

impl FolderService {
    fn new(open: Box<dyn Fn(Vec<String>)>, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(open);
        // SAFETY: NSObject's init takes no arguments.
        unsafe { objc2::msg_send![super(this), init] }
    }
}

pub fn window_options() -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Wiz".into()),
            appears_transparent: true,
            // Native buttons are parked off-screen; the title bar draws its own.
            traffic_light_position: Some(point(px(-100.), px(-100.))),
        }),
        app_owns_titlebar_drag: true,
        is_movable: false,
        ..Default::default()
    }
}

pub fn blur_available() -> bool {
    true
}

/// macOS resizes the window from its own borders.
pub fn resize_handles(_: &Window) -> Vec<AnyElement> {
    Vec::new()
}

/// Closing the window already goes through the title bar's own button and Quit.
pub fn on_window_open(_: &mut Window, _: &Entity<Workspace>, _: &mut App) {}

/// Make an element a title bar: drag moves the window, double-click zooms it. The
/// window owns titlebar dragging, so AppKit never moves it from elsewhere, like a tab drag.
pub fn title_bar<E: InteractiveElement>(el: E) -> E {
    el.on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _| {
        if ev.click_count >= 2 {
            window.titlebar_double_click();
        } else {
            window.start_window_move();
        }
    })
}

/// The title bar buttons work through their click handlers.
pub fn window_button(
    el: Stateful<Div>,
    _: WindowControlArea,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    el.on_click(move |_, w, cx| action(w, cx))
}

/// Editors offered as quick picks when installed.
const KNOWN_EDITORS: &[&str] = &[
    "Visual Studio Code",
    "Cursor",
    "Zed",
    "Sublime Text",
    "BBEdit",
    "Nova",
    "TextMate",
    "CotEditor",
    "Windsurf",
    "VSCodium",
    "Xcode",
    "TextEdit",
];

/// Known editors found in the Applications folders.
pub fn installed_editors() -> Vec<&'static str> {
    let user = std::env::home_dir().map(|h| h.join("Applications"));
    KNOWN_EDITORS
        .iter()
        .copied()
        .filter(|n| {
            let app = format!("{n}.app");
            Path::new("/Applications").join(&app).exists()
                || user.as_ref().is_some_and(|u| u.join(&app).exists())
        })
        .collect()
}

/// Open a local file in `app`, or without one in the default text editor (`-t`), so a
/// server file named like an app or script is never launched.
pub fn open_in_editor(path: &Path, app: &str) -> std::io::Result<()> {
    let mut cmd = std::process::Command::new("open");
    if app.is_empty() {
        cmd.arg("-t");
    } else {
        cmd.arg("-a").arg(app);
    }
    cmd.arg(path).spawn().map(drop)
}

/// The logged-in user, masked by "hide sensitive information".
pub fn local_user() -> Option<String> {
    std::env::var("USER").ok()
}

/// Whether the system uses dark colors, and whether it asks for more contrast.
/// The appearance is matched to light or dark on its own: with Increase contrast on, its
/// name is a high contrast one, which gpui reads as light.
pub fn system_look(_: &Window) -> (bool, bool) {
    let Some(mtm) = MainThreadMarker::new() else {
        return (true, false);
    };
    // SAFETY: AppKit's appearance names are immutable statics, set before main.
    let (light, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
    let best = NSApplication::sharedApplication(mtm)
        .effectiveAppearance()
        .bestMatchFromAppearancesWithNames(&NSArray::from_slice(&[light, dark]));
    let high = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldIncreaseContrast();
    (best.is_some_and(|name| *name == *dark), high)
}

pub fn folder_menu() -> Option<bool> {
    None
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "same signature as on Windows, where writing the registry can fail"
)]
pub fn set_folder_menu(_: bool) -> std::io::Result<()> {
    Ok(())
}

const COMMAND: &str = "/usr/local/bin/wiz";

const COMMAND_MARK: &str = "# Installed by Wiz.";

fn command_script() -> String {
    format!(
        "#!/bin/sh\n{COMMAND_MARK} Opens Wiz, or a terminal tab in the given folder.\n\
         if [ $# -eq 0 ]; then exec open -b {id}; fi\n\
         dir=$(cd -- \"$1\" && pwd) || exit 1\n\
         exec open -b {id} \"$dir\"\n",
        id = wiz_core::APP_ID
    )
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "same signature as on Windows and Linux, which have no command to install"
)]
pub fn cli_command() -> Option<bool> {
    let text = std::fs::read_to_string(COMMAND).unwrap_or_default();
    Some(text.contains(COMMAND_MARK))
}

pub fn set_cli_command(on: bool) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let path = Path::new(COMMAND);
    let ours = cli_command() == Some(true);
    if !on && !ours {
        return Ok(());
    }
    if on && !ours && path.symlink_metadata().is_ok() {
        return Err(std::io::Error::other(format!(
            "{COMMAND} already exists and was not installed by Wiz"
        )));
    }
    let tmp = std::env::temp_dir().join(format!("wiz-command-{}", std::process::id()));
    std::fs::write(&tmp, command_script())?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    let direct = if on {
        std::fs::copy(&tmp, path).map(drop)
    } else {
        std::fs::remove_file(path)
    };
    let result = match direct {
        Ok(()) => Ok(()),
        Err(_) => install_as_admin(on, &tmp),
    };
    let _ = std::fs::remove_file(&tmp);
    result
}

fn install_as_admin(on: bool, tmp: &Path) -> std::io::Result<()> {
    let q = wiz_core::process::shell_quote;
    let shell = if on {
        format!(
            "mkdir -p /usr/local/bin && install -m 755 {} {}",
            q(&tmp.to_string_lossy()),
            q(COMMAND)
        )
    } else {
        format!("rm -f {}", q(COMMAND))
    };
    let script = format!(
        "do shell script \"{}\" with administrator privileges",
        shell.replace('\\', "\\\\").replace('"', "\\\"")
    );
    let out = wiz_core::process::command("osascript")
        .args(["-e", &script])
        .output()?;
    if out.status.success() {
        return Ok(());
    }
    Err(std::io::Error::other(
        String::from_utf8_lossy(&out.stderr).trim().to_string(),
    ))
}

pub fn update_target() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let app = exe.ancestors().nth(3)?;
    app.extension()
        .is_some_and(|e| e == "app")
        .then(|| app.to_path_buf())
}

pub fn unpack_update(file: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    let out = dir.join("unpacked");
    std::fs::create_dir(&out)?;
    let ok = wiz_core::process::command("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(file)
        .arg(&out)
        .status()?
        .success();
    let app = out.join("Wiz.app");
    if ok && app.join("Contents/MacOS/wiz").is_file() {
        Ok(app)
    } else {
        Err(std::io::Error::other("the update has no Wiz.app inside"))
    }
}

pub fn relaunch(target: &Path) -> std::io::Result<()> {
    wiz_core::process::command("/bin/sh")
        .args([
            "-c",
            r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; open "$2""#,
            "sh",
        ])
        .arg(std::process::id().to_string())
        .arg(target)
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use super::{COMMAND_MARK, command_script};

    fn run(script: &Path, bin: &Path, cwd: &Path, args: &[&str]) -> (bool, String) {
        let out = std::process::Command::new(script)
            .args(args)
            .current_dir(cwd)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .output()
            .unwrap();
        (out.status.success(), String::from_utf8(out.stdout).unwrap())
    }

    #[test]
    fn the_command_hands_an_absolute_folder_to_the_app() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let bin = root.join("bin");
        let odd = root.join("it's a dir");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(odd.join("sub")).unwrap();
        let open = bin.join("open");
        std::fs::write(&open, "#!/bin/sh\nprintf '%s|' \"$@\"\n").unwrap();
        let script = root.join("wiz");
        let text = command_script();
        assert!(text.contains(COMMAND_MARK));
        std::fs::write(&script, text).unwrap();
        for f in [&open, &script] {
            std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let id = wiz_core::APP_ID;
        assert_eq!(run(&script, &bin, &odd, &[]), (true, format!("-b|{id}|")));
        let here = format!("-b|{id}|{}|", odd.display());
        assert_eq!(run(&script, &bin, &odd, &["."]), (true, here));
        let sub = format!("-b|{id}|{}|", odd.join("sub").display());
        assert_eq!(run(&script, &bin, &odd, &["sub"]), (true, sub));
        assert_eq!(run(&script, &bin, &odd, &["nope"]), (false, String::new()));
    }
}
