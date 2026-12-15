// Ported from swaggest/json-diff v3.12.1 (MIT): https://github.com/swaggest/json-diff

//! Recursive JSON value search-and-replace with optional linear-time path regex filtering.

use crate::diff::{DiffOptions, JsonDiff};
use crate::error::{Error, LimitError};
use crate::limits::{Limits, measure_value};
use crate::pointer::JsonPointer;
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

/// Recursively replaces every node equal to `search` with `replace`, optionally filtered by a
/// path regular expression.
///
/// Mirrors PHP `Swaggest\JsonDiff\JsonValueReplace`.
#[derive(Debug, Clone)]
pub struct JsonValueReplace {
    search: Value,
    replace: Value,
    path_filter: Option<Regex>,
    limits: Limits,
    affected_paths: Vec<String>,
}

impl JsonValueReplace {
    /// Creates a new `JsonValueReplace` without a path filter using default [`Limits`].
    ///
    /// Mirrors `new JsonValueReplace($search, $replace)`.
    #[must_use]
    pub fn new(search: Value, replace: Value) -> Self {
        Self {
            search,
            replace,
            path_filter: None,
            limits: Limits::default(),
            affected_paths: Vec::new(),
        }
    }

    /// Creates a new `JsonValueReplace` with a Rust regular expression path filter and default
    /// [`Limits`].
    ///
    /// Mirrors `new JsonValueReplace($search, $replace, $pathFilter)`. Uses Rust's linear-time
    /// `regex` crate (no catastrophic backtracking) bounded by [`Limits::max_regex_size`].
    pub fn with_path_filter(search: Value, replace: Value, pattern: &str) -> Result<Self, Error> {
        Self::with_path_filter_and_limits(search, replace, pattern, Limits::default())
    }

    /// Creates a new `JsonValueReplace` with custom [`Limits`] and an optional path filter regex.
    pub fn with_path_filter_and_limits(
        search: Value,
        replace: Value,
        pattern: &str,
        limits: Limits,
    ) -> Result<Self, Error> {
        let regex = RegexBuilder::new(pattern)
            .size_limit(limits.max_regex_size())
            .build()
            .map_err(|e| Error::InvalidRegex {
                message: e.to_string(),
            })?;
        Ok(Self {
            search,
            replace,
            path_filter: Some(regex),
            limits,
            affected_paths: Vec::new(),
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
        }
    }

    /// Returns the JSON Pointer paths replaced by previous calls to [`Self::process`].
    ///
    /// Mirrors `$replace->affectedPaths`.
    #[must_use]
    pub fn affected_paths(&self) -> &[String] {
        &self.affected_paths
    }

    /// Recursively replaces matching nodes in `data` and returns the transformed [`Value`].
    ///
    /// Mirrors `JsonValueReplace::process($data)`.
    pub fn process(&mut self, data: &Value) -> Result<Value, Error> {
        self.limits.validate_value(data)?;
        self.limits.validate_value(&self.search)?;
        let replace_metrics = measure_value(&self.replace, &self.limits)?;

        let mut path = String::new();
        let mut nodes_budget: usize = 0;
        let result = self.process_inner(data, &mut path, 0, replace_metrics.nodes, &mut nodes_budget)?;
        self.limits.validate_value(&result)?;
        Ok(result)
    }

    fn process_inner(
        &mut self,
        data: &Value,
        path: &mut String,
        depth: usize,
        replace_nodes: usize,
        nodes_budget: &mut usize,
    ) -> Result<Value, Error> {
        if depth > self.limits.max_depth() {
            return Err(LimitError::DepthExceeded {
                limit: self.limits.max_depth(),
            }
            .into());
        }

        let check = match &self.path_filter {
            Some(re) => re.is_match(path),
            None => true,
        };

        if !data.is_object() && !data.is_array() {
            if check && data == &self.search {
                *nodes_budget = nodes_budget.saturating_add(replace_nodes);
                if *nodes_budget > self.limits.max_nodes() {
                    return Err(LimitError::NodesExceeded {
                        nodes: *nodes_budget,
                        limit: self.limits.max_nodes(),
                    }
                    .into());
                }
                self.affected_paths.push(path.clone());
                return Ok(self.replace.clone());
            }
            *nodes_budget = nodes_budget.saturating_add(1);
            if *nodes_budget > self.limits.max_nodes() {
                return Err(LimitError::NodesExceeded {
                    nodes: *nodes_budget,
                    limit: self.limits.max_nodes(),
                }
                .into());
            }
            return Ok(data.clone());
        }

        if check {
            let diff = JsonDiff::with_limits::<&str>(
                data,
                &self.search,
                DiffOptions::STOP_ON_DIFF | DiffOptions::SKIP_JSON_PATCH | DiffOptions::SKIP_JSON_MERGE_PATCH,
                &[],
                &self.limits,
            )?;
            if diff.diff_cnt() == 0 {
                *nodes_budget = nodes_budget.saturating_add(replace_nodes);
                if *nodes_budget > self.limits.max_nodes() {
                    return Err(LimitError::NodesExceeded {
                        nodes: *nodes_budget,
                        limit: self.limits.max_nodes(),
                    }
                    .into());
                }
                self.affected_paths.push(path.clone());
                return Ok(self.replace.clone());
            }
        }

        *nodes_budget = nodes_budget.saturating_add(1);
        if *nodes_budget > self.limits.max_nodes() {
            return Err(LimitError::NodesExceeded {
                nodes: *nodes_budget,
                limit: self.limits.max_nodes(),
            }
            .into());
        }

        match data {
            Value::Object(map) => {
                let mut out = Map::with_capacity(map.len());
                for (key, val) in map {
                    let saved = path.len();
                    path.push('/');
                    path.push_str(&JsonPointer::escape_segment(key, false));
                    let next = self.process_inner(val, path, depth + 1, replace_nodes, nodes_budget)?;
                    path.truncate(saved);
                    out.insert(key.clone(), next);
                }
                Ok(Value::Object(out))
            }
            Value::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for (idx, val) in items.iter().enumerate() {
                    let saved = path.len();
                    path.push('/');
                    path.push_str(&idx.to_string());
                    let next = self.process_inner(val, path, depth + 1, replace_nodes, nodes_budget)?;
                    path.truncate(saved);
                    out.push(next);
                }
                Ok(Value::Array(out))
            }
            _ => Ok(data.clone()),
        }
    }
}
