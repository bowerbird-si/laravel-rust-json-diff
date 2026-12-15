<?php

declare(strict_types=1);

require __DIR__ . '/vendor/autoload.php';

use Swaggest\JsonDiff\Exception as DiffException;
use Swaggest\JsonDiff\InvalidFieldTypeException;
use Swaggest\JsonDiff\JsonDiff;
use Swaggest\JsonDiff\JsonHash;
use Swaggest\JsonDiff\JsonMergePatch;
use Swaggest\JsonDiff\JsonPatch;
use Swaggest\JsonDiff\JsonPointer;
use Swaggest\JsonDiff\JsonPointerException;
use Swaggest\JsonDiff\JsonValueReplace;
use Swaggest\JsonDiff\MissingFieldException;
use Swaggest\JsonDiff\PatchTestOperationFailedException;
use Swaggest\JsonDiff\PathException;
use Swaggest\JsonDiff\UnknownOperationException;

$root = dirname(__DIR__, 2);
$casesDir = $root . '/conformance/cases';
$fixturesDir = $root . '/conformance/fixtures';

if (!is_dir($fixturesDir)) {
    mkdir($fixturesDir, 0755, true);
}

/**
 * Deep clone any JSON-decoded PHP value (objects and nested arrays/objects).
 *
 * @param mixed $value
 * @return mixed
 */
function deepClone($value)
{
    if ($value instanceof \stdClass) {
        $out = new \stdClass();
        foreach (get_object_vars($value) as $k => $v) {
            $out->$k = deepClone($v);
        }
        return $out;
    }
    if (is_array($value)) {
        $out = [];
        foreach ($value as $k => $v) {
            $out[$k] = deepClone($v);
        }
        return $out;
    }
    return $value;
}

/**
 * Decode JSON string preserving object/array distinction and key order.
 *
 * @param string $json
 * @return mixed
 */
function decodeJson(string $json)
{
    return json_decode($json, false, 512, JSON_THROW_ON_ERROR);
}

/**
 * Encode data with deterministic formatting and trailing newline.
 *
 * @param mixed $data
 * @return string
 */
function encodeFixture($data): string
{
    return json_encode(
        $data,
        JSON_PRETTY_PRINT
            | JSON_UNESCAPED_SLASHES
            | JSON_UNESCAPED_UNICODE
            | JSON_PRESERVE_ZERO_FRACTION
            | JSON_THROW_ON_ERROR
    ) . "\n";
}

/**
 * Classify a Swaggest\JsonDiff exception into a stable cross-language structure.
 *
 * @param \Throwable $e
 * @return array<string, mixed>
 */
function describeError(\Throwable $e): array
{
    $out = [
        'message' => $e->getMessage(),
    ];

    if ($e instanceof MissingFieldException) {
        $out['kind'] = 'missing_field';
        $out['field'] = $e->getMissingField();
    } elseif ($e instanceof InvalidFieldTypeException) {
        $out['kind'] = 'invalid_field_type';
        $out['field'] = $e->getField();
        $out['expected_type'] = $e->getExpectedType();
    } elseif ($e instanceof UnknownOperationException) {
        $out['kind'] = 'unknown_operation';
    } elseif ($e instanceof PatchTestOperationFailedException) {
        $out['kind'] = 'test_failed';
        $out['actual'] = $e->getActualValue();
    } elseif ($e instanceof PathException) {
        $out['kind'] = 'path_error';
        $out['field'] = $e->getField();
        $out['op_index'] = $e->getOpIndex();
    } elseif ($e instanceof JsonPointerException) {
        $out['kind'] = 'pointer_error';
    } elseif ($e instanceof DiffException) {
        $out['kind'] = 'diff_error';
    } else {
        $out['kind'] = 'other';
    }

    return $out;
}

/**
 * Map option name strings to JsonDiff bitmask.
 *
 * @param string[] $names
 * @return int
 */
function diffOptionsMask(array $names): int
{
    $map = [
        'rearrange_arrays' => JsonDiff::REARRANGE_ARRAYS,
        'stop_on_diff' => JsonDiff::STOP_ON_DIFF,
        'json_uri_fragment_id' => JsonDiff::JSON_URI_FRAGMENT_ID,
        'skip_json_patch' => JsonDiff::SKIP_JSON_PATCH,
        'skip_json_merge_patch' => JsonDiff::SKIP_JSON_MERGE_PATCH,
        'tolerate_associative_arrays' => JsonDiff::TOLERATE_ASSOCIATIVE_ARRAYS,
        'collect_modified_diff' => JsonDiff::COLLECT_MODIFIED_DIFF,
        'skip_test_ops' => JsonDiff::SKIP_TEST_OPS,
    ];
    $mask = 0;
    foreach ($names as $name) {
        if (!isset($map[$name])) {
            throw new \RuntimeException("Unknown diff option: $name");
        }
        $mask |= $map[$name];
    }
    return $mask;
}

