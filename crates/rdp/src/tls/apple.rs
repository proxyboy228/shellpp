//! Inspect the complete SSL evaluation, without installing trust settings
//! or copying the system's opaque exceptions into a future handshake.

use core_foundation::{
    array::CFArray,
    base::{CFType, TCFType},
    boolean::CFBoolean,
    dictionary::{CFDictionary, CFDictionaryRef},
    number::CFNumber,
    string::CFString,
};
use security_framework::trust::SecTrust;
use security_framework_sys::trust::{SecTrustRef, kSecTrustResultRecoverableTrustFailure};

type ResultMap = CFDictionary<CFString, CFType>;

pub(super) fn only_untrusted_long_leaf(trust: &SecTrust) -> bool {
    copy_result(trust).is_some_and(|result| matches_result(&result) == Some(true))
}

// SecTrustCopyResult is public, but the per-certificate detail keys can vary
// by OS version. An absent key, extra check or unexpected type means no pin.
fn matches_result(result: &ResultMap) -> Option<bool> {
    let outcome = result
        .find(CFString::new("TrustResultValue"))?
        .downcast::<CFNumber>()?
        .to_i64()?;
    if outcome != i64::from(kSecTrustResultRecoverableTrustFailure) {
        return None;
    }
    let details = result
        .find(CFString::new("TrustResultDetails"))?
        .downcast::<CFArray>()?;
    let leaf = single_detail(&details)?;
    let failed = |key| {
        leaf.find(CFString::new(key).as_CFTypeRef())
            .is_some_and(|value| *value == CFBoolean::false_value().as_CFTypeRef())
    };
    // macOS may add a parallel list of numeric codes for these same checks.
    let codes = leaf.contains_key(&CFString::new("StatusCodes").as_CFTypeRef());
    Some(
        leaf.len() == 2 + usize::from(codes)
            && failed("AnchorTrusted")
            && failed("OtherTrustValidityPeriod"),
    )
}

// security-framework 3.7 does not wrap SecTrustCopyResult.
#[allow(unsafe_code)]
fn copy_result(trust: &SecTrust) -> Option<ResultMap> {
    unsafe extern "C" {
        fn SecTrustCopyResult(trust: SecTrustRef) -> CFDictionaryRef;
    }
    // SAFETY: trust is a live SecTrust for this synchronous call. The API
    // returns a retained dictionary with CFString keys and CF object values.
    let raw = unsafe { SecTrustCopyResult(trust.as_concrete_TypeRef()) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: transfer the single Copy reference to the owning wrapper.
    Some(unsafe { ResultMap::wrap_under_create_rule(raw) })
}

#[allow(unsafe_code)]
fn single_detail(details: &CFArray) -> Option<CFDictionary> {
    if details.len() != 1 {
        return None;
    }
    let raw = *details.get(0)?;
    // SAFETY: this is a property-list array from SecTrustCopyResult. Its
    // elements are CF objects and the array is alive while we retain one.
    let entry = unsafe { CFType::wrap_under_get_rule(raw) };
    entry.downcast_into::<CFDictionary>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use security_framework_sys::trust::{kSecTrustResultDeny, kSecTrustResultFatalTrustFailure};

    fn accepts(outcome: u32, keys: &[&str], count: usize) -> bool {
        let pairs = keys
            .iter()
            .map(|k| (CFString::new(k), CFBoolean::false_value()))
            .collect::<Vec<_>>();
        let detail = CFDictionary::from_CFType_pairs(&pairs);
        let details = CFArray::from_CFTypes(&vec![detail; count]);
        let result = ResultMap::from_CFType_pairs(&[
            (
                CFString::new("TrustResultValue"),
                CFNumber::from(i64::from(outcome)).as_CFType(),
            ),
            (CFString::new("TrustResultDetails"), details.as_CFType()),
        ]);
        matches_result(&result) == Some(true)
    }

    #[test]
    fn only_a_single_recoverable_leaf_with_both_failures_qualifies() {
        let recoverable = kSecTrustResultRecoverableTrustFailure;
        let pair = ["AnchorTrusted", "OtherTrustValidityPeriod"];
        assert!(accepts(recoverable, &pair, 1));
        assert!(!accepts(kSecTrustResultDeny, &pair, 1));
        assert!(!accepts(kSecTrustResultFatalTrustFailure, &pair, 1));
        assert!(!accepts(recoverable, &pair, 2));
        assert!(!accepts(recoverable, &pair[..1], 1));
        assert!(!accepts(recoverable, &pair[1..], 1));
        for other in [
            "Revocation",
            "TemporalValidity",
            "SSLHostname",
            "WeakSignature",
            "Unknown",
        ] {
            assert!(!accepts(recoverable, &[pair[0], pair[1], other], 1));
        }
    }
}
