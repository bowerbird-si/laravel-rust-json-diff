#![no_main]

use laravel_rust_json_diff_core::{DiffOptions, JsonDiff, JsonHash, Limits};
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

    if let Ok(diff) = JsonDiff::with_limits::<&str>(&orig, &new_val, opts, &[], &limits) {
        if !opts.contains(DiffOptions::STOP_ON_DIFF)
            && let Some(patch) = diff.patch()
        {
            let mut copy = orig.clone();
            if patch.apply_with_limits(&mut copy, &limits).is_ok() {
                assert_eq!(&copy, diff.rearranged());
            }
        }
    }

    let hasher = JsonHash::with_limits(opts, limits);
    let _ = hasher.xor_hash(&orig, "");
});
