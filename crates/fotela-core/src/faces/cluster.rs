//! "Who is this?": the faces nobody named, grouped in two passes as Apple
//! describes (decision 5.5), each under the constraint that two faces of one
//! asset are two people (decisions 1 and 5.1). The first pass joins only very
//! close pairs; the second merges the groups it made, by the median similarity
//! between their faces, while that stays high enough.

use super::Params;
use super::vectors::{Matrix, dot, in_blocks, nearest};
use std::cmp::Ordering;
use std::collections::{BTreeSet, BinaryHeap};

/// How many of its nearest faces each face is compared with by the passes,
/// and how many of its nearest groups of several faces each such group is.
const NEIGHBOURS: usize = 16;
/// The second pass compares at most this many faces of each group, spread
/// over the group.
const SAMPLE: usize = 16;

/// The groups of `pool` (rows of `m`, ascending) of at least
/// [`Params::min_group`] faces, each ascending, no two of its faces on one
/// asset; `asset[i]` is the asset of `pool[i]`.
pub(super) fn cluster(m: &Matrix, pool: &[u32], asset: &[u32], p: &Params) -> Vec<Vec<u32>> {
    // One scan of every pair of faces serves both passes: the first pass
    // uses the closest neighbours, the second the others too.
    let near = nearest(m, pool, NEIGHBOURS, p.merge.min(p.first_pass));
    let mut parts = Parts::new(asset);
    first_pass(&near, &mut parts, p);
    second_pass(m, pool, &near, &mut parts, p);
    (0..pool.len() as u32)
        .filter(|&x| parts.is_root(x) && parts.members[x as usize].len() >= p.min_group)
        .map(|x| {
            let mut rows: Vec<u32> = parts.members[x as usize].iter().map(|&i| pool[i as usize]).collect();
            rows.sort_unstable();
            rows
        })
        .collect()
}

/// Joins each face to its nearest faces (`near`) at or above
/// [`Params::first_pass`], the closest pairs first, unless that would put two
/// faces of one asset in one group.
fn first_pass(near: &[Vec<(f32, u32)>], parts: &mut Parts, p: &Params) {
    let mut links: Vec<(f32, u32, u32)> = near
        .iter()
        .enumerate()
        .flat_map(|(a, list)| list.iter().map(move |&(s, b)| (s, (a as u32).min(b), (a as u32).max(b))))
        .filter(|&(s, _, _)| s >= p.first_pass)
        .collect();
    links.sort_unstable_by(|x, y| y.0.total_cmp(&x.0).then((x.1, x.2).cmp(&(y.1, y.2))));
    links.dedup_by_key(|&mut (_, a, b)| (a, b));
    for (_, a, b) in links {
        let (a, b) = (parts.find(a), parts.find(b));
        if a != b && parts.apart(a, b) {
            parts.join(a, b);
        }
    }
}

/// Merges groups while the best mergeable pair's median similarity is at or
/// above [`Params::merge`], recomputing a merged group's pairs as it goes. Two
/// groups are compared when they hold two faces near each other (`near`), and
/// each group of several faces with its nearest such groups by direction (the
/// sum of its faces), so that a tight cluster whose faces' nearest are all its
/// own, such as a burst of one face, still meets the rest of its person.
fn second_pass(m: &Matrix, pool: &[u32], near: &[Vec<(f32, u32)>], parts: &mut Parts, p: &Params) {
    let mut around: Vec<BTreeSet<u32>> = vec![BTreeSet::new(); pool.len()];
    let mut meet = |parts: &mut Parts, a: u32, b: u32| {
        let (a, b) = (parts.find(a), parts.find(b));
        if a != b {
            around[a as usize].insert(b);
            around[b as usize].insert(a);
        }
    };
    for (a, list) in near.iter().enumerate() {
        for &(_, b) in list {
            meet(parts, a as u32, b);
        }
    }
    let several: Vec<u32> = (0..pool.len() as u32)
        .filter(|&x| parts.is_root(x) && parts.members[x as usize].len() > 1)
        .collect();
    let mut directions = Matrix::new(p.dimension);
    for &r in &several {
        let rows: Vec<u32> = parts.members[r as usize].iter().map(|&i| pool[i as usize]).collect();
        directions.push(&m.direction(&rows));
    }
    let all: Vec<u32> = (0..several.len() as u32).collect();
    for (i, list) in nearest(&directions, &all, NEIGHBOURS, p.merge).into_iter().enumerate() {
        for (_, j) in list {
            meet(parts, several[i], several[j as usize]);
        }
    }
    let mut version = vec![0u32; pool.len()];
    let pairs: Vec<(u32, u32)> = around
        .iter()
        .enumerate()
        .flat_map(|(a, others)| others.range(a as u32 + 1..).map(move |&b| (a as u32, b)))
        .filter(|&(a, b)| parts.apart(a, b))
        .collect();
    let links = in_blocks(pairs.len(), 256, |range| {
        range.map(|i| parts.linkage(m, pool, pairs[i].0, pairs[i].1)).collect()
    });
    let mut heap: BinaryHeap<Candidate> = pairs
        .iter()
        .zip(links)
        .filter(|&(_, link)| link >= p.merge)
        .map(|(&(a, b), link)| Candidate {
            link,
            a,
            b,
            versions: (0, 0),
        })
        .collect();
    while let Some(c) = heap.pop() {
        let current = parts.is_root(c.a) && parts.is_root(c.b);
        if !current || (version[c.a as usize], version[c.b as usize]) != c.versions {
            continue;
        }
        let root = parts.join(c.a, c.b);
        version[root as usize] += 1;
        let mut others: BTreeSet<u32> = std::mem::take(&mut around[c.a as usize]);
        others.append(&mut around[c.b as usize]);
        let others: BTreeSet<u32> = others.into_iter().map(|x| parts.find(x)).filter(|&x| x != root).collect();
        let fresh: Vec<u32> = others.iter().copied().filter(|&x| parts.apart(root, x)).collect();
        let links = in_blocks(fresh.len(), 64, |range| {
            range.map(|i| parts.linkage(m, pool, root, fresh[i])).collect()
        });
        for (&x, link) in fresh.iter().zip(links) {
            if link >= p.merge {
                let (a, b) = (root.min(x), root.max(x));
                let versions = (version[a as usize], version[b as usize]);
                heap.push(Candidate { link, a, b, versions });
            }
        }
        around[root as usize] = others;
    }
}