/**
 * Map flag name strings to JsonPatch bitmask.
 *
 * @param string[] $names
 * @return int
 */
function patchFlagsMask(array $names): int
{
    $map = [
        'strict_mode' => JsonPatch::STRICT_MODE,
        'tolerate_associative_arrays' => JsonPatch::TOLERATE_ASSOCIATIVE_ARRAYS,
    ];
    $mask = 0;
    foreach ($names as $name) {
        if (!isset($map[$name])) {
            throw new \RuntimeException("Unknown patch flag: $name");
        }
        $mask |= $map[$name];
    }
    return $mask;
}

/**
 * Map flag name strings to JsonPointer bitmask.
 *
 * @param string[] $names
 * @return int
 */
function pointerFlagsMask(array $names): int
{
    $map = [
        'recursive_key_creation' => JsonPointer::RECURSIVE_KEY_CREATION,
        'strict_mode' => JsonPointer::STRICT_MODE,
        'skip_if_isset' => JsonPointer::SKIP_IF_ISSET,
        'tolerate_associative_arrays' => JsonPointer::TOLERATE_ASSOCIATIVE_ARRAYS,
    ];
    $mask = 0;
    foreach ($names as $name) {
        if (!isset($map[$name])) {
            throw new \RuntimeException("Unknown pointer flag: $name");
        }
        $mask |= $map[$name];
    }
    return $mask;
}

/**
 * Run a JsonDiff case.
 */
function runDiffCase(\stdClass $case): array
{
    $original = deepClone($case->original);
    $new = deepClone($case->new);
    $options = diffOptionsMask($case->options ?? []);
    $skipPaths = $case->skip_paths ?? [];

    $diff = new JsonDiff($original, $new, $options, $skipPaths);

    $modifiedDiff = [];
    foreach ($diff->getModifiedDiff() as $item) {
        $modifiedDiff[] = [
            'path' => $item->path,
            'original' => $item->original,
            'new' => $item->new,
        ];
    }

    $patch = $diff->getPatch();
    $patchExport = $patch !== null ? JsonPatch::export($patch) : null;

    // Also test applying the generated patch back to original when patch exists and stop_on_diff is off
    $patchRoundtripApplied = null;
    if ($patch !== null && !($options & JsonDiff::STOP_ON_DIFF) && empty($skipPaths)) {
        $doc = deepClone($case->original);
        $patch->apply($doc);
        $patchRoundtripApplied = $doc;
    }

    $expected = [
        'diff_cnt' => $diff->getDiffCnt(),
        'added_cnt' => $diff->getAddedCnt(),
        'removed_cnt' => $diff->getRemovedCnt(),
        'modified_cnt' => $diff->getModifiedCnt(),
        'added_paths' => $diff->getAddedPaths(),
        'removed_paths' => $diff->getRemovedPaths(),
        'modified_paths' => $diff->getModifiedPaths(),
        'added' => $diff->getAdded(),
        'removed' => $diff->getRemoved(),
        'modified_original' => $diff->getModifiedOriginal(),
        'modified_new' => $diff->getModifiedNew(),
        'modified_diff' => $modifiedDiff,
        'rearranged' => $diff->getRearranged(),
        'rearranged_json' => json_encode(
            $diff->getRearranged(),
            JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION
        ),
        'patch' => $patchExport,
        'merge_patch' => $diff->getMergePatch(),
    ];

    if ($patchRoundtripApplied !== null) {
        $expected['patch_applied'] = $patchRoundtripApplied;
    }

    return [
        'id' => $case->id,
        'original' => $case->original,
        'new' => $case->new,
        'options' => $case->options ?? [],
        'skip_paths' => $skipPaths,
        'expected' => $expected,
    ];
}

/**
 * Run a JsonPatch case (import, export, apply).
 */
