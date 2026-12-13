use super::*;
use objc2_core_foundation::{
    CFBoolean, CFPreferencesAppValueIsForced, CFPreferencesCopyAppValue, CFString,
};
pub(super) struct Preferences;
impl CfPreferencesBackend for Preferences {
    fn is_forced(&self, key: &str, application_id: &str) -> bool {
        let key = CFString::from_str(key);
        let app = CFString::from_str(application_id);
        // SAFETY: both references point to live CFStrings.
        CFPreferencesAppValueIsForced(&key, &app)
    }
    fn copy_value(&self, key: &str, application_id: &str) -> Option<CfPreferenceValue> {
        let key = CFString::from_str(key);
        let app = CFString::from_str(application_id);
        // SAFETY: both references point to live CFStrings; the copy is retained.
        let value = CFPreferencesCopyAppValue(&key, &app)?;
        if let Some(s) = value.downcast_ref::<CFString>() {
            Some(CfPreferenceValue::String(s.to_string()))
        } else if let Some(b) = value.downcast_ref::<CFBoolean>() {
            Some(CfPreferenceValue::Bool(b.value()))
        } else {
            Some(CfPreferenceValue::Other)
        }
    }
}
