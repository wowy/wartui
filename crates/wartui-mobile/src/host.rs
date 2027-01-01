//! What the app runs on: a phone or a tablet, and its platform. The app says which at start
//! ([`Deps::host`](crate::Deps)), and the wording takes its noun from here, so no line is written
//! twice.
//!
//! Only a line that names the thing the app runs on takes the noun. "Another phone or computer"
//! is other people's hardware, and stays as it is on an iPhone and an iPad.

/// The kind of thing the app runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostForm {
    /// A phone.
    Phone,
    /// A tablet: an iPad, or an Android tablet.
    Tablet,
}

/// The platform the app runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostPlatform {
    /// Android.
    Android,
    /// iOS, or iPadOS on an iPad.
    Ios,
}

/// The phone or tablet the app runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Host {
    /// Whether it is a phone or a tablet.
    pub form: HostForm,
    /// Its platform.
    pub platform: HostPlatform,
}

impl Host {
    /// What a line calls it: `phone`, `iPhone`, `iPad` or `tablet`.
    #[must_use]
    pub const fn noun(self) -> &'static str {
        match (self.form, self.platform) {
            (HostForm::Phone, HostPlatform::Android) => "phone",
            (HostForm::Phone, HostPlatform::Ios) => "iPhone",
            (HostForm::Tablet, HostPlatform::Ios) => "iPad",
            (HostForm::Tablet, HostPlatform::Android) => "tablet",
        }
    }
}

#[cfg(test)]
impl Host {
    /// An Android phone, which most tests word their lines for.
    pub(crate) const ANDROID_PHONE: Self =
        Self { form: HostForm::Phone, platform: HostPlatform::Android };

    /// An iPhone, whose lines for a pairing that is gone name no Bluetooth settings.
    pub(crate) const IPHONE: Self = Self { form: HostForm::Phone, platform: HostPlatform::Ios };

    /// An iPad.
    pub(crate) const IPAD: Self = Self { form: HostForm::Tablet, platform: HostPlatform::Ios };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_noun_names_phone_iphone_ipad_or_tablet_when_form_and_platform_say() {
        for (form, platform, noun) in [
            (HostForm::Phone, HostPlatform::Android, "phone"),
            (HostForm::Phone, HostPlatform::Ios, "iPhone"),
            (HostForm::Tablet, HostPlatform::Android, "tablet"),
            (HostForm::Tablet, HostPlatform::Ios, "iPad"),
        ] {
            assert_eq!(Host { form, platform }.noun(), noun, "{form:?} {platform:?}");
        }
    }
}