/// A possible merge of the groups rooted at `a` < `b`, as they were at
/// `versions`.
struct Candidate {
    link: f32,
    a: u32,
    b: u32,
    versions: (u32, u32),
}

impl Ord for Candidate {
    /// The highest median first, then the pair of lower roots.
    fn cmp(&self, other: &Self) -> Ordering {
        self.link
            .total_cmp(&other.link)
            .then_with(|| (other.a, other.b).cmp(&(self.a, self.b)))
    }
}

impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Candidate {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Candidate {}

/// Groups of positions in the pool as a union-find whose root is a group's
/// lowest position, with each group's members and assets at its root.
struct Parts {
    parent: Vec<u32>,
    members: Vec<Vec<u32>>,
    assets: Vec<BTreeSet<u32>>,
}

impl Parts {
    fn new(asset: &[u32]) -> Self {
        Parts {
            parent: (0..asset.len() as u32).collect(),
            members: (0..asset.len() as u32).map(|i| vec![i]).collect(),
            assets: asset.iter().map(|&a| BTreeSet::from([a])).collect(),
        }
    }

    fn is_root(&self, x: u32) -> bool {
        self.parent[x as usize] == x
    }

    fn find(&mut self, mut x: u32) -> u32 {
        while self.parent[x as usize] != x {
            let up = self.parent[self.parent[x as usize] as usize];
            self.parent[x as usize] = up;
            x = up;
        }
        x
    }

    /// Whether the groups rooted at `a` and `b` have no asset in common.
    fn apart(&self, a: u32, b: u32) -> bool {
        let (a, b) = (&self.assets[a as usize], &self.assets[b as usize]);
        let (small, large) = if a.len() <= b.len() { (a, b) } else { (b, a) };
        small.iter().all(|x| !large.contains(x))
    }

    /// Joins the groups rooted at `a` and `b`, the smaller list into the
    /// larger; returns the new root.
    fn join(&mut self, a: u32, b: u32) -> u32 {
        let (root, child) = (a.min(b) as usize, a.max(b) as usize);
        self.parent[child] = root as u32;
        let (mut members, mut more) = (
            std::mem::take(&mut self.members[root]),
            std::mem::take(&mut self.members[child]),
        );
        if members.len() < more.len() {
            std::mem::swap(&mut members, &mut more);
        }
        members.append(&mut more);
        self.members[root] = members;
        let (mut assets, mut more) = (
            std::mem::take(&mut self.assets[root]),
            std::mem::take(&mut self.assets[child]),
        );
        if assets.len() < more.len() {
            std::mem::swap(&mut assets, &mut more);
        }
        assets.append(&mut more);
        self.assets[root] = assets;
        root as u32
    }

    /// The median similarity between the faces of the groups rooted at `a`
    /// and `b`, over at most [`SAMPLE`] faces of each.
    fn linkage(&self, m: &Matrix, pool: &[u32], a: u32, b: u32) -> f32 {
        let (a, b) = (sample(&self.members[a as usize]), sample(&self.members[b as usize]));
        let mut sims: Vec<f32> = a
            .iter()
            .flat_map(|&i| b.iter().map(move |&j| dot(m.row(pool[i as usize]), m.row(pool[j as usize]))))
            .collect();
        sims.sort_unstable_by(f32::total_cmp);
        let half = sims.len() / 2;
        if sims.len() % 2 == 1 {
            sims[half]
        } else {
            (sims[half - 1] + sims[half]) / 2.0
        }
    }
}

/// At most [`SAMPLE`] of `members`, evenly spaced along the list.
fn sample(members: &[u32]) -> Vec<u32> {
    if members.len() <= SAMPLE {
        return members.to_vec();
    }
    (0..SAMPLE).map(|i| members[i * members.len() / SAMPLE]).collect()
}
