//! Paths of files the user just dropped from Finder or Explorer. The page only sees their names, so the
//! system is asked instead. No file is opened here.
use std::path::PathBuf;

/// The drag pasteboard keeps the last drag until the next one starts. Call on the main thread.
#[cfg(target_os = "macos")]
pub fn read() -> Vec<PathBuf> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardNameDrag};
    // SAFETY: an immutable AppKit constant.
    files(&NSPasteboard::pasteboardWithName(unsafe {
        NSPasteboardNameDrag
    }))
}

#[cfg(target_os = "macos")]
fn files(board: &objc2_app_kit::NSPasteboard) -> Vec<PathBuf> {
    use objc2::ClassType;
    use objc2_foundation::{NSArray, NSURL};
    // SAFETY: NSURL conforms to NSPasteboardReading and there are no options.
    let items = unsafe {
        board.readObjectsForClasses_options(&NSArray::from_slice(&[NSURL::class()]), None)
    };
    items
        .iter()
        .flat_map(|items| items.iter())
        .filter_map(|item| {
            let url = item.downcast_ref::<NSURL>()?;
            // Finder may hand out a file reference; this resolves it to a path.
            let path = url.isFileURL().then(|| url.filePathURL())??.path()?;
            Some(PathBuf::from(path.to_string()))
        })
        .collect()
}

/// WebView2 passes the path only with the `File` objects themselves. The shell sends them with a one-time ID.
#[cfg(windows)]
pub fn listen(
    site: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2,
    keep: impl Fn(String, Vec<PathBuf>) + 'static,
) -> windows::core::Result<()> {
    use std::os::windows::ffi::OsStringExt;
    use webview2_com::{
        Microsoft::Web::WebView2::Win32::{
            ICoreWebView2File, ICoreWebView2WebMessageReceivedEventArgs2,
        },
        WebMessageReceivedEventHandler,
    };
    use windows::{
        Win32::System::Com::CoTaskMemFree,
        core::{Interface, PWSTR},
    };
    /// SAFETY: `text` is a string that WebView2 allocated for the caller.
    unsafe fn owned(text: PWSTR) -> std::ffi::OsString {
        unsafe {
            let value = std::ffi::OsString::from_wide(text.as_wide());
            CoTaskMemFree(Some(text.as_ptr().cast()));
            value
        }
    }
    let handler = WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: COM calls on the controller's own thread, with live out-pointers.
        unsafe {
            let mut text = PWSTR::null();
            if args.TryGetWebMessageAsString(&mut text).is_err() || text.is_null() {
                return Ok(());
            }
            let text = owned(text).to_string_lossy().into_owned();
            let Some(id) = text.strip_prefix("zonecode-drop:") else {
                return Ok(());
            };
            let items = args
                .cast::<ICoreWebView2WebMessageReceivedEventArgs2>()?
                .AdditionalObjects()?;
            let mut count = 0;
            items.Count(&mut count)?;
            let mut paths = Vec::new();
            for index in 0..count {
                let file = items.GetValueAtIndex(index)?.cast::<ICoreWebView2File>()?;
                let mut path = PWSTR::null();
                file.Path(&mut path)?;
                if !path.is_null() {
                    paths.push(PathBuf::from(owned(path)));
                }
            }
            keep(id.to_owned(), paths);
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: the web view keeps the handler for as long as it lives.
    unsafe { site.add_WebMessageReceived(&handler, &mut token) }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeFileURL, NSPasteboardTypeString};
    use objc2_foundation::{NSString, NSURL};

    /// A private pasteboard, so a drag on this computer is not disturbed.
    #[test]
    fn a_dropped_file_gives_its_path_and_text_gives_none() {
        let board = NSPasteboard::pasteboardWithUniqueName();
        let path = std::env::temp_dir().join("旅行 计划 #1.md");
        let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str().unwrap()));
        board.clearContents();
        // SAFETY: immutable AppKit constants.
        let (file, text) = unsafe { (NSPasteboardTypeFileURL, NSPasteboardTypeString) };
        assert!(board.setString_forType(&url.absoluteString().unwrap(), file));
        assert_eq!(super::files(&board), [path]);
        board.clearContents();
        assert!(board.setString_forType(&NSString::from_str("/etc/hosts"), text));
        assert!(super::files(&board).is_empty());
        board.clearContents();
    }
}
