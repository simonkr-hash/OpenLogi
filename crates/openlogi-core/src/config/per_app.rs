//! Per-application profiles: the button overrides a device stores for one
//! application, and how the application in front is matched to them.
//!
//! An override replaces a whole button with a single action. Editing addresses
//! a profile by its exact key; matching goes through [`overlay_for`], which
//! also falls back from a Windows executable path to that executable's
//! `exe:<filename>` key, and then to the `app:<alias>` key of the
//! [`Config::apps`] alias that lists the application.

use std::collections::BTreeMap;

use super::Config;
use crate::app::{overlay_for, profile_key_for};
use crate::binding::{Action, Binding, ButtonId};
use crate::hid::Dpi;

impl Config {
    /// Resolve the effective binding map for `device_key`, overlaying the
    /// per-app entry for `bundle_id` (if any) on top of the global per-device
    /// `bindings`. A per-app override replaces the whole button with a
    /// [`Binding::Single`]; everything else falls through.
    ///
    /// Returns an empty map when the device has no recorded bindings yet.
    /// Callers (the GUI / hook) layer their own defaults on top.
    #[must_use]
    pub fn effective_bindings(
        &self,
        device_key: &str,
        bundle_id: Option<&str>,
    ) -> BTreeMap<ButtonId, Binding> {
        let Some(device) = self.devices.get(device_key) else {
            return BTreeMap::new();
        };
        let mut out = device.bindings.clone();
        if let Some(bid) = bundle_id
            && let Some(overlay) = overlay_for(&device.per_app_bindings, &self.apps, bid)
        {
            for (k, v) in overlay {
                out.insert(*k, Binding::Single(v.clone()));
            }
        }
        out
    }

    /// Records a per-app override. Creates the device + app entries as
    /// needed; passing an action of `None` removes the override and prunes
    /// the empty app map.
    pub fn set_per_app_binding(
        &mut self,
        device_key: &str,
        bundle_id: &str,
        button: ButtonId,
        action: Option<Action>,
    ) {
        let entry = self
            .devices
            .entry(device_key.to_string())
            .or_default()
            .per_app_bindings
            .entry(bundle_id.to_string())
            .or_default();
        match action {
            Some(a) => {
                entry.insert(button, a);
            }
            None => {
                entry.remove(&button);
            }
        }
        if let Some(d) = self.devices.get_mut(device_key) {
            d.per_app_bindings.retain(|_, m| !m.is_empty());
        }
    }

    /// The overrides `device_key` stores for the application key `app`,
    /// or `None` when it has no profile for it.
    ///
    /// Exact key, deliberately: this answers "what did the user author under
    /// this key", which is what an editor needs to show and to clear. The
    /// question [`Self::has_app_override`] answers — "will the app in front hit
    /// a profile" — is the matcher's, and goes through the same `exe:` and
    /// alias fallbacks the matcher does. The two look interchangeable and are
    /// not.
    #[must_use]
    pub fn per_app_overrides(
        &self,
        device_key: &str,
        app: &str,
    ) -> Option<&BTreeMap<ButtonId, Action>> {
        self.devices
            .get(device_key)?
            .per_app_bindings
            .get(app)
            .filter(|overrides| !overrides.is_empty())
    }

    /// Every application key `device_key` has a profile for, in key order.
    pub fn app_profiles(&self, device_key: &str) -> impl Iterator<Item = &str> {
        self.devices.get(device_key).into_iter().flat_map(|device| {
            let mut apps: Vec<&str> = device
                .per_app_bindings
                .keys()
                .chain(device.per_app_gshift.keys())
                .chain(device.per_app_dpi.keys())
                .map(String::as_str)
                .collect();
            apps.sort_unstable();
            apps.dedup();
            apps
        })
    }

    /// Drop `device_key`'s whole profile for `app`. Nothing happens when there
    /// is none.
    pub fn remove_app_profile(&mut self, device_key: &str, app: &str) {
        if let Some(device) = self.devices.get_mut(device_key) {
            device.per_app_bindings.remove(app);
            device.per_app_gshift.remove(app);
            device.per_app_dpi.remove(app);
        }
    }

    /// Replace `device_key`'s overrides for the application key `to` with a
    /// copy of those it has for `from`, so a new profile can start from an
    /// existing one. Returns whether anything was copied: `false` when `from`
    /// has no overrides or is `to` itself.
    pub fn copy_app_profile(&mut self, device_key: &str, from: &str, to: &str) -> bool {
        if from == to {
            return false;
        }
        let Some(overrides) = self.per_app_overrides(device_key, from).cloned() else {
            return false;
        };
        let device = self.devices.entry(device_key.to_string()).or_default();
        device.per_app_bindings.insert(to.to_string(), overrides);
        if let Some(shifted) = device.per_app_gshift.get(from).cloned() {
            device.per_app_gshift.insert(to.to_string(), shifted);
        }
        true
    }

    /// Whether `device_key` has a non-empty per-app binding overlay for the
    /// foreground app `app`. Drives the menu-bar popover's "override
    /// active" badge — when the current app has its own bindings for this
    /// device, the global bindings are (partly) overridden.
    #[must_use]
    pub fn has_app_override(&self, device_key: &str, app: &str) -> bool {
        self.devices.get(device_key).is_some_and(|d| {
            [&d.per_app_bindings, &d.per_app_gshift]
                .into_iter()
                .filter_map(|overlays| overlay_for(overlays, &self.apps, app))
                .any(|overlay| !overlay.is_empty())
        })
    }

