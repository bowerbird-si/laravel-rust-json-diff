// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! Recursive JSON value search-and-replace with bounded linear-time path regex filtering.

use crate::error::{Error, LimitError, bound_token};
use crate::limits::{
    Limits, ValueMetrics, WorkBudget, clone_value_iteratively, drop_value_iteratively, escaped_json_str_len,
    json_values_equal, measure_value,
};
use crate::pointer::JsonPointer;
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

/// Recursively replaces every node equal to `search` with `replace`, optionally filtered by a
/// path regular expression.
///
/// Mirrors PHP `Swaggest\JsonDiff\JsonValueReplace`. Node matching distinguishes JSON objects
/// from JSON arrays (`{}` != `[]`) and uses PHP-style strict scalar equality (`1` != `1.0`).
#[derive(Debug)]
pub struct JsonValueReplace {
    search: Value,
    replace: Value,
    path_filter: Option<Regex>,
    limits: Limits,
    affected_paths: Vec<String>,
    affected_paths_bytes: usize,
}

impl Clone for JsonValueReplace {
    fn clone(&self) -> Self {
        Self {
            search: clone_value_iteratively(&self.search),
            replace: clone_value_iteratively(&self.replace),
            path_filter: self.path_filter.clone(),
            limits: self.limits,
            affected_paths: self.affected_paths.clone(),
            affected_paths_bytes: self.affected_paths_bytes,
        }
    }
}

impl Drop for JsonValueReplace {
    fn drop(&mut self) {
        let search = std::mem::replace(&mut self.search, Value::Null);
        let replace = std::mem::replace(&mut self.replace, Value::Null);
        drop_value_iteratively(search);
        drop_value_iteratively(replace);
    }
}

impl JsonValueReplace {
    /// Creates a new `JsonValueReplace` without a path filter using default [`Limits`].
    ///
    /// Mirrors `new JsonValueReplace($search, $replace)`.
    #[must_use]
    pub fn new(search: Value, replace: Value) -> Self {
        Self::with_limits(search, replace, Limits::default())
    }

    /// Creates a new `JsonValueReplace` with a Rust regular expression path filter and default
    /// [`Limits`].
    ///
    /// Mirrors `new JsonValueReplace($search, $replace, $pathFilter)`. Uses Rust's linear-time
    /// `regex` crate (no catastrophic backtracking), enforcing [`Limits::max_regex_size`] on both
    /// raw pattern byte length and compiled automaton size.
    pub fn with_path_filter(search: Value, replace: Value, pattern: &str) -> Result<Self, Error> {
        Self::with_path_filter_and_limits(search, replace, pattern, Limits::default())
    }

    /// Creates a new `JsonValueReplace` with custom [`Limits`] and a path filter regex.
    pub fn with_path_filter_and_limits(
        search: Value,
        replace: Value,
        pattern: &str,
        limits: Limits,
    ) -> Result<Self, Error> {
        // Cap raw pattern bytes BEFORE invoking the regex parser.
        if pattern.len() > limits.max_regex_size() {
            drop_value_iteratively(search);
            drop_value_iteratively(replace);
            return Err(Error::InvalidRegex {
                message: format!(
                    "pattern length {} bytes exceeds limit of {} bytes",
                    pattern.len(),
                    limits.max_regex_size()
                ),
            });
        }
        let regex = match RegexBuilder::new(pattern)
            .size_limit(limits.max_regex_size())
            .build()
        {
            Ok(re) => re,
            Err(err) => {
                drop_value_iteratively(search);
                drop_value_iteratively(replace);
                return Err(Error::InvalidRegex {
                    message: bound_token(&err.to_string()),
                });
            }
        };
        Ok(Self {
            search,
            replace,
            path_filter: Some(regex),
            limits,
            affected_paths: Vec::new(),
            affected_paths_bytes: 0,
        })
    }

    /// Creates a new `JsonValueReplace` with custom [`Limits`] and no path filter.
    #[must_use]
    pub fn with_limits(search: Value, replace: Value, limits: Limits) -> Self {
        Self {
            search,
            replace,
            path_filter: None,
            limits,
            affected_paths: Vec::new(),
            affected_paths_bytes: 0,
        }
    }

    /// Returns the JSON Pointer paths replaced by previous successful calls to [`Self::process`].
    ///
    /// Mirrors `$replace->affectedPaths`.
    #[must_use]
    pub fn affected_paths(&self) -> &[String] {
        &self.affected_paths
    }

    /// Clears the accumulated [`Self::affected_paths`] history.
    pub fn clear_affected_paths(&mut self) {
        self.affected_paths.clear();
        self.affected_paths_bytes = 0;
    }

    /// Drains and returns the accumulated [`Self::affected_paths`] history.
    pub fn take_affected_paths(&mut self) -> Vec<String> {
        self.affected_paths_bytes = 0;
        std::mem::take(&mut self.affected_paths)
    }

