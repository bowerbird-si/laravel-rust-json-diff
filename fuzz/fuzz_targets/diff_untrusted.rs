#![no_main]

use laravel_rust_json_diff_core::{DiffOptions, Error, JsonDiff, JsonHash, JsonMergePatch, Limits};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }
    let flags_byte = data[0];
    let rest = &data[1..];

    let limits = Limits::default()
        .with_max_depth(24)
        .with_max_document_bytes(64 * 1024)
        .with_max_nodes(2_000)
        .with_max_patch_ops(512)
        .with_max_pointer_segments(32)
        .with_max_work_steps(50_000);

    let (orig_bytes, new_bytes) = match rest.iter().position(|&b| b == 0) {
        Some(idx) => (&rest[..idx], &rest[idx + 1..]),
        None => (rest, rest),
    };

    let Ok(orig) = limits.parse_json_slice(orig_bytes) else {
        return;
    };
    let Ok(new_val) = limits.parse_json_slice(new_bytes) else {
        return;
    };

    let mut opts = DiffOptions::NONE;
    if (flags_byte & 1) != 0 {
        opts |= DiffOptions::REARRANGE_ARRAYS;
    }
    if (flags_byte & 2) != 0 {
        opts |= DiffOptions::STOP_ON_DIFF;
    }
    if (flags_byte & 4) != 0 {
        opts |= DiffOptions::JSON_URI_FRAGMENT_ID;
    }
    if (flags_byte & 8) != 0 {
        opts |= DiffOptions::COLLECT_MODIFIED_DIFF;
    }
    if (flags_byte & 16) != 0 {
        opts |= DiffOptions::SKIP_TEST_OPS;
    }

    if let Ok(diff) = JsonDiff::with_limits::<&str>(&orig, &new_val, opts, &[], &limits)
        && !opts.contains(DiffOptions::STOP_ON_DIFF)
    {
        if let Some(patch) = diff.patch() {
            let mut copy = orig.clone();
            match patch.apply_with_limits(&mut copy, &limits) {
                Ok(()) => assert_eq!(&copy, diff.rearranged()),
                Err(Error::LimitExceeded(_)) => {}
                Err(err) => panic!("generated RFC 6902 patch failed unexpectedly: {err}"),
            }
        }

        if let Some(mp) = diff.merge_patch() {
            let mut merged = orig.clone();
            match JsonMergePatch::apply_with_limits(&mut merged, mp, &limits) {
                Ok(()) => assert_eq!(&merged, diff.rearranged()),
                Err(Error::LimitExceeded(_)) => {}
                Err(err) => panic!("generated RFC 7396 merge patch failed unexpectedly: {err}"),
            }
        } else {
            assert!(
                diff.unrepresentable_merge_path().is_some(),
                "merge_patch() may only be None when unrepresentable"
            );
        }
    }

    let hasher = JsonHash::with_limits(opts, limits);
    let _ = hasher.xor_hash(&orig, "");
});