    /// What `device_key`'s buttons do while a G-Shift button is held, with the
    /// overlay for `app` applied.
    #[must_use]
    pub fn effective_gshift(
        &self,
        device_key: &str,
        app: Option<&str>,
    ) -> BTreeMap<ButtonId, Action> {
        let Some(device) = self.devices.get(device_key) else {
            return BTreeMap::new();
        };
        let mut out = device.gshift_bindings.clone();
        if let Some(overlay) =
            app.and_then(|app| overlay_for(&device.per_app_gshift, &self.apps, app))
        {
            out.extend(
                overlay
                    .iter()
                    .map(|(button, action)| (*button, action.clone())),
            );
        }
        out
    }

    /// Set `button`'s G-Shift assignment in `app`'s profile, or in the global
    /// one with `None`. An action of `None` removes it.
    pub fn set_gshift_binding(
        &mut self,
        device_key: &str,
        app: Option<&str>,
        button: ButtonId,
        action: Option<Action>,
    ) {
        let device = self.devices.entry(device_key.to_string()).or_default();
        let map = match app {
            Some(app) => device.per_app_gshift.entry(app.to_string()).or_default(),
            None => &mut device.gshift_bindings,
        };
        match action {
            Some(action) => {
                map.insert(button, action);
            }
            None => {
                map.remove(&button);
            }
        }
        device.per_app_gshift.retain(|_, map| !map.is_empty());
    }

    /// The DPI `device_key` uses while `app` is in front, or `None` when that
    /// application keeps the device's own DPI.
    #[must_use]
    pub fn app_dpi(&self, device_key: &str, app: &str) -> Option<Dpi> {
        overlay_for(&self.devices.get(device_key)?.per_app_dpi, &self.apps, app).copied()
    }

    /// Set or, with `None`, remove the DPI of the application key `app`.
    pub fn set_app_dpi(&mut self, device_key: &str, app: &str, dpi: Option<Dpi>) {
        let device = self.devices.entry(device_key.to_string()).or_default();
        match dpi {
            Some(dpi) => {
                device.per_app_dpi.insert(app.to_string(), dpi);
            }
            None => {
                device.per_app_dpi.remove(app);
            }
        }
    }

    /// The key of the profile `device_key` runs the foreground application
    /// `app` under, matched as [`Self::effective_bindings`] matches it — the
    /// exact key, an `exe:<filename>` key, or an `app:<alias>` key — or `None`
    /// when the global bindings apply.
    #[must_use]
    pub fn app_profile_for(&self, device_key: &str, app: &str) -> Option<&str> {
        profile_key_for(
            &self.devices.get(device_key)?.per_app_bindings,
            &self.apps,
            app,
        )
    }

    /// The first per-app profile, by device and then key, whose `app:` key
    /// names an alias [`Self::apps`] does not define, as `(device, key)`.
    /// Such a profile could never apply, so loading rejects it.
    #[cfg(feature = "fs")]
    pub(super) fn undefined_app_alias(&self) -> Option<(&str, &str)> {
        self.devices.iter().find_map(|(device_key, device)| {
            device
                .per_app_bindings
                .keys()
                .chain(device.per_app_gshift.keys())
                .chain(device.per_app_dpi.keys())
                .chain(device.action_ring.per_app.keys())
                .find(|key| self.apps.is_undefined_reference(key))
                .map(|key| (device_key.as_str(), key.as_str()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "unit:8cee02c3";

    #[test]
    fn a_gshift_overlay_replaces_only_the_buttons_it_names() {
        let mut config = Config::default();
        config.set_gshift_binding(KEY, None, ButtonId::Back, Some(Action::Copy));
        config.set_gshift_binding(KEY, None, ButtonId::Forward, Some(Action::Paste));
        config.set_gshift_binding(KEY, Some("exe:wow.exe"), ButtonId::Back, Some(Action::Cut));

        let wow = config.effective_gshift(KEY, Some("exe:wow.exe"));
        assert_eq!(wow.get(&ButtonId::Back), Some(&Action::Cut));
        assert_eq!(wow.get(&ButtonId::Forward), Some(&Action::Paste));
        let desktop = config.effective_gshift(KEY, None);
        assert_eq!(desktop.get(&ButtonId::Back), Some(&Action::Copy));
    }

    #[test]
    fn a_profile_with_only_a_dpi_is_listed_and_removed_whole() {
        let mut config = Config::default();
        config.set_app_dpi(KEY, "exe:wow.exe", Dpi::try_from(1600_u32).ok());
        assert_eq!(
            config.app_dpi(KEY, "exe:wow.exe"),
            Dpi::try_from(1600_u32).ok()
        );
        assert_eq!(
            config.app_profiles(KEY).collect::<Vec<_>>(),
            ["exe:wow.exe"]
        );

        config.remove_app_profile(KEY, "exe:wow.exe");
        assert_eq!(config.app_dpi(KEY, "exe:wow.exe"), None);
        assert_eq!(config.app_profiles(KEY).next(), None);
    }

    #[test]
    fn gshift_and_app_dpi_survive_a_save() {
        let mut config = Config::default();
        config.set_gshift_binding(KEY, Some("app"), ButtonId::DpiUp, Some(Action::GShift));
        config.set_app_dpi(KEY, "app", Dpi::try_from(800_u32).ok());
        let device = config.devices.get(KEY).expect("the device was created");
        let text = toml::to_string(device).expect("a device serializes");
        let read: crate::config::DeviceConfig = toml::from_str(&text).expect("and reads back");
        assert_eq!(&read, device);
    }
}
