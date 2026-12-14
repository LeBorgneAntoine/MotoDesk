//! The public halves of the keys an installer of Motodesk may be signed with
//! (docs/mises-a-jour.md). They are not secret. The release tool reads this file too, and signs
//! with no key that is not here.

/// An installer signed by any one of these is accepted. Each is the content of a minisign
/// `.pub` file, as `cargo packager signer generate` writes it. An installed copy knows only the
/// keys it was built with: taking one away, or signing with a new one, leaves behind every copy
/// that has not been updated since.
pub const PUBLIC_KEYS: &[&str] = &[
    // The key releases are signed with.
    "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDk3QUE4ODg0MzI4MDE5MjEKUldRaEdZQXloSWlxbHpZRFdhZldEbVVtVExJZkRFSU9yWlZrbzMvNmRtd04zQStrUkpyM2tJWVAK",
    // The spare. Its private half stays offline, and signs only if the first is lost or leaked.
    "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDMyNzcwMjc4Mzc4MzM5NzUKUldSMU9ZTTNlQUozTW1NWG1DcFBsMFBUZDltck4vd3ZQM3RQQWlJTGh0SC9yVmNoeUcxQ3llemsK",
];