function runPatchCase(\stdClass $case): array
{
    $doc = deepClone($case->doc);
    $flags = patchFlagsMask($case->flags ?? []);
    $stopOnError = $case->stop_on_error ?? true;

    $out = [
        'id' => $case->id,
        'doc' => $case->doc,
        'patch' => $case->patch,
        'flags' => $case->flags ?? [],
        'stop_on_error' => $stopOnError,
    ];
    if (isset($case->rfc_ref)) {
        $out['rfc_ref'] = $case->rfc_ref;
    }
    if (isset($case->comment)) {
        $out['comment'] = $case->comment;
    }

    try {
        $patch = JsonPatch::import($case->patch);
        $exported = JsonPatch::export($patch);
        if ($flags !== 0) {
            $patch->setFlags($flags);
        }
        $errors = $patch->apply($doc, $stopOnError);
        $out['expected'] = [
            'ok' => true,
            'doc' => $doc,
            'exported' => $exported,
            'errors' => array_map('describeError', $errors),
        ];
    } catch (\Throwable $e) {
        $out['expected'] = [
            'ok' => false,
            'error' => describeError($e),
        ];
    }

    return $out;
}

/**
 * Run a JsonMergePatch case (RFC 7396 apply + diff roundtrip).
 */
function runMergePatchCase(\stdClass $case): array
{
    $doc = deepClone($case->doc);
    JsonMergePatch::apply($doc, deepClone($case->patch));

    // Also compute JsonDiff::getMergePatch from original doc -> result and re-apply
    $diffDoc = deepClone($case->doc);
    $diff = new JsonDiff($diffDoc, deepClone($doc));
    $generatedMergePatch = $diff->getMergePatch();
    $roundtrip = deepClone($case->doc);
    JsonMergePatch::apply($roundtrip, deepClone($generatedMergePatch));

    $out = [
        'id' => $case->id,
        'doc' => $case->doc,
        'patch' => $case->patch,
    ];
    if (isset($case->rfc_ref)) {
        $out['rfc_ref'] = $case->rfc_ref;
    }
    if (isset($case->comment)) {
        $out['comment'] = $case->comment;
    }
    $out['expected'] = [
        'doc' => $doc,
        'generated_merge_patch' => $generatedMergePatch,
        'roundtrip_doc' => $roundtrip,
    ];
    return $out;
}

/**
 * Run a JsonPointer case.
 */
function runPointerCase(\stdClass $case): array
{
    $op = $case->op;
    $out = [
        'id' => $case->id,
        'op' => $op,
    ];
    if (isset($case->rfc_ref)) {
        $out['rfc_ref'] = $case->rfc_ref;
    }

    switch ($op) {
        case 'escape_segment':
            $uri = (bool)($case->uri_fragment ?? false);
            $out['key'] = $case->key;
            $out['uri_fragment'] = $uri;
            $out['expected'] = [
                'ok' => true,
                'result' => JsonPointer::escapeSegment($case->key, $uri),
            ];
            break;

        case 'build_path':
            $uri = (bool)($case->uri_fragment ?? false);
            $out['segments'] = $case->segments;
            $out['uri_fragment'] = $uri;
            $out['expected'] = [
                'ok' => true,
                'result' => JsonPointer::buildPath($case->segments, $uri),
            ];
            break;

        case 'split_path':
            $out['path'] = $case->path;
            try {
                $out['expected'] = [
                    'ok' => true,
                    'segments' => JsonPointer::splitPath($case->path),
                ];
            } catch (\Throwable $e) {
                $out['expected'] = [
                    'ok' => false,
                    'error' => describeError($e),
                ];
            }
            break;

        case 'get':
            $out['doc'] = $case->doc;
            $out['pointer'] = $case->pointer;
            try {
                $val = JsonPointer::getByPointer(deepClone($case->doc), $case->pointer);
                $out['expected'] = [
                    'ok' => true,
                    'value' => $val,
                ];
            } catch (\Throwable $e) {
                $out['expected'] = [
                    'ok' => false,
                    'error' => describeError($e),
                ];
            }
            break;

        case 'add':
            $flags = isset($case->flags) ? pointerFlagsMask($case->flags) : JsonPointer::RECURSIVE_KEY_CREATION;
            $out['doc'] = $case->doc;
            $out['pointer'] = $case->pointer;
            $out['value'] = $case->value;
            $out['flags'] = $case->flags ?? ['recursive_key_creation'];
            $doc = deepClone($case->doc);
            try {
                $segments = JsonPointer::splitPath($case->pointer);
                JsonPointer::add($doc, $segments, deepClone($case->value), $flags);
                $out['expected'] = [
                    'ok' => true,
                    'doc' => $doc,
                ];
            } catch (\Throwable $e) {
                $out['expected'] = [
                    'ok' => false,
                    'error' => describeError($e),
                ];
            }
            break;

        case 'remove':
            $flags = pointerFlagsMask($case->flags ?? []);
            $out['doc'] = $case->doc;
            $out['pointer'] = $case->pointer;
            $out['flags'] = $case->flags ?? [];
            $doc = deepClone($case->doc);
            try {
                $segments = JsonPointer::splitPath($case->pointer);
                $removed = JsonPointer::remove($doc, $segments, $flags);
                $out['expected'] = [
                    'ok' => true,
                    'doc' => $doc,
                    'removed' => $removed,
                ];
            } catch (\Throwable $e) {
                $out['expected'] = [
                    'ok' => false,
                    'error' => describeError($e),
                ];
            }
            break;

        default:
            throw new \RuntimeException("Unknown pointer op: $op");
    }

    return $out;
}

