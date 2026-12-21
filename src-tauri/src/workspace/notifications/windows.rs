use super::{AppHandle, Manager, Router, Uuid, resolve};
use ::windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::{NotificationSetting, ToastNotification, ToastNotificationManager},
    core::{Error, HSTRING, Result},
};

/// The installed application ID owns the toast; never impersonate a system application on failure.
pub(super) fn send(app: &AppHandle, id: Uuid, title: &str, body: &str) -> Result<()> {
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(
        app.config().identifier.as_str(),
    ))?;
    if notifier.Setting()? != NotificationSetting::Enabled {
        return Err(Error::from(::windows::core::HRESULT(0x80070005u32 as i32)));
    }
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from("<toast><visual><binding template=\"ToastGeneric\"><text/><text/></binding></visual></toast>"))?;
    let fields = doc.GetElementsByTagName(&HSTRING::from("text"))?;
    for (index, text) in [title, body].iter().enumerate() {
        fields
            .Item(index as u32)?
            .SetInnerText(&HSTRING::from(*text))?;
    }
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    let handle = app.clone();
    toast.Activated(&TypedEventHandler::new(move |_, _| {
        resolve(&handle, id, true);
        Ok(())
    }))?;
    let handle = app.clone();
    toast.Failed(&TypedEventHandler::new(move |_, _| {
        resolve(&handle, id, false);
        Ok(())
    }))?;
    app.state::<Router>()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .toasts
        .push_back((id, toast.clone()));
    notifier.Show(&toast)
}
