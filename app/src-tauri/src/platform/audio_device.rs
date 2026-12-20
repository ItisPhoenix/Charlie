//! cpal default-device resolution. On Windows cpal 0.18 activates the virtual default endpoint
//! through `ActivateAudioInterfaceAsync`; once its endpoint-notification callbacks have run on a
//! thread-pool thread, that activation fails with `RPC_E_CHANGED_MODE` for the rest of the process.
//! Opening the concrete endpoint the default currently points at keeps devices reopening.

use cpal::traits::HostTrait;
#[cfg(windows)]
use cpal::traits::DeviceTrait;

/// The listed device whose id matches the current default, or the default itself when no listed
/// endpoint matches or ids are unavailable.
#[cfg(any(windows, test))]
fn concrete_default<D, I: PartialEq>(default: D, listed: impl IntoIterator<Item = D>, id: impl Fn(&D) -> Option<I>) -> D {
    let Some(wanted) = id(&default) else {
        return default;
    };
    listed.into_iter().find(|device| id(device).as_ref() == Some(&wanted)).unwrap_or(default)
}

pub(crate) fn default_input_device(host: &cpal::Host) -> Option<cpal::Device> {
    let default = host.default_input_device()?;
    #[cfg(windows)]
    {
        let listed = host.input_devices().ok().into_iter().flatten();
        Some(concrete_default(default, listed, |device| device.id().ok()))
    }
    #[cfg(not(windows))]
    {
        Some(default)
    }
}

pub(crate) fn default_output_device(host: &cpal::Host) -> Option<cpal::Device> {
    let default = host.default_output_device()?;
    #[cfg(windows)]
    {
        let listed = host.output_devices().ok().into_iter().flatten();
        Some(concrete_default(default, listed, |device| device.id().ok()))
    }
    #[cfg(not(windows))]
    {
        Some(default)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_opens_as_the_listed_endpoint_with_the_current_default_id() {
        let id = |device: &(&str, Option<u8>)| device.1;
        let listed = [("a", Some(1)), ("b", Some(2)), ("c", None)];
        assert_eq!(concrete_default(("default", Some(2)), listed, id).0, "b");
    }

    #[test]
    fn default_stays_when_its_endpoint_is_missing_or_has_no_id() {
        let id = |device: &(&str, Option<u8>)| device.1;
        let listed = [("a", Some(1)), ("c", None)];
        assert_eq!(concrete_default(("default", Some(9)), listed, id).0, "default");
        assert_eq!(concrete_default(("default", None), listed, id).0, "default");
    }
}