/**
 * Run a JsonHash or JsonValueReplace case.
 */
function runHashOrReplaceCase(\stdClass $case): array
{
    $op = $case->op;
    if ($op === 'xor_hash') {
        $options = diffOptionsMask($case->options ?? []);
        $path = $case->path ?? '';
        $hasher = new JsonHash($options);
        $raw = $hasher->xorHash(deepClone($case->data), $path);
        return [
            'id' => $case->id,
            'op' => $op,
            'data' => $case->data,
            'options' => $case->options ?? [],
            'path' => $path,
            'expected' => [
                'hex' => bin2hex($raw),
                'len' => strlen($raw),
            ],
        ];
    }

    if ($op === 'value_replace') {
        $pathFilter = $case->path_filter ?? null;
        $replacer = new JsonValueReplace(
            deepClone($case->search),
            deepClone($case->replace),
            $pathFilter
        );
        $result = $replacer->process(deepClone($case->data));
        return [
            'id' => $case->id,
            'op' => $op,
            'data' => $case->data,
            'search' => $case->search,
            'replace' => $case->replace,
            'path_filter' => $pathFilter,
            'expected' => [
                'result' => $result,
                'affected_paths' => $replacer->affectedPaths,
            ],
        ];
    }

    throw new \RuntimeException("Unknown hash/replace op: $op");
}

$suites = [
    'diff.json' => 'runDiffCase',
    'patch.json' => 'runPatchCase',
    'rfc6902-examples.json' => 'runPatchCase',
    'rfc7396-examples.json' => 'runMergePatchCase',
    'pointer.json' => 'runPointerCase',
    'hash-and-replace.json' => 'runHashOrReplaceCase',
];

$totalCases = 0;
$files = [];
$sources = [];

foreach ($suites as $filename => $runner) {
    $caseFile = $casesDir . '/' . $filename;
    if (!is_file($caseFile)) {
        throw new \RuntimeException("Missing case file: $caseFile");
    }
    $input = decodeJson((string)file_get_contents($caseFile));
    $fixtureCases = [];
    foreach ($input->cases as $case) {
        $fixtureCases[] = $runner($case);
        $totalCases++;
    }

    $fixtureDoc = [
        'suite' => $input->suite,
        'description' => $input->description,
    ];
    if (isset($input->provenance)) {
        $fixtureDoc['provenance'] = $input->provenance;
        $sources[$filename] = $input->provenance;
    }
    $fixtureDoc['cases'] = $fixtureCases;

    file_put_contents($fixturesDir . '/' . $filename, encodeFixture($fixtureDoc));
    $files[] = $filename;
}

// Read installed package versions from composer.lock
$lock = decodeJson((string)file_get_contents(__DIR__ . '/composer.lock'));
$packages = [];
foreach ($lock->packages as $pkg) {
    $packages[$pkg->name] = $pkg->version;
}
ksort($packages);

$manifest = [
    'format_version' => 1,
    'generator' => 'conformance/php/generate.php',
    'php' => PHP_VERSION,
    'extensions' => [
        'json' => phpversion('json') ?: PHP_VERSION,
    ],
    'packages' => $packages,
    'files' => $files,
    'case_count' => $totalCases,
    'standard_vectors' => $sources,
];

file_put_contents($fixturesDir . '/manifest.json', encodeFixture($manifest));
fwrite(STDOUT, "Generated $totalCases fixtures across " . count($files) . " files.\n");