    /// Recursively replaces matching nodes in `data` and returns the transformed [`Value`].
    ///
    /// Enforces depth, output node count, output byte size, work steps, and retained path bytes
    /// **before** cloning any replacement subtree. On error, [`Self::affected_paths`] is left
    /// unchanged.
    ///
    /// Mirrors `JsonValueReplace::process($data)`.
    pub fn process(&mut self, data: &Value) -> Result<Value, Error> {
        self.limits.validate_value(data)?;
        self.limits.validate_value(&self.search)?;
        let replace_metrics = measure_value(&self.replace, &self.limits)?;

        let mut path = String::new();
        let mut state = ReplaceState {
            nodes_budget: 0,
            bytes_budget: 0,
            staged_paths: Vec::new(),
            staged_paths_bytes: self.affected_paths_bytes,
            budget: WorkBudget::new(&self.limits),
        };

        let result = self.process_inner(data, &mut path, 0, replace_metrics, &mut state)?;
        self.affected_paths.extend(state.staged_paths);
        self.affected_paths_bytes = state.staged_paths_bytes;
        Ok(result)
    }

    fn process_inner(
        &self,
        data: &Value,
        path: &mut String,
        depth: usize,
        replace_metrics: ValueMetrics,
        state: &mut ReplaceState,
    ) -> Result<Value, Error> {
        let max_depth = self.limits.effective_max_depth();
        if depth > max_depth {
            return Err(LimitError::DepthExceeded { limit: max_depth }.into());
        }
        state.budget.charge(1)?;

        let check = match &self.path_filter {
            Some(re) => re.is_match(path),
            None => true,
        };

        if check && json_values_equal(data, &self.search, false, &self.limits, &mut state.budget)? {
            // Enforce combined depth, nodes, output bytes, and retained path bytes BEFORE cloning!
            let combined_depth = depth.saturating_add(replace_metrics.depth);
            if combined_depth > max_depth {
                return Err(LimitError::DepthExceeded { limit: max_depth }.into());
            }
            state.charge_nodes(replace_metrics.nodes, &self.limits)?;
            state.charge_bytes(replace_metrics.estimated_bytes, &self.limits)?;
            state.charge_path(path.len(), &self.limits)?;
            state.budget.charge(replace_metrics.nodes)?;
            state.staged_paths.push(path.clone());
            return Ok(self.replace.clone());
        }

        match data {
            Value::Object(map) => {
                state.charge_nodes(1, &self.limits)?;
                state.charge_bytes(2, &self.limits)?;
                let mut out = Map::with_capacity(map.len());
                for (i, (key, val)) in map.iter().enumerate() {
                    let key_bytes = usize::from(i > 0)
                        .saturating_add(escaped_json_str_len(key))
                        .saturating_add(1);
                    state.charge_bytes(key_bytes, &self.limits)?;

                    let saved = path.len();
                    let escaped = JsonPointer::escape_segment(key, false);
                    let next_path_len = saved.saturating_add(1).saturating_add(escaped.len());
                    if next_path_len > self.limits.max_document_bytes() {
                        return Err(LimitError::DocumentBytesExceeded {
                            size: next_path_len,
                            limit: self.limits.max_document_bytes(),
                        }
                        .into());
                    }
                    path.push('/');
                    path.push_str(&escaped);
                    let next = self.process_inner(val, path, depth + 1, replace_metrics, state)?;
                    path.truncate(saved);
                    out.insert(key.clone(), next);
                }
                Ok(Value::Object(out))
            }
            Value::Array(items) => {
                state.charge_nodes(1, &self.limits)?;
                state.charge_bytes(2, &self.limits)?;
                let mut out = Vec::with_capacity(items.len());
                for (idx, val) in items.iter().enumerate() {
                    if idx > 0 {
                        state.charge_bytes(1, &self.limits)?;
                    }
                    let saved = path.len();
                    path.push('/');
                    path.push_str(&idx.to_string());
                    let next = self.process_inner(val, path, depth + 1, replace_metrics, state)?;
                    path.truncate(saved);
                    out.push(next);
                }
                Ok(Value::Array(out))
            }
            scalar => {
                let m = measure_value(scalar, &self.limits)?;
                state.charge_nodes(1, &self.limits)?;
                state.charge_bytes(m.estimated_bytes, &self.limits)?;
                Ok(scalar.clone())
            }
        }
    }
}

struct ReplaceState {
    nodes_budget: usize,
    bytes_budget: usize,
    staged_paths: Vec<String>,
    staged_paths_bytes: usize,
    budget: WorkBudget,
}

impl ReplaceState {
    fn charge_nodes(&mut self, add: usize, limits: &Limits) -> Result<(), Error> {
        let next = self.nodes_budget.saturating_add(add);
        if next > limits.max_nodes() {
            return Err(LimitError::NodesExceeded {
                nodes: next,
                limit: limits.max_nodes(),
            }
            .into());
        }
        self.nodes_budget = next;
        Ok(())
    }

    fn charge_bytes(&mut self, add: usize, limits: &Limits) -> Result<(), Error> {
        let next = self.bytes_budget.saturating_add(add);
        if next > limits.max_document_bytes() {
            return Err(LimitError::DocumentBytesExceeded {
                size: next,
                limit: limits.max_document_bytes(),
            }
            .into());
        }
        self.bytes_budget = next;
        Ok(())
    }

    fn charge_path(&mut self, path_len: usize, limits: &Limits) -> Result<(), Error> {
        let next = self
            .staged_paths_bytes
            .saturating_add(path_len)
            .saturating_add(24);
        if next > limits.max_document_bytes() {
            return Err(LimitError::DocumentBytesExceeded {
                size: next,
                limit: limits.max_document_bytes(),
            }
            .into());
        }
        self.staged_paths_bytes = next;
        Ok(())
    }
}
