//! Quick start example showing JSON diff, key-order rearrangement, RFC 6902 patch,
//! and RFC 7396 merge patch.

use laravel_rust_json_diff::{DiffOptions, Error, JsonDiff, JsonMergePatch};
use serde_json::json;

fn main() -> Result<(), Error> {
    let original = json!({
        "name": "order-100",
        "items": [
            {"sku": "A1", "qty": 2},
            {"sku": "B2", "qty": 1}
        ],
        "draft": true
    });

    let updated = json!({
        "currency": "EUR",
        "items": [
            {"sku": "B2", "qty": 3},
            {"sku": "A1", "qty": 2}
        ],
        "name": "order-100"
    });

    let diff = JsonDiff::new(&original, &updated, DiffOptions::REARRANGE_ARRAYS)?;
    assert_eq!(diff.diff_cnt(), 3);

    // Apply the generated RFC 6902 JSON Patch atomically to the original document.
    let mut patched = original.clone();
    if let Some(patch) = diff.patch() {
        patch.apply(&mut patched)?;
    }
    assert_eq!(&patched, diff.rearranged());

    // Apply the generated RFC 7396 JSON Merge Patch to the original document.
    let mut merged = original.clone();
    if let Some(merge_patch) = diff.merge_patch() {
        JsonMergePatch::apply(&mut merged, merge_patch)?;
    }
    assert_eq!(&merged, diff.rearranged());

    println!("Diff count: {}", diff.diff_cnt());
    if let Some(patch) = diff.patch() {
        println!("RFC 6902 patch: {}", patch.export());
    }
    Ok(())
}
