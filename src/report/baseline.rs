//! Compares merged findings with a baseline report's findings.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};

use super::merge::{Evidence, Input, Owners};
use super::{Coverage, LineRange};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    New,
    Existing,
    Unbaselined,
    Resolved,
    Unverified,
}

impl Status {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Existing => "existing",
            Self::Unbaselined => "unbaselined",
            Self::Resolved => "resolved",
            Self::Unverified => "unverified",
        }
    }
}

pub(crate) struct Comparison {
    pub(crate) resolved: Vec<Evidence>,
    pub(crate) unverified: Vec<Evidence>,
}

#[derive(Hash, PartialEq, Eq)]
struct MatchKey {
    engine: String,
    package: Option<String>,
    rule: Option<String>,
    file: Option<String>,
    message: String,
    related_files: Vec<String>,
}

fn match_key(item: &Evidence) -> MatchKey {
    let mut related_files: Vec<String> = item
        .related
        .iter()
        .map(|location| location.file.clone())
        .collect();
    related_files.sort_unstable();
    MatchKey {
        engine: item.engine.clone(),
        package: item.package.clone(),
        rule: item.rule.clone(),
        file: item.location.as_ref().map(|location| location.file.clone()),
        message: item
            .fallback_raw
            .clone()
            .unwrap_or_else(|| item.message.clone()),
        related_files,
    }
}

#[derive(Default)]
struct FileCoverage {
    whole: bool,
    ranges: HashSet<LineRange>,
}

impl FileCoverage {
    fn covers(&self, range: Option<LineRange>) -> bool {
        match range {
            Some(range) => self.whole || self.ranges.contains(&range),
            None => self.whole,
        }
    }
}

struct CoverageIndex {
    packages: HashMap<String, HashSet<String>>,
    files: HashMap<String, HashMap<String, FileCoverage>>,
}

impl CoverageIndex {
    fn new(inputs: &[Input]) -> Self {
        let mut index = Self {
            packages: HashMap::new(),
            files: HashMap::new(),
        };
        for input in inputs {
            if let Some(file) = &input.scope.file {
                if input
                    .results
                    .iter()
                    .any(|result| result.coverage == Coverage::Complete)
                {
                    let coverage = index
                        .files
                        .entry(input.engine.clone())
                        .or_default()
                        .entry(file.clone())
                        .or_default();
                    match input.scope.range {
                        Some(range) => {
                            coverage.ranges.insert(range);
                        }
                        None => {
                            coverage.whole = true;
                        }
                    }
                }
                continue;
            }
            for result in &input.results {
                if result.coverage != Coverage::Complete {
                    continue;
                }
                if let Some(package) = &result.package {
                    index
                        .packages
                        .entry(input.engine.clone())
                        .or_default()
                        .insert(package.clone());
                }
            }
        }
        index
    }

    /// Whether this set has a complete result covering the engine, package, file, and scope range.
    fn covers(
        &self,
        engine: &str,
        package: Option<&str>,
        file: Option<&str>,
        range: Option<LineRange>,
    ) -> bool {
        if let Some(package) = package {
            if self
                .packages
                .get(engine)
                .is_some_and(|packages| packages.contains(package))
            {
                return true;
            }
        }
        if let Some(file) = file {
            return self
                .files
                .get(engine)
                .and_then(|files| files.get(file))
                .is_some_and(|coverage| coverage.covers(range));
        }
        false
    }
}

fn unmatched_status(
    item: &Evidence,
    coverage: &CoverageIndex,
    inputs: &[Input],
    owners: &Owners,
    when_covered: Status,
    when_uncovered: Status,
) -> Status {
    let range = owners
        .find_owner(item)
        .and_then(|(input_index, _)| inputs[input_index].scope.range);
    let file = item
        .location
        .as_ref()
        .map(|location| location.file.as_str());
    if coverage.covers(&item.engine, item.package.as_deref(), file, range) {
        when_covered
    } else {
        when_uncovered
    }
}

fn position_order(item: &Evidence) -> (Option<u64>, Option<u64>, &str) {
    (
        item.location.as_ref().and_then(|location| location.line),
        item.location.as_ref().and_then(|location| location.column),
        &item.text,
    )
}

fn sort_for_pairing(indices: &mut [usize], evidence: &[Evidence]) {
    indices.sort_by(|&left, &right| {
        position_order(&evidence[left]).cmp(&position_order(&evidence[right]))
    });
}

fn line_of(item: &Evidence) -> Option<u64> {
    item.location.as_ref().and_then(|location| location.line)
}

