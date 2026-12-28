//! The lanes of the commits: which lines go from a commit to its parents, and where.

use std::collections::BTreeMap;

use office_core::repository::Commit;

/// A line from a commit to one of its parents. It leaves the lane of the commit at once, and it goes to
/// the lane of the parent just before the parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub from: usize,
    /// The row of the parent. The number of commits, if the list ends before the parent.
    pub to: usize,
    pub start: usize,
    /// The lane between the two commits.
    pub lane: usize,
    pub end: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Graph {
    /// The lane of each commit.
    pub lanes: Vec<usize>,
    pub lines: Vec<Line>,
    /// The number of lanes.
    pub width: usize,
}

/// The first free lane.
fn free(open: &mut Vec<Option<&str>>) -> usize {
    open.iter().position(Option::is_none).unwrap_or_else(|| {
        open.push(None);
        open.len() - 1
    })
}

impl Graph {
    pub fn read(commits: &[Commit]) -> Self {
        let rows: BTreeMap<&str, usize> = commits
            .iter()
            .enumerate()
            .map(|(row, commit)| (commit.hash.as_str(), row))
            .collect();
        // The commit that each lane waits for.
        let mut open: Vec<Option<&str>> = Vec::new();
        let mut graph = Self::default();
        for (row, commit) in commits.iter().enumerate() {
            let id = commit.hash.as_str();
            let lane = open.iter().position(|next| *next == Some(id));
            let lane = lane.unwrap_or_else(|| free(&mut open));
            for next in &mut open {
                if *next == Some(id) {
                    *next = None;
                }
            }
            graph.lanes.push(lane);
            for (index, parent) in commit.parents.iter().enumerate() {
                let parent = parent.as_str();
                let known = open.iter().position(|next| *next == Some(parent));
                let run = match known {
                    // The first parent continues its own lane until the row of the parent.
                    _ if index == 0 => lane,
                    Some(known) => known,
                    None => free(&mut open),
                };
                open[run] = Some(parent);
                graph.lines.push(Line {
                    from: row,
                    to: rows.get(parent).copied().unwrap_or(commits.len()),
                    start: lane,
                    lane: run,
                    end: run,
                });
            }
            graph.width = graph.width.max(open.len());
        }
        for line in &mut graph.lines {
            if let Some(end) = graph.lanes.get(line.to) {
                line.end = *end;
            }
        }
        graph
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commits(rows: &[(&str, &[&str])]) -> Vec<Commit> {
        let commit = |(id, parents): &(&str, &[&str])| Commit {
            hash: (*id).into(),
            title: String::new(),
            author: String::new(),
            at: 0,
            parents: parents.iter().map(|&parent| parent.into()).collect(),
            refs: Vec::new(),
            unpushed: false,
        };
        rows.iter().map(commit).collect()
    }

    #[test]
    fn branches_have_their_own_lanes() {
        // Two merges, and the branches start at different commits of the first lane.
        let graph = Graph::read(&commits(&[
            ("a", &["b"]),
            ("b", &["e", "c"]),
            ("c", &["d"]),
            ("d", &["g"]),
            ("e", &["g", "f"]),
            ("f", &["h"]),
            ("g", &["h"]),
            ("h", &["old"]),
        ]));
        assert_eq!(graph.lanes, [0, 0, 1, 1, 0, 2, 0, 0]);
        assert_eq!(graph.width, 3);
        let line = |from, to, start, lane, end| Line {
            from,
            to,
            start,
            lane,
            end,
        };
        // The merge, the end of its branch, and the line to a commit that is not in the list.
        for expected in [
            line(1, 2, 0, 1, 1),
            line(3, 6, 1, 1, 0),
            line(7, 8, 0, 0, 0),
        ] {
            assert!(graph.lines.contains(&expected), "{expected:?}");
        }
    }

    #[test]
    fn two_first_commits_and_no_commits_are_good() {
        let graph = Graph::read(&commits(&[("a", &[]), ("b", &[])]));
        assert_eq!((graph.lanes, graph.lines), (vec![0, 0], Vec::new()));
        assert_eq!(Graph::read(&[]), Graph::default());
    }

    #[test]
    fn a_merge_of_an_open_lane_uses_it() {
        let graph = Graph::read(&commits(&[
            ("a", &["d"]),
            ("b", &["c", "d"]),
            ("c", &["d"]),
            ("d", &[]),
        ]));
        assert_eq!(graph.lanes, [0, 1, 1, 0]);
        let merge = graph
            .lines
            .iter()
            .find(|line| line.from == 1 && line.to == 3);
        assert_eq!(merge.map(|line| line.lane), Some(0));
    }
}