/// Pairs matching items for one key and returns existing current, unmatched current, and unmatched baseline indices.
fn pair_bucket(
    mut current: Vec<usize>,
    mut baseline: Vec<usize>,
    current_evidence: &[Evidence],
    baseline_evidence: &[Evidence],
) -> (Vec<usize>, Vec<usize>, Vec<usize>) {
    sort_for_pairing(&mut current, current_evidence);
    sort_for_pairing(&mut baseline, baseline_evidence);
    let mut baseline_by_line: HashMap<Option<u64>, VecDeque<usize>> = HashMap::new();
    for (position, &index) in baseline.iter().enumerate() {
        baseline_by_line
            .entry(line_of(&baseline_evidence[index]))
            .or_default()
            .push_back(position);
    }
    let mut baseline_matched = vec![false; baseline.len()];
    let mut existing = Vec::new();
    let mut unmatched_current = Vec::new();
    for &index in &current {
        let line = line_of(&current_evidence[index]);
        match baseline_by_line
            .get_mut(&line)
            .and_then(|queue| queue.pop_front())
        {
            Some(position) => {
                baseline_matched[position] = true;
                existing.push(index);
            }
            None => unmatched_current.push(index),
        }
    }
    let mut unmatched_baseline: Vec<usize> = baseline
        .into_iter()
        .zip(baseline_matched)
        .filter_map(|(index, matched)| (!matched).then_some(index))
        .collect();
    let paired = unmatched_current.len().min(unmatched_baseline.len());
    let leftover_current = unmatched_current.split_off(paired);
    existing.extend(unmatched_current);
    let leftover_baseline = unmatched_baseline.split_off(paired);
    (existing, leftover_current, leftover_baseline)
}

fn plain_order(left: &Evidence, right: &Evidence) -> Ordering {
    left.classification
        .cmp(&right.classification)
        .then_with(|| {
            left.location
                .as_ref()
                .map(|location| location.file.as_str())
                .cmp(
                    &right
                        .location
                        .as_ref()
                        .map(|location| location.file.as_str()),
                )
        })
        .then_with(|| {
            left.location
                .as_ref()
                .and_then(|location| location.line)
                .cmp(&right.location.as_ref().and_then(|location| location.line))
        })
        .then_with(|| left.rule.as_deref().cmp(&right.rule.as_deref()))
        .then_with(|| {
            left.location
                .as_ref()
                .and_then(|location| location.column)
                .cmp(&right.location.as_ref().and_then(|location| location.column))
        })
        .then_with(|| left.message.cmp(&right.message))
        .then_with(|| left.text.cmp(&right.text))
}

pub(crate) fn compare(
    current_inputs: &[Input],
    current: &mut [Evidence],
    baseline_inputs: &[Input],
    mut baseline: Vec<Evidence>,
) -> Comparison {
    let current_owners = Owners::new(current_inputs);
    let baseline_owners = Owners::new(baseline_inputs);
    let baseline_coverage = CoverageIndex::new(baseline_inputs);
    let current_coverage = CoverageIndex::new(current_inputs);
    let mut current_buckets: HashMap<MatchKey, Vec<usize>> = HashMap::new();
    for (index, item) in current.iter().enumerate() {
        current_buckets
            .entry(match_key(item))
            .or_default()
            .push(index);
    }
    let mut baseline_buckets: HashMap<MatchKey, Vec<usize>> = HashMap::new();
    for (index, item) in baseline.iter().enumerate() {
        baseline_buckets
            .entry(match_key(item))
            .or_default()
            .push(index);
    }
    let mut unmatched_baseline_indices = Vec::new();
    for (key, current_indices) in current_buckets {
        let baseline_indices = baseline_buckets.remove(&key).unwrap_or_default();
        let (existing, unmatched_current, unmatched_baseline) =
            pair_bucket(current_indices, baseline_indices, current, &baseline);
        for index in existing {
            current[index].status = Some(Status::Existing);
        }
        for index in unmatched_current {
            let status = unmatched_status(
                &current[index],
                &baseline_coverage,
                current_inputs,
                &current_owners,
                Status::New,
                Status::Unbaselined,
            );
            current[index].status = Some(status);
        }
        unmatched_baseline_indices.extend(unmatched_baseline);
    }
    for indices in baseline_buckets.into_values() {
        unmatched_baseline_indices.extend(indices);
    }
    for index in unmatched_baseline_indices {
        let status = unmatched_status(
            &baseline[index],
            &current_coverage,
            baseline_inputs,
            &baseline_owners,
            Status::Resolved,
            Status::Unverified,
        );
        baseline[index].status = Some(status);
    }
    let mut resolved = Vec::new();
    let mut unverified = Vec::new();
    for item in baseline {
        match item.status {
            Some(Status::Resolved) => resolved.push(item),
            Some(Status::Unverified) => unverified.push(item),
            _ => {}
        }
    }
    resolved.sort_by(plain_order);
    unverified.sort_by(plain_order);
    Comparison {
        resolved,
        unverified,
    }
}
